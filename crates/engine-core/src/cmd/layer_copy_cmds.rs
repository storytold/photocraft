//! Copy layers into another open document (#589): what Photoshop does when layers are dragged from
//! the Layers panel, or with the Move tool from the canvas, onto another document's tab or window.
//! Photoshop has no menu item for it; `layer.copyToDocument` is the command the drag dispatches and
//! agents call.
//!
//! The copies keep their names, content, masks, styles and blending; they land above the
//! destination's active layer as one history step there, and the destination becomes the active
//! document (with `activate` false, as Duplicate Layer… sends, the active document stays active).
//! Pixels are converted to the destination's colour profile (Color Settings' intent and black
//! point compensation) and bit depth, as Photoshop converts dragged layers.

use crate::color_cmds::ColorExt;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use photocraft_color::ColorMode;
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};
use photocraft_doc::{Document, Effect, Effects, Fill, FxPaint, Layer, LayerComp, LayerContent, LayerId, Pattern, SmartContentsId, TextStyles};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const CMD: &str = "layer.copyToDocument";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

fn enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.ok_or("no active layer")?;
    // A played step whose document isn't open copies within the active one (#32900).
    if s.documents().len() < 2 && s.recording.playing == 0 { Err("no other document is open".into()) } else { Ok(()) }
}

/// A document index param (`None` when absent), checked against the open documents.
fn doc_index(s: &Session, p: &Value, key: &str) -> Result<Option<usize>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let i = v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(format!("`{key}` must be a document index")))?;
    if i >= s.documents().len() {
        return Err(bad(format!("no document {i} (there are {})", s.documents().len())));
    }
    Ok(Some(i))
}

/// Where `document`, an index or a name, sends the copies of document `src`. `None`: a played Duplicate Layer step lands
/// in the active document, because no other one of that name is open, as in the reference
/// application (#32900). A step that says which layers it takes from where, or where they go (a drag), needs its
/// document, and so does a call outside playback.
fn destination(s: &Session, p: &Value, src: usize) -> Result<Option<usize>> {
    let name = match p.get("document") {
        Some(Value::String(name)) => name,
        Some(Value::Number(_)) if s.documents().len() < 2 => return Err(bad("no other document is open")),
        Some(Value::Number(_)) => return doc_index(s, p, "document"),
        _ => return Err(bad("`document` must be the destination's index or name")),
    };
    match s.documents().iter().enumerate().position(|(i, d)| i != src && d.doc.name == *name) {
        Some(dest) => Ok(Some(dest)),
        _ if s.recording.playing > 0 && !DRAG_KEYS.iter().any(|key| p.get(key).is_some()) => Ok(None),
        _ => Err(bad(format!("no other open document is named `{name}`"))),
    }
}

/// The params only a drag between documents has, not Duplicate Layer's dialog.
const DRAG_KEYS: [&str; 6] = ["source", "layers", "selectionOnly", "center", "at", "offset"];

/// The played step's copy within the active document: Duplicate Layer there, with the recorded name. An artboard the step
/// names counts only when this is the document it names.
fn copy_within(s: &mut Session, p: &Value) -> Result<Value> {
    let index = s.active_index().ok_or(EngineError::NoDocument)?;
    let named = p.get("document").and_then(Value::as_str) == Some(s.documents()[index].doc.name.as_str());
    let mut params = serde_json::Map::new();
    for key in ["name", "artboard", "artboardId"] {
        if let Some(value) = p.get(key).filter(|_| named || key == "name") {
            params.insert(key.into(), value.clone());
        }
    }
    s.execute("layer.duplicate", Value::Object(params))?;
    let layers: Vec<u64> = s.documents()[index].selected_layers().iter().map(|id| id.0).collect();
    Ok(json!({"document": index, "layers": layers}))
}

/// An `[x, y]` param of finite numbers within ±10⁷ pixels.
fn point(p: &Value, key: &str) -> Result<Option<[f64; 2]>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let xy = v.as_array().filter(|a| a.len() == 2).and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]));
    match xy {
        Some(xy) if xy.iter().all(|c| c.is_finite() && c.abs() <= 1e7) => Ok(Some(xy)),
        _ => Err(bad(format!("`{key}` must be [x, y] (pixels)"))),
    }
}

/// Modes whose layers convert through the colour engine.
pub fn layered(mode: ColorMode) -> bool {
    matches!(mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab)
}

fn center(r: Rect) -> [f64; 2] {
    [(f64::from(r.x0) + f64::from(r.x1)) / 2.0, (f64::from(r.y0) + f64::from(r.y1)) / 2.0]
}

/// The whole-pixel move that centres an off-canvas copy whose centre is `delta` from the destination's, on one axis:
/// left or up it ends on the centre (a half rounded down), right or down on the last whole pixel before it, as measured
/// in the reference application (#27139).
fn centring_move(delta: f64) -> f64 {
    if delta > 0.0 { delta.ceil() - 1.0 } else { delta.floor() }
}

/// The part of `l`'s pixels its layer masks show: what Photoshop centres a pasted layer on (#9681).
/// A layer with an enabled pixel or vector mask is cropped to the pixels where its effective mask
/// (as the compositor applies it: density, feather, the path's own coverage) and its ink are both
/// above zero; a group's ink is where its children show theirs. One below 100 % density hides
/// nothing completely and crops nothing; without a mask the layer's (or children's) bounds stand.
pub fn shown_bounds(l: &Layer) -> Option<Rect> {
    shown_bounds_with(l, true)
}

/// [`shown_bounds`], where `effects` says whether a layer's effects count as ink all over its bounds. Without them
/// only its own pixels do.
fn shown_bounds_with(l: &Layer, effects: bool) -> Option<Rect> {
    let masked = l.mask.as_ref().is_some_and(|m| m.enabled) || l.vector_mask.as_ref().is_some_and(|v| v.enabled);
    if !masked {
        return match &l.content {
            LayerContent::Group(g) => {
                Some(g.children.iter().filter_map(|c| shown_bounds_with(c, effects)).fold(Rect::EMPTY, |a, b| a.union(&b))).filter(|r| !r.is_empty())
            }
            _ => crate::layer_multi_cmds::layer_bounds(l),
        };
    }
    let shown = Shown::new(l, effects)?;
    let b = shown.bounds;
    // Rows one at a time, so a large sparse layer never needs its whole rectangle in memory.
    let mut row = vec![false; b.width() as usize];
    let mut r = Rect::EMPTY;
    for y in b.y0..b.y1 {
        shown.row(y, b.x0, &mut row);
        if let (Some(a), Some(z)) = (row.iter().position(|h| *h), row.iter().rposition(|h| *h)) {
            let (a, z) = (b.x0.saturating_add(a as i32), b.x0.saturating_add(z as i32));
            r = r.union(&Rect::new(a, y, z.saturating_add(1), y.saturating_add(1)));
        }
    }
    (!r.is_empty()).then_some(r)
}

/// Where a layer shows ink, sampled a row at a time for [`shown_bounds`].
struct Shown<'a> {
    /// Where it can show anything: its pixels' bounds, or its children's.
    bounds: Rect,
    ink: Ink<'a>,
    mask: Option<ShownMask<'a>>,
}

enum Ink<'a> {
    /// Everywhere in the bounds: no alpha, or effects that reach past it.
    All,
    Alpha(&'a photocraft_raster::Surface),
    /// A group's: where its children show theirs.
    Children(Vec<Shown<'a>>),
}

enum ShownMask<'a> {
    /// An unfeathered pixel mask alone, read as it is (with its density).
    Pixel(&'a photocraft_doc::LayerMask),
    /// Pixel × vector mask, each feathered, as the compositor applies them.
    Combined(photocraft_raster::Surface),
}

impl<'a> Shown<'a> {
    fn new(l: &'a Layer, effects: bool) -> Option<Self> {
        let fx = effects && photocraft_compose::effects::has_effects(l);
        let (bounds, ink) = match &l.content {
            LayerContent::Group(g) if !fx => {
                let kids: Vec<_> = shown_children(&g.children).filter_map(|c| Shown::new(c, effects)).collect();
                (kids.iter().fold(Rect::EMPTY, |a, k| a.union(&k.bounds)), Ink::Children(kids))
            }
            _ => (crate::layer_multi_cmds::layer_bounds(l)?, l.surface().filter(|s| s.format().alpha && !fx).map_or(Ink::All, Ink::Alpha)),
        };
        if bounds.is_empty() {
            return None;
        }
        // Everything that can reach into the bounds through either enabled mask's feather.
        let sigma = |f: f32| photocraft_compose::masks::feather_sigma(f);
        let pixel = l.mask.iter().filter(|m| m.enabled).map(|m| sigma(m.feather));
        let reach = pixel.chain(l.vector_mask.iter().filter(|v| v.enabled).map(|v| sigma(v.feather))).fold(0.0, f32::max);
        // The combined mask is built dense over its area, and compose falls back to a constant mask past its working
        // budget (three f32 planes in 512 MB), which would read as hidden everywhere: a layer that large is measured
        // without it, by its pixel mask alone or its bounds, as before #9681.
        const COMBINED_MASK_BUDGET: u64 = 512 << 20;
        let area = photocraft_vector::feather::grow(bounds, reach);
        let working = u64::from(area.width()).saturating_mul(u64::from(area.height())).saturating_mul(3 * 4);
        let combined = (working <= COMBINED_MASK_BUDGET).then(|| photocraft_compose::masks::combined_mask(l, area)).flatten();
        let mask = combined.map(ShownMask::Combined).or_else(|| l.mask.as_ref().filter(|m| m.enabled).map(ShownMask::Pixel));
        Some(Self { bounds, ink, mask })
    }

    /// Whether each pixel of row `y` from x `x0` (as many as `out` holds) shows ink, into `out`.
    fn row(&self, y: i32, x0: i32, out: &mut [bool]) {
        out.fill(false);
        let row = Rect::new(x0, y, x0.saturating_add(out.len() as i32), y.saturating_add(1)).intersect(&self.bounds);
        if row.is_empty() {
            return;
        }
        let Some(out) = out.get_mut((row.x0 - x0) as usize..(row.x1 - x0) as usize) else { return };
        let mut buf = Vec::new();
        match &self.ink {
            Ink::All => out.fill(true),
            Ink::Alpha(s) => {
                s.read_region_into(row, &mut buf);
                let n = s.channels();
                for (o, px) in out.iter_mut().zip(buf.chunks_exact(n)) {
                    *o = px[n - 1] > 0.0;
                }
            }
            Ink::Children(kids) => {
                let mut kid = vec![false; out.len()];
                for k in kids {
                    k.row(y, row.x0, &mut kid);
                    out.iter_mut().zip(&kid).for_each(|(o, h)| *o |= *h);
                }
            }
        }
        match &self.mask {
            Some(ShownMask::Pixel(m)) => m.values_into(row, &mut buf),
            Some(ShownMask::Combined(c)) => c.read_region_into(row, &mut buf),
            None => return,
        }
        out.iter_mut().zip(&buf).for_each(|(o, v)| *o &= *v > 0.0);
    }
}

/// The children whose ink a group shows, stacked as the compositor stacks them (bottom to top, a
/// clipped layer clipping to the nearest unclipped one below): the visible ones, less those clipped
/// to a base. Hidden layers are skipped, and a clipped layer shows only within its base's alpha,
/// which the base's own measure already covers, or nothing over a hidden base. Over a fill or an
/// adjustment layer, which has no ink of its own measured here, a clipped layer counts as its own.
pub(crate) fn shown_children(children: &[Layer]) -> impl Iterator<Item = &Layer> {
    let mut base: Option<&Layer> = None;
    children.iter().filter(move |c| {
        let shows = match base.filter(|_| c.clipped) {
            Some(b) => b.visible && c.visible && matches!(b.content, LayerContent::Fill(_) | LayerContent::Adjustment(_)),
            None => c.visible,
        };
        if !c.clipped {
            base = Some(c);
        }
        shows
    })
}

/// Restore missing shape caches, or refresh every shape for a changed canvas, including groups.
fn prepare_shapes(layers: &mut [Layer], doc: &Document, new_canvas: bool) {
    for layer in layers {
        match &mut layer.content {
            LayerContent::Shape(shape) if new_canvas || shape.cache.is_none() => crate::vector_cmds::refresh_shape(doc, shape),
            LayerContent::Group(group) => prepare_shapes(&mut group.children, doc, new_canvas),
            _ => {}
        }
    }
}

/// Readies `copies` (a scratch document of the source's colour holding duplicated layers) for
/// landing in `dest`: smart objects get fresh contents ids, keeping only the sharing within the
/// batch (contents ids belong to a document, so the copies never join objects already in `dest`,
/// including another opening of the same file), the pixels convert to `dest`'s profile and
/// bit depth, and the type points at `dest`'s text styles.
pub(crate) fn adapt_copies(s: &Session, copies: &mut Document, dest: &Document) -> Result<()> {
    let color = CopyColor::new(s, copies, dest);
    adapt_copies_with(copies, dest, &color)?;
    adopt_text_styles(copies, &dest.text_styles)
}

/// How the copies' pixels convert, read from the session before the work starts so it can run on
/// a worker: both sides as the session reads them (an untagged document, source or destination,
/// is taken in its working space, #14224, so the copies keep their look on the destination's
/// canvas instead of landing as raw numbers), with Color Settings' intent and black point
/// compensation. A widened 32-bit Grayscale destination holds its fill, text, shape and effect
/// colours in the gray it had before widening, not in the linear tag its pixels are in
/// (`Document::gray_before_linear`): `dest_gray` is that gray, which the copies' colours land in
/// (#29778).
struct CopyColor {
    untagged: std::sync::Arc<craft_cms::Profile>,
    dest: std::sync::Arc<craft_cms::Profile>,
    dest_gray: Option<std::sync::Arc<craft_cms::Profile>>,
    intent: craft_cms::Intent,
    bpc: bool,
}

impl CopyColor {
    fn new(s: &Session, source: &Document, dest: &Document) -> Self {
        let color = s.color();
        // The copies are converted for good: a slow working space file is waited for.
        color.await_untagged(source);
        color.await_untagged(dest);
        Self {
            untagged: color.untagged_profile(source),
            dest: color.document_profile(dest),
            dest_gray: crate::color_cmds::widened_gray_record(dest).map(crate::color_cmds::recorded_gray_profile),
            intent: color.settings.intent(),
            bpc: color.settings.bpc,
        }
    }
}

/// [`adapt_copies`] with the colour conversion read beforehand ([`CopyColor`]), so it can run on
/// a worker, and without the text styles: a copy made as a job adopts those as it lands, against
/// the destination's styles as they are then.
fn adapt_copies_with(copies: &mut Document, dest: &Document, color: &CopyColor) -> Result<()> {
    remap_link_groups(copies, dest)?;
    let mut contents = HashMap::new();
    let smart_ids: Vec<_> = copies.walk().into_iter().filter_map(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)).then_some(l.id)).collect();
    for id in smart_ids {
        if let Some(l) = copies.layer_mut(id)
            && let LayerContent::Smart(sm) = &mut l.content
        {
            sm.contents_id = *contents.entry(sm.contents_id).or_insert_with(SmartContentsId::fresh);
        }
    }
    convert_copies(copies, dest, color)
}

/// Give the copies' link groups IDs `dest` doesn't use. Link-group IDs are scoped to a document:
/// two independently linked pairs can both use group 1, and copying one must not link it to the
/// other's existing layers (#3045). Each imported group is remapped once, so links within the
/// copied batch stay intact. A copy made as a job remaps again as it lands, against the
/// destination as it is then: it may have linked layers of its own meanwhile.
fn remap_link_groups(copies: &mut Document, dest: &Document) -> Result<()> {
    let mut used: HashSet<u64> = dest.walk().into_iter().filter_map(|(_, _, l)| l.link_group).collect();
    let mut next_group = dest.unused_link_group().ok_or_else(|| EngineError::Other("no free linked-layer group id".into()))?;
    let groups: Vec<_> = copies.walk().into_iter().filter_map(|(_, _, l)| l.link_group.map(|group| (l.id, group))).collect();
    let mut remapped = HashMap::new();
    for (_, group) in &groups {
        if remapped.contains_key(group) {
            continue;
        }
        while used.contains(&next_group) {
            next_group = next_group.checked_add(1).unwrap_or(1);
        }
        remapped.insert(*group, next_group);
        used.insert(next_group);
        next_group = next_group.checked_add(1).unwrap_or(1);
    }
    for (id, group) in groups {
        if let Some(layer) = copies.layer_mut(id) {
            layer.link_group = remapped.get(&group).copied();
        }
    }
    Ok(())
}

/// The copies' pixels in `dest`'s colour profile and bit depth, type at its resolution, and their
/// shapes made ready for it (the rest of [`adapt_copies_with`]).
fn convert_copies(copies: &mut Document, dest: &Document, color: &CopyColor) -> Result<()> {
    // Two widened Grayscale documents of the same linear tag can still hold their colours in
    // different grays; a destination without a record, or copies without one, read as they did.
    let (held, wanted) = (crate::color_cmds::widened_gray_record(copies), crate::color_cmds::widened_gray_record(dest));
    let other_gray = held.is_some() && wanted.is_some() && held != wanted;
    if (copies.mode, &copies.icc_profile) != (dest.mode, &dest.icc_profile) || other_gray {
        crate::color_cmds::convert_document_landing(copies, &color.untagged, &color.dest, color.dest_gray.as_deref(), color.intent, color.bpc)?;
    }
    if copies.depth != dest.depth {
        crate::image_cmds::for_each_surface(&mut copies.layers, true, &mut |surf, _| {
            let f = surf.format().with_sample(dest.depth);
            *surf = surf.convert(f);
        });
    }
    // Type keeps its pixels and takes the destination's point size, as in the reference
    // application (24 pt at 72 ppi becomes 5.76 pt at 300 ppi, with no transform). Left at the
    // source's, a copy re-laid out at the destination's resolution on its next edit (#9560).
    crate::canvas_geom::retarget_type_resolution(copies, dest.resolution_dpi);
    let new_canvas = copies.bounds() != dest.bounds();
    if copies.patterns.iter().any(|pat| !dest.patterns.iter().any(|d| d.id == pat.id)) {
        let canvas = landing_canvas(dest, landed_patterns(copies, dest));
        prepare_shapes(&mut copies.layers, &canvas, new_canvas);
    } else {
        prepare_shapes(&mut copies.layers, dest, new_canvas);
    }
    Ok(())
}

/// The patterns `dest` holds once `copies` land in it: its own first (a pattern of an id it has stays its own),
/// then the ones only the copies bring, which the landing adds. The copies' shapes paint with these.
fn landed_patterns(copies: &Document, dest: &Document) -> Vec<Pattern> {
    dest.patterns.iter().chain(copies.patterns.iter().filter(|pat| !dest.patterns.iter().any(|d| d.id == pat.id))).cloned().collect()
}

/// One pattern reference as it is recorded: the id, open to rebinding, and the name.
type PatternRef<'a> = (&'a mut String, &'a str);

/// The pattern references of a layer style: its pattern overlay and its stroke, glow and bevel texture.
fn effect_pattern_refs<'a>(effects: &'a mut Effects, out: &mut Vec<PatternRef<'a>>) {
    for e in &mut effects.items {
        match e {
            Effect::PatternOverlay { name, id, .. } => out.push((id, name)),
            Effect::Stroke(s) => {
                if let FxPaint::Pattern { name, id, .. } = &mut s.paint {
                    out.push((id, name));
                }
            }
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => {
                if let FxPaint::Pattern { name, id, .. } = &mut g.paint {
                    out.push((id, name));
                }
            }
            Effect::BevelEmboss(b) => {
                if let Some(t) = &mut b.texture {
                    out.push((&mut t.id, &t.name));
                }
            }
            Effect::DropShadow(_) | Effect::InnerShadow(_) | Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } | Effect::Satin(_) => {}
        }
    }
}

/// The pattern references of `layers` and of the layers inside their groups. A pattern fill, a shape's fill or stroke,
/// a frame's stroke and a layer style ([`effect_pattern_refs`]) refer to one.
fn layer_pattern_refs<'a>(layers: &'a mut [Layer], out: &mut Vec<PatternRef<'a>>) {
    fn fill<'a>(f: &'a mut Fill, out: &mut Vec<PatternRef<'a>>) {
        if let Fill::Pattern { name, id, .. } = f {
            out.push((id, name));
        }
    }
    for l in layers {
        effect_pattern_refs(&mut l.effects, out);
        if let Some(stroke) = l.frame.as_mut().and_then(|f| f.stroke.as_mut()) {
            fill(&mut stroke.paint, out);
        }
        match &mut l.content {
            LayerContent::Fill(f) => fill(f, out),
            LayerContent::Shape(sh) => {
                sh.fill.iter_mut().for_each(|f| fill(f, out));
                sh.stroke.iter_mut().for_each(|s| fill(&mut s.paint, out));
            }
            LayerContent::Group(g) => {
                g.frame_stroke.iter_mut().for_each(|s| fill(&mut s.paint, out));
                layer_pattern_refs(&mut g.children, out);
            }
            LayerContent::Raster(_) | LayerContent::Adjustment(_) | LayerContent::Text(_) | LayerContent::Smart(_) | LayerContent::Filter(_) => {}
        }
    }
}

/// Every pattern reference of a document's `layers` and of the layer styles its `comps` and its last document state
/// recorded.
fn document_pattern_refs<'a>(layers: &'a mut [Layer], comps: &'a mut [LayerComp], last: Option<&'a mut LayerComp>) -> Vec<PatternRef<'a>> {
    let mut out = Vec::new();
    layer_pattern_refs(layers, &mut out);
    for appearance in comps.iter_mut().chain(last).flat_map(|c| &mut c.states).filter_map(|st| st.appearance.as_mut()) {
        effect_pattern_refs(&mut appearance.effects, &mut out);
    }
    out
}

/// The patterns of `held` that `layers` (and the layers inside their groups) refer to ([`layer_pattern_refs`]), found
/// as rendering finds them: by id, else by name. A layer that refers to none (a pixel layer without such an effect)
/// brings none.
fn patterns_used_by(layers: &[Layer], held: &[Pattern]) -> Vec<Pattern> {
    let mut layers = layers.to_vec();
    let mut refs = Vec::new();
    layer_pattern_refs(&mut layers, &mut refs);
    let used: HashSet<&str> = refs.into_iter().filter_map(|(id, name)| photocraft_doc::pattern::find(held, id, name)).map(|p| p.id.as_str()).collect();
    held.iter().filter(|p| used.contains(p.id.as_str())).cloned().collect()
}

/// Leaves in `copies.patterns` only the tiles its layers use, each under an id that shows that tile once landed in
/// `dest`, and binds the layers' references to those ids. A tile keeps its id unless `dest` holds another tile under
/// it, or lacks it while something there records it (it shows by name, which the added tile would take over). It then
/// gets a suffixed id, found again on a later paste. `dest`'s layers, layer comps and last document state count as
/// recording an id. A tile stored without an id gets one (`pattern`, suffixed the same way), each such tile its own.
pub(crate) fn bind_copied_patterns(copies: &mut Document, dest: &Document) {
    let source = std::mem::take(&mut copies.patterns);
    let mut refs = Vec::new();
    layer_pattern_refs(&mut copies.layers, &mut refs);
    refs.retain(|(id, name)| photocraft_doc::pattern::find(&source, id, name).is_some());
    if refs.is_empty() {
        return;
    }
    let (mut layers, mut comps, mut last) = (dest.layers.to_vec(), dest.layer_comps.clone(), dest.last_document_state.clone());
    let recorded: HashSet<&str> = document_pattern_refs(&mut layers, &mut comps, last.as_mut()).into_iter().map(|(id, _)| id.as_str()).collect();
    let mut used: Vec<Pattern> = Vec::new();
    // Bound by the source tile (its position), not its id: tiles stored with an empty id are distinct tiles.
    let mut bound: HashMap<usize, String> = HashMap::new();
    for (id, name) in refs {
        let Some(pattern) = photocraft_doc::pattern::find(&source, id, name) else { continue };
        let Some(at) = source.iter().position(|p| std::ptr::eq(p, pattern)) else { continue };
        let to = bound.entry(at).or_insert_with(|| {
            let same = |p: &Pattern| (p.width, p.height, &p.surface) == (pattern.width, pattern.height, &pattern.surface);
            // An empty stored id cannot be kept (it finds nothing by id): the tile gets one.
            let base = if pattern.id.is_empty() { "pattern" } else { pattern.id.as_str() };
            let (mut to, mut n) = (base.to_string(), 2u32);
            loop {
                match dest.patterns.iter().chain(&used).find(|p| p.id == to) {
                    Some(p) if same(p) => break,
                    None if !recorded.contains(to.as_str()) => break,
                    _ => {
                        to = format!("{base}-{n}");
                        n = n.saturating_add(1);
                    }
                }
            }
            if !used.iter().any(|p| p.id == to) {
                used.push(Pattern { id: to.clone(), ..pattern.clone() });
            }
            to
        });
        id.clone_from(to);
    }
    copies.patterns = used;
}

/// Adds `patterns`, none of an id `doc` holds, to `doc` without changing what it shows: a reference of its own that
/// found its tile by name, and would now find an added one (stored under exactly the recorded name), is bound to the
/// id of the tile it showed. A tile stored without an id gets a free one for that.
pub(crate) fn add_landed_patterns(doc: &mut Document, patterns: Vec<Pattern>) {
    if patterns.is_empty() {
        return;
    }
    let held = doc.patterns.len();
    doc.patterns.extend(patterns);
    let refs = document_pattern_refs(&mut doc.layers, &mut doc.layer_comps, doc.last_document_state.as_mut());
    let recorded: HashSet<String> = refs.iter().map(|(id, _)| (**id).clone()).collect();
    for (id, name) in refs {
        let (before, _) = doc.patterns.split_at(held);
        let Some(shown) = photocraft_doc::pattern::find(before, id, name) else { continue };
        if photocraft_doc::pattern::find(&doc.patterns, id, name).is_none_or(|now| now.id == shown.id) {
            continue;
        }
        let mut to = shown.id.clone();
        if to.is_empty() {
            let Some(at) = before.iter().position(|p| std::ptr::eq(p, shown)) else { continue };
            to = "pattern".to_string();
            let mut n = 2u32;
            while recorded.contains(&to) || doc.patterns.iter().any(|p| p.id == to) {
                to = format!("pattern-{n}");
                n = n.saturating_add(1);
            }
            if let Some(tile) = doc.patterns.get_mut(at) {
                tile.id.clone_from(&to);
            }
        }
        *id = to;
    }
}

/// A canvas of `dest`'s size, mode, depth and profile holding `patterns`: the copies' shapes render for it as they
/// will show in `dest` once landed.
fn landing_canvas(dest: &Document, patterns: Vec<Pattern>) -> Document {
    let mut canvas = Document::new("", dest.size, dest.mode, dest.depth);
    canvas.icc_profile = dest.icc_profile.clone();
    canvas.patterns = patterns;
    canvas
}

/// Points the copies' type at `dest`'s character and paragraph styles, as the reference
/// application does: a style is matched by name and the destination's definition wins (a copy
/// whose rewritten size differs from it shows a local override), and a style `dest` lacks comes
/// along (already scaled by [`crate::canvas_geom::retarget_type_resolution`]) under a fresh id.
/// Afterwards `copies.text_styles` holds just the styles to add; [`land_text_styles`] adds them.
pub(crate) fn adopt_text_styles(copies: &mut Document, dest: &TextStyles) -> Result<()> {
    let src = std::mem::take(&mut copies.text_styles);
    let mut used = (BTreeSet::new(), BTreeSet::new());
    crate::image_cmds::for_each_layer(&mut copies.layers, &mut |l| {
        if let LayerContent::Text(t) = &l.content {
            used.0.extend(t.runs.iter().filter_map(|r| r.style.style_sheet));
            used.1.extend(t.paragraphs.iter().filter_map(|p| p.style.style_sheet));
        }
    });
    let full = || EngineError::Other("no free text style id".into());
    let (mut chars, mut paras) = (HashMap::new(), HashMap::new());
    let mut next = dest.next_char_id();
    for id in used.0 {
        let Some(def) = src.char_style(id) else { continue };
        let to = match dest.character.iter().find(|d| d.name == def.name) {
            Some(d) => d.id,
            None => {
                let fresh = next.ok_or_else(full)?;
                next = fresh.checked_add(1);
                copies.text_styles.character.push(CharacterStyleDef { id: fresh, ..def.clone() });
                fresh
            }
        };
        chars.insert(id, to);
    }
    let mut next = dest.next_para_id();
    for id in used.1 {
        // Basic Paragraph (id 0) is implicit; every document has its own.
        let Some(def) = src.para_style(id).filter(|_| id != 0) else { continue };
        let to = match dest.paragraph.iter().find(|d| d.name == def.name) {
            Some(d) => d.id,
            None => {
                let fresh = next.ok_or_else(full)?;
                next = fresh.checked_add(1);
                copies.text_styles.paragraph.push(ParagraphStyleDef { id: fresh, ..def.clone() });
                fresh
            }
        };
        paras.insert(id, to);
    }
    crate::image_cmds::for_each_layer(&mut copies.layers, &mut |l| {
        if let LayerContent::Text(t) = &mut l.content {
            for r in &mut t.runs {
                r.style.style_sheet = r.style.style_sheet.and_then(|id| chars.get(&id).copied());
            }
            for p in &mut t.paragraphs {
                p.style.style_sheet = p.style.style_sheet.and_then(|id| paras.get(&id).copied());
            }
        }
    });
    Ok(())
}

/// Adds the styles [`adopt_text_styles`] left in `styles` to `doc`.
pub(crate) fn land_text_styles(doc: &mut Document, styles: TextStyles) {
    doc.text_styles.character.extend(styles.character);
    doc.text_styles.paragraph.extend(styles.paragraph);
}

/// Moves every layer of `copies` by whole pixels (content, masks, vectors and smart placement).
pub(crate) fn translate_copies(copies: &mut Document, destination: &Document, dx: i32, dy: i32) {
    if dx != 0 || dy != 0 {
        let mut snapshot = copies.clone();
        // Vector caches are clipped and quantized for the destination, not the clipboard's source, and painted with
        // the patterns it holds once the copies land.
        snapshot.size = destination.size;
        snapshot.mode = destination.mode;
        snapshot.depth = destination.depth;
        snapshot.icc_profile = destination.icc_profile.clone();
        snapshot.patterns = landed_patterns(copies, destination);
        for l in &mut copies.layers {
            crate::commands::translate_layer(&snapshot, l, dx, dy);
            crate::vector_cmds::translate_vectors(&snapshot, l, f64::from(dx), f64::from(dy));
            translate_unlinked_masks(l, dx, dy);
        }
    }
}

/// Moves the masks the Move tool leaves in place: a copy carries all of a layer, so an unlinked mask keeps its place
/// relative to the content (#9684).
fn translate_unlinked_masks(l: &mut Layer, dx: i32, dy: i32) {
    if let Some(m) = l.mask.as_mut().filter(|m| !m.linked) {
        m.surface = crate::layer_multi_cmds::shift_surface(&m.surface, dx, dy);
    }
    if let Some(vm) = l.vector_mask.as_mut().filter(|vm| !vm.linked) {
        vm.path = vm.path.transform(&photocraft_geom::Affine::translate(f64::from(dx), f64::from(dy)));
    }
    if let LayerContent::Group(g) = &mut l.content {
        for c in &mut g.children {
            translate_unlinked_masks(c, dx, dy);
        }
    }
}

/// Moves each artboard of `copies` by its own shift, with everything on it, unlinked masks included, so the board looks
/// as it did. Fails before one would leave the coordinates a layer can have.
fn shift_boards(copies: &mut Document, destination: &Document, shifts: &[(i32, i32)]) -> Result<()> {
    let mut one = Document::new("", copies.size, copies.mode, copies.depth);
    // The move rebuilds each type layer's PSD record at this resolution: the destination's, which the copies have by now.
    one.resolution_dpi = copies.resolution_dpi;
    // Past this the move would cut the board's rectangle but not its pixels.
    let inside = |v: i32, d: i32| v.checked_add(d).is_some_and(|m| (i32::MIN / 2..=i32::MAX / 2).contains(&m));
    for (layer, &(dx, dy)) in std::mem::take(&mut copies.layers).into_iter().zip(shifts) {
        let rect = layer.artboard().map_or(Rect::EMPTY, |b| b.rect);
        if !(inside(rect.x0, dx) && inside(rect.x1, dx) && inside(rect.y0, dy) && inside(rect.y1, dy)) {
            return Err(bad("the copied artboard would land outside the coordinates a layer can have"));
        }
        one.layers.push(layer);
        crate::image_cmds::translate_doc(&mut one, CMD, dx, dy)?;
        copies.layers.append(&mut one.layers);
    }
    // Their shapes were cut at the destination's canvas where the boards lay before.
    let canvas = landing_canvas(destination, landed_patterns(copies, destination));
    prepare_shapes(&mut copies.layers, &canvas, true);
    Ok(())
}

/// Whether `layer` helps decide where a copy lands. In a group, or copied together with other layers, an adjustment
/// or filter layer only follows them, wherever its mask lies; a group of nothing else has no place of its own.
/// Neither has a hidden group. A hidden layer counts only when it is copied itself, not as part of a group.
fn counts_for_placement(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Adjustment(_) | LayerContent::Filter(_) => false,
        LayerContent::Group(g) => layer.visible && placed_children(&g.children).any(|(c, counts, _)| counts && counts_for_placement(c)),
        _ => true,
    }
}

/// A group's children, each with whether it can help decide where the group lands (#27850): a hidden layer, or one
/// clipped to a layer below it, only follows. The lowest layer has nothing to clip to and counts either way, and so
/// does a layer clipped to a visible fill or adjustment layer, which shows its own pixels, as in [`shown_children`].
/// A linked mask on such a base limits what shows: a fill's mask already places the group, so the clipped layer only
/// follows, and an adjustment's mask comes with the clipped layer as the bounds it can be placed within.
fn placed_children(children: &[Layer]) -> impl Iterator<Item = (&Layer, bool, Option<Rect>)> {
    let mut base: Option<&Layer> = None;
    children.iter().map(move |c| {
        let (follows, limit) = match base.filter(|_| c.clipped) {
            Some(b) if b.visible && matches!(b.content, LayerContent::Adjustment(_)) => (false, linked_mask_bounds(b)),
            Some(b) if b.visible && matches!(b.content, LayerContent::Fill(_)) => (linked_mask_bounds(b).is_some(), None),
            Some(_) => (true, None),
            None => (false, None),
        };
        if !c.clipped {
            base = Some(c);
        }
        (c, c.visible && !follows, limit)
    })
}

/// The part of a layer with the given pixel `bounds` that its masks show, without its effects. A mask that is not
/// linked moves with the copy but does not limit what is placed yet (#27230); nor can the cache of a shape that
/// reaches past the canvas tell what shows out there. Both keep `bounds`, for the caller to limit by linked masks.
fn placed_pixels(layer: &Layer, bounds: Rect, canvas: Rect) -> Option<Rect> {
    let unlinked = layer.mask.as_ref().is_some_and(|m| m.enabled && !m.linked) || layer.vector_mask.as_ref().is_some_and(|m| m.enabled && !m.linked);
    let clipped_cache = matches!(layer.content, LayerContent::Shape(_)) && !canvas.contains_rect(&bounds);
    if unlinked || clipped_cache { Some(bounds) } else { shown_bounds_with(layer, false) }
}

/// The pixels of a layer that only follows the others, which move with them all the same.
fn moving_pixels(layer: &Layer, doc: &Document, paints: &photocraft_compose::shape_paint::ShapePaints<'_>) -> Rect {
    crate::damage::align_bounds_with(layer, doc, paints, doc.pixel_format().sample).unwrap_or(Rect::EMPTY)
}

/// `bounds` grown by the reach of a mask's feather.
fn feathered(bounds: Rect, radius: f32) -> Rect {
    let sigma = photocraft_vector::feather::feather_sigma(radius);
    if sigma > 0.0 { photocraft_vector::feather::grow(bounds, sigma) } else { bounds }
}

/// The bounds outside which `layer`'s linked masks hide everything: `None` when no linked mask limits it.
fn linked_mask_bounds(layer: &Layer) -> Option<Rect> {
    let pixel = layer.mask.as_ref().filter(|m| m.enabled && m.linked && m.density >= 1.0 && m.surface.default_pixel().first().is_some_and(|v| *v <= 0.0));
    let vector = layer
        .vector_mask
        .as_ref()
        .filter(|m| m.enabled && m.linked && m.density >= 1.0 && !m.path.inverted)
        .and_then(|m| m.path.control_bounds().map(|bounds| (m, bounds)));
    let pixel = pixel.map(|m| feathered(photocraft_compose::bounds::content_bounds(&m.surface), m.feather));
    let vector = vector.map(|(m, (x0, y0, x1, y1))| feathered(Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32), m.feather));
    [pixel, vector].into_iter().flatten().reduce(|a, b| a.intersect(&b))
}

enum CopyPlacement {
    /// An unlinked mask that can clip the copy keeps it at its place (#27230 is to centre it like a linked one).
    Stationary,
    /// Holds a fill or adjustment that no mask limits, beside content with these (maybe empty) bounds: a group's mask
    /// can still bound it, and without one only the other content has a place.
    Unbounded(Rect),
    Bounds(Rect),
}

/// Bounds that can move with a cross-document copy. Fill and adjustment layers have no stored
/// pixels, but a linked mask that hides everything outside its bounds gives them a place. Other layers are
/// placed by the pixels their masks show.
/// Accumulate the full moving pixels separately for the artboard coordinate check, even when
/// a group clips them or a stationary mask prevents centring. Measure each shape only once.
/// `None`: nothing to show, which no mask further up brings back.
/// A layer that only `follows` has just its fixed masks looked for: its pixels are not read to see what its masks show.
fn copy_placement(
    layer: &Layer,
    follows: bool,
    doc: &Document,
    dest: Rect,
    paints: &photocraft_compose::shape_paint::ShapePaints<'_>,
    measured: &mut Rect,
) -> Option<CopyPlacement> {
    // A stationary mask can clip the translated content even when its own bounds
    // are not finite. Keep the canvas fallback in the joint placement decision.
    let fixed_mask = matches!(&layer.content, LayerContent::Fill(_) | LayerContent::Adjustment(_) | LayerContent::Group(_))
        && (layer.mask.as_ref().is_some_and(|m| {
            // A Reveal All mask can only clip where its edits reach the destination.
            m.enabled
                && !m.linked
                && m.density > 0.0
                && (m.surface.default_pixel().first() != Some(&1.0) || !feathered(m.surface.content_bounds(), m.feather).intersect(&dest).is_empty())
        }) || layer.vector_mask.as_ref().is_some_and(|m| {
            // An inverted path hides only its own area, and without knots everything; an upright one
            // hides everything else, and without knots nothing.
            let clips = if m.path.inverted && !m.path.is_empty() {
                !photocraft_vector::feather::path_area(&m.path, photocraft_vector::feather::feather_sigma(m.feather)).intersect(&dest).is_empty()
            } else {
                m.path.inverted || !m.path.is_empty()
            };
            m.enabled && !m.linked && m.density > 0.0 && clips
        }));
    let (content, unbounded) = match &layer.content {
        LayerContent::Fill(_) | LayerContent::Adjustment(_) => (Rect::EMPTY, true),
        LayerContent::Group(g) => {
            let (mut bounds, mut unbounded, mut stationary) = (Rect::EMPTY, false, false);
            for (child, counts, limit) in placed_children(&g.children) {
                if matches!(child.content, LayerContent::Adjustment(_) | LayerContent::Filter(_)) {
                    *measured = measured.union(&moving_pixels(child, doc, paints));
                    continue;
                }
                let counts = counts && counts_for_placement(child);
                let Some(placement) = copy_placement(child, follows || !counts, doc, dest, paints, measured) else { continue };
                match placement {
                    // Also in a child that only follows (#27230).
                    CopyPlacement::Stationary => stationary = true,
                    // What counts in a group that only follows still tells whether the group's own fixed mask has
                    // anything to clip.
                    _ if !counts => {}
                    // Clipped to a masked adjustment: it shows only inside that mask, even with no bounds of its own.
                    CopyPlacement::Unbounded(rect) => match limit {
                        Some(mask) => bounds = bounds.union(&mask),
                        None => {
                            unbounded = true;
                            bounds = bounds.union(&rect);
                        }
                    },
                    CopyPlacement::Bounds(rect) => bounds = bounds.union(&limit.map_or(rect, |mask| rect.intersect(&mask))),
                }
            }
            if stationary {
                return Some(CopyPlacement::Stationary);
            }
            (bounds, unbounded)
        }
        _ => {
            let bounds = crate::damage::align_bounds_with(layer, doc, paints, doc.pixel_format().sample)?;
            *measured = measured.union(&bounds);
            (if follows { bounds } else { placed_pixels(layer, bounds, doc.bounds())? }, false)
        }
    };
    if content.is_empty() && !unbounded {
        return None;
    }
    if fixed_mask {
        return Some(CopyPlacement::Stationary);
    }
    // A linked mask moves with the group and clips the union of its children.
    let bounds = match linked_mask_bounds(layer) {
        Some(mask) if unbounded => mask,
        Some(mask) => mask.intersect(&content),
        None if unbounded => return Some(CopyPlacement::Unbounded(content)),
        None => content,
    };
    (!bounds.is_empty()).then_some(CopyPlacement::Bounds(bounds))
}

/// The origin of the artboard that holds every one of the layers `ids`, else 0,0: with layers from different artboards,
/// or one outside all of them, the reference application keeps the canvas positions (#28104). An artboard is not inside
/// itself.
fn shared_artboard_origin(doc: &Document, ids: &[LayerId]) -> (i32, i32) {
    let mut boards = ids.iter().map(|id| doc.artboard_of(*id).filter(|board| board != id));
    let Some(Some(first)) = boards.next() else { return (0, 0) };
    if boards.any(|board| board != Some(first)) {
        return (0, 0);
    }
    doc.layer(first).and_then(Layer::artboard).map_or((0, 0), |board| (board.rect.x0, board.rect.y0))
}

/// The bounds that decide where `layers`, copied together from `doc`, land: those of the copies that count, and `fixed`
/// (the whole source canvas) for one a fixed mask keeps in place. Empty when nothing has a place.
fn placing_bounds(
    layers: &[Layer],
    doc: &Document,
    dest: Rect,
    fixed: Rect,
    paints: &photocraft_compose::shape_paint::ShapePaints<'_>,
    measured: &mut Rect,
) -> Vec<Rect> {
    let (mut each, mut shows) = (Vec::new(), false);
    for l in layers {
        if matches!(l.content, LayerContent::Adjustment(_) | LayerContent::Filter(_)) {
            *measured = measured.union(&moving_pixels(l, doc, paints));
            continue;
        }
        let counts = counts_for_placement(l);
        match copy_placement(l, !counts, doc, dest, paints, measured) {
            Some(CopyPlacement::Stationary) => {
                shows = true;
                each.push(fixed);
            }
            Some(CopyPlacement::Unbounded(bounds) | CopyPlacement::Bounds(bounds)) if counts => {
                shows = true;
                if !bounds.is_empty() {
                    each.push(bounds);
                }
            }
            _ => {}
        }
    }
    // Adjustment layers copied on their own, or beside layers that show nothing, are placed by their masks.
    if !shows {
        for l in layers.iter().filter(|l| matches!(l.content, LayerContent::Adjustment(_))) {
            match copy_placement(l, false, doc, dest, paints, measured) {
                Some(CopyPlacement::Stationary) => each.push(fixed),
                Some(CopyPlacement::Unbounded(bounds) | CopyPlacement::Bounds(bounds)) if !bounds.is_empty() => each.push(bounds),
                _ => {}
            }
        }
    }
    each
}

/// The bounds of the pixels `layer` and its children store, clear ones with a colour included: what a translation moves,
/// where [`crate::layer_multi_cmds::layer_bounds`] measures only the pixels that show. The tile scans are cached.
fn stored_bounds(layer: &Layer) -> Rect {
    let own = layer.surface().map_or(Rect::EMPTY, photocraft_compose::bounds::content_bounds);
    layer.children().unwrap_or_default().iter().fold(own, |r, l| r.union(&stored_bounds(l)))
}

/// The bounds of the one layer in `layers` limited by its unlinked masks as by linked ones: a copy takes both along
/// (#9684). Empty when nothing shows, `None` when it has no unlinked mask. [`placing_bounds`] does not limit by them yet
/// (#27230).
fn shown_through_unlinked_masks(layers: &[Layer], doc: &Document, dest: Rect) -> Option<Rect> {
    let [l] = layers else { return None };
    let unlinked = l.mask.as_ref().is_some_and(|m| m.enabled && !m.linked) || l.vector_mask.as_ref().is_some_and(|m| m.enabled && !m.linked);
    if !unlinked {
        return None;
    }
    let mut l = l.clone();
    l.mask.iter_mut().for_each(|m| m.linked = true);
    l.vector_mask.iter_mut().for_each(|m| m.linked = true);
    let paints = photocraft_compose::shape_paint::ShapePaints::new(doc);
    let mut measured = Rect::EMPTY;
    match copy_placement(&l, false, doc, dest, &paints, &mut measured) {
        Some(CopyPlacement::Bounds(bounds)) => Some(bounds),
        Some(CopyPlacement::Stationary | CopyPlacement::Unbounded(_)) => None,
        None => Some(Rect::EMPTY),
    }
}

/// The bounds of what `layer`'s masks and its children's hold other than their default value: a copy moves them with the
/// layer, linked or not.
fn mask_bounds(layer: &Layer) -> Rect {
    let own = layer.mask.as_ref().map_or(Rect::EMPTY, |m| photocraft_compose::bounds::content_bounds(&m.surface));
    layer.children().unwrap_or_default().iter().fold(own, |r, l| r.union(&mask_bounds(l)))
}

/// `layer.copyToDocument`.
fn copy_to_document(s: &mut Session, p: &Value) -> Result<Value> {
    let src = match doc_index(s, p, "source")? {
        Some(i) => i,
        None => s.active_index().ok_or(EngineError::NoDocument)?,
    };
    let Some(dest) = destination(s, p, src)? else { return copy_within(s, p) };
    if src == dest {
        return Err(bad("the destination is the source document (use layer.duplicate)"));
    }
    let activate = match p.get("activate") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad("`activate` must be a boolean")),
    };
    let (from, to) = (&s.documents()[src], &s.documents()[dest]);
    let (sdoc, ddoc) = (from.doc.clone(), to.doc.clone());
    let dest_active = to.active_layer;
    let flag = |key: &str| p.get(key).and_then(Value::as_bool).unwrap_or(false);
    let floating = crate::float_cmds::floating(from).cloned();
    let ids: Vec<LayerId> = match p.get("layers") {
        None => from.selected_layers().to_vec(),
        Some(v) => v
            .as_array()
            .map(|a| a.iter().map(|id| id.as_u64().map(LayerId)).collect::<Option<Vec<_>>>())
            .and_then(|ids| ids)
            .ok_or_else(|| bad("`layers` must be an array of layer ids"))?,
    };
    if let Some(missing) = ids.iter().find(|id| sdoc.layer(**id).is_none()) {
        return Err(EngineError::NoLayer(*missing));
    }
    let ids = crate::layer_multi_cmds::top_level(&sdoc, &ids);
    if ids.is_empty() {
        return Err(bad("no layers to copy"));
    }
    let selection_only = match p.get("selectionOnly") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad("`selectionOnly` must be a boolean")),
    };
    if selection_only && (ids.len() != 1 || sdoc.selection.is_none()) {
        return Err(bad("copying selected pixels requires a selection and one pixel layer"));
    }
    for (doc, role) in [(&sdoc, "source"), (&ddoc, "destination")] {
        if !layered(doc.mode) {
            return Err(EngineError::Other(format!("layers can't be copied with a {:?} {role} document", doc.mode)));
        }
    }
    let picked = destination_artboard(&ddoc, p)?;
    let board = match picked {
        // Duplicate Layer's Artboard = Canvas (`centerOutside`, no `artboard`) with the destination's active layer inside
        // an artboard: the same as picking that artboard (#14613). An artboard itself active, or a layer outside every
        // artboard, or none active, is `by_place` below; a copied artboard and a plain copy (a drag) keep today's placement.
        None if p.get("artboard").is_none() && flag("centerOutside") && !ids.iter().any(|id| sdoc.layer(*id).is_some_and(|l| l.artboard().is_some())) => {
            dest_active
                .filter(|a| ddoc.layer(*a).is_some_and(|l| l.artboard().is_none()))
                .and_then(|a| ddoc.artboard_of(a))
                .and_then(|b| ddoc.layer(b).and_then(Layer::artboard).map(|ab| (b, ab.rect)))
        }
        board => board,
    };
    // The copies, bottom to top, in a scratch document of the source's colour so they convert
    // the way a whole document does.
    let mut copies = Document::new("", sdoc.size, sdoc.mode, sdoc.depth);
    copies.icc_profile = sdoc.icc_profile.clone();
    // A widened Grayscale source's colours are still in its gray from before (#29778).
    copies.gray_before_linear.clone_from(&sdoc.gray_before_linear);
    // Type re-lays out at the source's resolution, so it keeps its size in pixels.
    copies.resolution_dpi = sdoc.resolution_dpi;
    copies.text_styles.clone_from(&sdoc.text_styles);
    for id in &ids {
        let src_layer = sdoc.layer(*id).ok_or(EngineError::NoLayer(*id))?;
        let mut l = if selection_only {
            let parts = match floating.as_ref().filter(|f| f.layer == *id) {
                Some(f) if f.parts.is_mask() => return Err(bad("a floating layer mask cannot be transferred as selected pixels")),
                Some(f) => f.parts.clone(),
                None => std::sync::Arc::new(crate::float_cmds::CutParts::for_transfer(&sdoc, *id, s.tools.background)?),
            };
            if parts.selected_pixels().content_bounds().is_empty() {
                return Err(bad("the selected pixels are empty"));
            }
            let mut layer = Layer::new(src_layer.name.clone(), LayerContent::Raster(parts.selected_pixels().clone()));
            layer.opacity = src_layer.opacity;
            if let Some(f) = floating.as_ref().filter(|f| f.layer == *id) {
                crate::commands::translate_layer(&sdoc, &mut layer, f.offset.0, f.offset.1);
            }
            layer
        } else {
            src_layer.duplicate()
        };
        // A Background arrives as an ordinary layer (the destination keeps its own). Duplicate Layer (`centerOutside`)
        // keeps its name, also among several layers (#32915); a drag was not measured.
        if sdoc.is_background(*id) {
            if !flag("centerOutside") {
                l.name = ddoc.next_layer_name("Layer");
            }
            l.locks = Default::default();
        }
        copies.layers.push(l);
    }
    // The copies' shapes render for the destination with the patterns they bring ([`landing_canvas`]): only the ones the
    // copied layers refer to, so a flat image dragged over brings none of its document's other patterns.
    copies.patterns = patterns_used_by(&copies.layers, &sdoc.patterns);
    // A smart object imported from a PSD names its contents in the source's `lnk` blocks: they
    // travel with it, or it can no longer be opened or re-rendered there (#16933).
    crate::edit_cmds::copy_linked_sources(&sdoc, &mut copies)?;
    // A name other than the copy's own was typed (#9023).
    let mut typed = None;
    if let (Some(name), [l]) = (p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()), copies.layers.as_mut_slice()) {
        if l.name != name {
            typed = Some(name.to_string());
        }
        l.name = name.to_string();
    }
    // Measure in source space: destination refresh may clip a shape before it is moved.
    // Missing caches must participate too, including shapes nested inside groups.
    prepare_shapes(&mut copies.layers, &sdoc, false);
    // What a centred or dropped copy is centred on; the default offset placement doesn't measure.
    let content = if flag("center") || p.get("at").is_some() {
        let bounds = copies.layers.iter().filter_map(shown_bounds).fold(Rect::EMPTY, |a, b| a.union(&b));
        if bounds.is_empty() { sdoc.bounds() } else { bounds }
    } else {
        Rect::EMPTY
    };
    // Placement: centred on the destination's canvas, centred on a point, or offset from where
    // the layers are in the source (default: the same canvas position).
    // `centerOutside`: copies that would land wholly off the destination's canvas are centred on it, the rest keep
    // their place, as Duplicate Layer does (#14606), except one layer placed by `by_place` below; [`centring_move`] rounds.
    // A shape's cache is clipped to the source canvas, so one lying wholly outside it has no pixel bounds: its place
    // comes from its geometry, as Align and Distribute measure it (CodeRabbit on #16086).
    // Measured only when `centerOutside` is asked for: it can render a shape again. The group is centred only when
    // every copy lies wholly off the destination, by the joint bounds of the copies; if any copy meets the canvas,
    // all keep their place (CodeRabbit on #16086).
    // Artboards stay at the top level, so they can't go inside one (#14613).
    if board.is_some() && copies.layers.iter().any(|l| l.artboard().is_some()) {
        return Err(bad("artboards can't be copied into an artboard"));
    }
    let center_outside = p.get("centerOutside").and_then(Value::as_bool).unwrap_or(false);
    // Duplicate Layer's Artboard = Canvas with the destination's active layer outside every artboard, or an artboard
    // itself active, or none active: one layer is never centred, and its place picks its artboard (#27138). Several layers or a group,
    // and a layer without pixel bounds (a shape wholly off its canvas too), were not measured.
    // `destination_artboard` takes null as no artboard, too. A copy centred by the caller, on the canvas or a point, was
    // given its place and stays out of the artboards.
    let by_place = center_outside
        && board.is_none()
        && p.get("artboard").is_none_or(Value::is_null)
        && !flag("center")
        && p.get("at").is_none()
        && ddoc.has_artboards()
        && dest_active.is_none_or(|a| ddoc.layer(a).is_some_and(|l| l.artboard().is_some()) || ddoc.artboard_of(a).is_none())
        && matches!(copies.layers.as_slice(), [l] if !matches!(l.content, LayerContent::Group(_) | LayerContent::Fill(_) | LayerContent::Adjustment(_) | LayerContent::Filter(_)))
        && copies.layers.iter().all(|l| crate::layer_multi_cmds::layer_bounds(l).is_some());
    // Copies out of one artboard keep their place inside it (#28104): their coordinates count from its origin, also for
    // whether they lie off the destination. An explicit placement counts from the canvas, and so does a drag.
    let placed_by_params = flag("center") || ["at", "offset"].iter().any(|key| p.get(key).is_some());
    let (ox, oy) = if (board.is_some() || center_outside) && !placed_by_params { shared_artboard_origin(&sdoc, &ids) } else { (0, 0) };
    let (placed, measured, outside) = if center_outside || board.is_some() {
        let paints = photocraft_compose::shape_paint::ShapePaints::new(&sdoc);
        let mut measured = Rect::EMPTY;
        // Unlinked masks are compared with the board where it lies, not at the origin (#27230), seen from the source
        // artboard's origin.
        let target = board.map_or_else(|| ddoc.bounds(), |(_, b)| b).translate(ox, oy);
        // A copy a fixed mask keeps in place meets `dest` below wherever the source artboard lies, so nothing is centred.
        let fixed = sdoc.bounds().translate(ox, oy);
        let each = placing_bounds(&copies.layers, &sdoc, target, fixed, &paints, &mut measured);
        let placed = each.iter().fold(Rect::EMPTY, |a, b| a.union(b));
        // Into an artboard (#14613): the copies keep their source coordinates relative to the board's origin, and are
        // centred in the board when that puts every one of them wholly off it. Measured against the board moved to the
        // origin, so a board far out never pushes a source rectangle past the coordinates a layer can have.
        let dest = board.map_or_else(|| ddoc.bounds(), |(_, b)| Rect::new(0, 0, b.x1.saturating_sub(b.x0), b.y1.saturating_sub(b.y0))).translate(ox, oy);
        // With nothing that has a place (a hidden group, an unbounded fill) the copies keep theirs.
        let all_off = !each.is_empty() && each.iter().all(|r| r.intersect(&dest).is_empty());
        (placed, measured, all_off)
    } else {
        (Rect::EMPTY, Rect::EMPTY, false)
    };
    // What its masks show picks the artboard. A layer they hide wholly was not measured either: it lands as before.
    let by_place = by_place.then(|| shown_through_unlinked_masks(&copies.layers, &sdoc, ddoc.bounds()).unwrap_or(placed)).filter(|b| !b.is_empty());
    let outside = outside && by_place.is_none();
    let (dx, dy) = if let Some((_, b)) = board {
        let (c, d) = (center(placed), center(Rect::new(0, 0, b.x1.saturating_sub(b.x0), b.y1.saturating_sub(b.y0))));
        let (bx, by) = (f64::from(b.x0), f64::from(b.y0));
        // `placed` is in source coordinates, measured against the board at the origin; the board's origin is part of
        // the offset.
        if !outside {
            (bx - f64::from(ox), by - f64::from(oy))
        } else if picked.is_some() {
            // Not measured for an artboard picked by name or id: always rounded towards the top left.
            ((d[0] - c[0]).floor() + bx, (d[1] - c[1]).floor() + by)
        } else {
            // Moving right or down can leave a single pixel just before a one-pixel board (#34352).
            // The moved right and bottom edges are exclusive, so each must clear the board's origin by at least one.
            let dx = centring_move(d[0] - c[0] + bx).max(bx - f64::from(placed.x1) + 1.0);
            let dy = centring_move(d[1] - c[1] + by).max(by - f64::from(placed.y1) + 1.0);
            (dx, dy)
        }
    } else if outside {
        let (c, d) = (center(placed), center(ddoc.bounds()));
        (centring_move(d[0] - c[0]), centring_move(d[1] - c[1]))
    } else if p.get("center").and_then(Value::as_bool).unwrap_or(false) {
        let (c, d) = (center(content), center(ddoc.bounds()));
        (d[0] - c[0], d[1] - c[1])
    } else if let Some(at) = point(p, "at")? {
        let c = center(content);
        (at[0] - c[0], at[1] - c[1])
    } else {
        point(p, "offset")?.map_or((-f64::from(ox), -f64::from(oy)), |o| (o[0], o[1]))
    };
    let (dx, dy) = (dx.round(), dy.round());
    // Artboards duplicated on their own get a place beside what the destination holds (#28103); other layers copied along
    // (not measured), a drag and an explicit placement keep the one above.
    let boards: Option<Vec<Rect>> = copies.layers.iter().map(|l| l.artboard().map(|b| b.rect)).collect();
    let beside = match boards {
        Some(boards) if center_outside && !placed_by_params => {
            let shifts = crate::artboard_cmds::duplicate_shifts(&ddoc, &boards)?;
            Some(BoardsBeside { boards, shifts })
        }
        _ => None,
    };
    let shifts = beside.as_ref().map(|b| b.shifts.clone());
    // A board far out, or a far offset, can put the copies past the coordinates a layer can have: refuse before anything
    // moves. What moves: the copies' measured pixels (not the source canvas a fixed mask is placed by), every pixel they
    // store, also the clear ones that keep a colour, which the measure leaves out but the move carries (and clips past the
    // limit), and their masks, which move with them also where they reach past the layer's pixels.
    // Artboards placed beside the others are checked as they move ([`shift_boards`]).
    if shifts.is_none() && (dx, dy) != (0.0, 0.0) {
        let moved = copies.layers.iter().fold(measured, |r, l| r.union(&stored_bounds(l)).union(&mask_bounds(l)));
        let fits = |v: i32, d: f64| [d, f64::from(v) + d].iter().all(|n| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(n));
        if !(fits(moved.x0, dx) && fits(moved.x1, dx) && fits(moved.y0, dy) && fits(moved.y1, dy)) {
            return Err(bad("the copies would land outside the coordinates a layer can have there"));
        }
    }
    let (dx, dy) = shifts.as_ref().and_then(|s| s.first().copied()).unwrap_or((dx as i32, dy as i32));
    let color = CopyColor::new(s, &sdoc, &ddoc);
    // One layer or several, the step is "Duplicate Layer" (#14611).
    let label = "Duplicate Layer";
    // Converting the copies to the destination's profile and depth and shifting them into place
    // touch every pixel: a large layer took 0.7 s on the UI thread. As a job they are made on a
    // worker (the source stays locked) and land as one history step in the destination.
    let work_dest = ddoc.clone();
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, "Converting layers");
            adapt_copies_with(&mut copies, &work_dest, &color)?;
            ctx.check()?;
            ctx.progress(0.5, "Placing layers");
            match shifts {
                Some(shifts) => shift_boards(&mut copies, &work_dest, &shifts)?,
                None => translate_copies(&mut copies, &work_dest, dx, dy),
            }
            Ok(copies)
        },
        move |s, copies| land_copies(s, src, &sdoc, &ddoc, copies, typed, label, (dx, dy), board, by_place, activate, center_outside, beside),
    )
}

/// Artboards placed beside what the destination held as the copy began (#28103).
struct BoardsBeside {
    /// Their rectangles in the source.
    boards: Vec<Rect>,
    /// How far each one moved from there.
    shifts: Vec<(i32, i32)>,
}

/// The second half of [`copy_to_document`], once the copies are converted and placed: insert them
/// in the destination as one history step and select them there. `by_place`: the source bounds of
/// one layer whose place in the destination picks its artboard (#27138), instead of `board`.
#[allow(clippy::too_many_arguments)]
fn land_copies(
    s: &mut Session,
    src: usize,
    sdoc: &Document,
    ddoc: &Document,
    mut copies: Document,
    typed: Option<String>,
    label: &str,
    (dx, dy): (i32, i32),
    board: Option<(LayerId, Rect)>,
    by_place: Option<Rect>,
    activate: bool,
    duplicated: bool,
    beside: Option<BoardsBeside>,
) -> Result<Value> {
    // The documents may have moved in the tab list while the job ran: find them again by id.
    let find = |s: &Session, id: photocraft_doc::DocId| s.documents().iter().position(|d| d.doc.id == id);
    let src = find(s, sdoc.id).unwrap_or(src);
    let dest = find(s, ddoc.id).ok_or_else(|| bad("the destination document was closed"))?;
    let live = &s.documents()[dest].doc;
    // The copies were converted for the destination as the job began: they no longer fit it if
    // its mode, bit depth or profile changed meanwhile, or the gray its colours are in (narrowed and widened again).
    if (live.mode, live.depth, &live.icc_profile, &live.gray_before_linear) != (ddoc.mode, ddoc.depth, &ddoc.icc_profile, &ddoc.gray_before_linear) {
        return Err(bad("the destination's mode, bit depth or colour profile changed while the layers were copied; copy them again"));
    }
    // Artboards were moved to their place beside what the destination held then: with other artboards or layers there now
    // they could land on top of them.
    if let Some(b) = &beside
        && crate::artboard_cmds::duplicate_shifts(live, &b.boards).ok().as_ref() != Some(&b.shifts)
    {
        return Err(bad("the destination's artboards or layers changed while the layers were copied; copy them again"));
    }
    // Its artboards are looked at as they are now, too: one may have gone, moved or been locked.
    let (board, by_board, first_place) = match by_place {
        Some(bounds) => {
            // Kept out of every artboard, the copy goes directly above the one that is active, or that a layer activated
            // meanwhile is on, even where its centre is on a board.
            let by_board = s.documents()[dest].active_layer.and_then(|a| live.artboard_of(a));
            let place = if by_board.is_some() { crate::layer_place::Place::AboveArtboard } else { crate::layer_place::Place::AutoEditable };
            (board_taking(live, bounds, dx, dy), by_board, place)
        }
        None => (board, None, crate::layer_place::Place::AutoEditable),
    };
    // Type takes the destination's resolution and styles as they are now: either may have
    // changed while the job ran, and a style id taken from the job's snapshot could already be
    // one the destination has added since.
    crate::canvas_geom::retarget_type_resolution(&mut copies, live.resolution_dpi);
    adopt_text_styles(&mut copies, &live.text_styles)?;
    let patterns: Vec<_> = copies.patterns.iter().filter(|pat| !live.patterns.iter().any(|d| d.id == pat.id)).cloned().collect();
    // Shape caches are clipped to the canvas they were rendered for: a canvas resized meanwhile
    // gets them rendered again for its size, or a shape beyond the old edge would stay hidden.
    // They render with the patterns the destination holds once they land (its own first, then
    // the ones the copies bring), or a shape painted with a copied pattern would land unpainted.
    // A pattern id the destination has taken meanwhile is its own once they land, so they render
    // again for that too.
    let held = |d: &Document, id: &str| d.patterns.iter().any(|q| q.id == id);
    let rebound = copies.patterns.iter().any(|pat| held(ddoc, &pat.id) != held(live, &pat.id));
    if live.bounds() != ddoc.bounds() || rebound {
        prepare_shapes(&mut copies.layers, &landing_canvas(live, live.patterns.iter().chain(&patterns).cloned().collect()), true);
    }
    // Link groups the destination took meanwhile stay its own.
    remap_link_groups(&mut copies, live)?;
    let linked = crate::edit_cmds::linked_to_land(live, &copies, "copy")?;
    let styles = std::mem::take(&mut copies.text_styles);
    let was = s.active().map(|st| st.doc.id);
    // Switching documents ends a Find round and can restore its older selection. A temporary
    // switch must retain the selection the caller actually sees, including its range anchor.
    let kept =
        (!activate && s.active_index() != Some(dest)).then(|| s.active().map(|st| (st.active_layer, st.selection().to_vec(), st.layer_anchor))).flatten();
    let restore_kept = |s: &mut Session| -> Result<()> {
        if let Some((active, selected, anchor)) = &kept
            && s.active()
                .is_some_and(|st| Some(st.doc.id) == was && (st.active_layer != *active || st.selection() != selected.as_slice() || st.layer_anchor != *anchor))
        {
            // An unchanged selection must not advance its revision or reset the channel view.
            s.restore_layer_selection(*active, selected, *anchor)?;
        }
        Ok(())
    };
    let used = s.use_order();
    s.set_active(dest);
    let brings_board = copies.layers.iter().any(|l| l.artboard().is_some());
    let edited = s.edit(label, |doc, active| {
        doc.patterns.extend(patterns);
        land_text_styles(doc, styles);
        doc.metadata.psd_global_blocks.extend(linked);
        let mut above = by_board.or(*active);
        let mut new = Vec::with_capacity(copies.layers.len());
        // The first copy goes where a new layer would; the rest stack above it.
        let mut place = first_place;
        let mut layers = copies.layers.into_iter();
        // Into an artboard (#14613): above the active layer when it is on that board, else on top of the board's own
        // layers, as always when the copy's place picked the board.
        if let Some((board, _)) = board {
            let on_board = active.filter(|a| by_place.is_none() && *a != board && doc.artboard_of(*a) == Some(board));
            let top = doc.layer(board).and_then(Layer::children).and_then(<[Layer]>::last).map(|l| l.id);
            match on_board.or(top) {
                Some(anchor) => above = Some(anchor),
                None => {
                    if let Some(mut l) = layers.next() {
                        // Nothing below it on the empty board to clip to; the copies above keep clipping to it.
                        l.clipped = false;
                        let id = l.id;
                        doc.layer_mut(board).and_then(Layer::children_mut).ok_or_else(|| bad("the artboard is gone"))?.push(l);
                        above = Some(id);
                        new.push(id);
                    }
                }
            }
            place = crate::layer_place::Place::Above;
        } else if duplicated && above.and_then(|a| doc.layer(a)).is_some_and(|l| l.children().is_some() && l.artboard().is_none()) {
            // Duplicate Layer puts the copies above an active group, open or not (#32895); a drag was not measured.
            place = crate::layer_place::Place::AboveNew;
        }
        for l in layers {
            let clipped = l.clipped;
            let id = crate::layer_place::insert_new(doc, above, l, place);
            // Duplicate Layer releases the clip group above the copy instead of joining it (#32898); a drag joins it.
            if duplicated && !crate::clip_group::clipped_above(doc, id).is_empty() {
                if let Some(copy) = doc.layer_mut(id) {
                    copy.clipped = clipped;
                }
                crate::clip_group::release_above_copy(doc, id);
            }
            place = crate::layer_place::Place::AboveNew;
            above = Some(id);
            new.push(id);
        }
        *active = above;
        // Copied groups keep their own depth: repeated copies would otherwise nest without end.
        crate::layer_multi_cmds::check_group_depth(doc, "Copy Layers")?;
        // An artboard past the canvas grows it, or the part beyond would not show (#28103): Duplicate Layer by whole canvas
        // steps, wherever it put the artboard, and a drag just enough, as a move with the Move tool.
        let grown = match (brings_board, duplicated) {
            (false, _) => (0, 0),
            (true, true) => crate::artboard_cmds::fit_canvas_for_duplicated_boards(doc),
            (true, false) => crate::artboard_cmds::fit_canvas(doc),
        };
        // The canvas stops at its largest size: when Auto-size Canvas is on, refuse rather than land
        // an artboard beside it, out of sight. When Auto-size Canvas is off, the canvas is meant to
        // stay unchanged and the copied artboard may land outside it (#30865).
        let canvas = doc.bounds();
        let shows = |id: &LayerId| doc.layer(*id).and_then(Layer::artboard).is_none_or(|b| canvas.contains_rect(&b.rect));
        if doc.artboard_auto_size_canvas && beside.is_some() && !new.iter().all(shows) {
            return Err(bad("the destination's canvas can't grow enough to hold the copied artboards"));
        }
        Ok((new, grown))
    });
    // Nothing changed: the source stays the active document, or with `activate` false the
    // document that was active before the call.
    if edited.is_err() {
        let back = if activate { None } else { s.documents().iter().position(|d| Some(d.doc.id) == was) };
        s.set_active(back.unwrap_or(src));
        s.restore_use_order(used.clone());
        restore_kept(s)?;
    }
    let (new, grown) = edited?;
    crate::artboard_cmds::follow_shift(s, grown);
    if let (Some(name), [id]) = (typed, new.as_slice()) {
        crate::type_cmds::note_typed_name(s, *id, &name);
    }
    let last = new.last().copied();
    crate::layer_multi_cmds::reselect(s, new.clone(), last);
    // Duplicate Layer… into another document leaves the active document active (#14605); a drag
    // shows the destination. Found by id, so it still holds if the tabs move before a copy lands.
    if !activate && let Some(i) = s.documents().iter().position(|d| Some(d.doc.id) == was) {
        s.set_active(i);
        s.restore_use_order(used);
        restore_kept(s)?;
    }
    Ok(json!({"document": dest, "layers": new.iter().map(|l| l.0).collect::<Vec<_>>(), "offset": [dx.saturating_add(grown.0), dy.saturating_add(grown.1)]}))
}

/// `layer.duplicate` with `"document": "new"`: Photoshop's Duplicate Layer… ›
/// Document: New. A new document the size of the source's canvas holds just the duplicated
/// layers at their canvas positions (a transparent background elsewhere); the source is
/// untouched and the new document becomes active. Mode, depth, resolution, profile (and, for a
/// widened Grayscale document, the gray its colours are in), patterns and global light come
/// along so the copies render the same.
pub(crate) fn duplicate_to_new_document(s: &mut Session, p: &Value) -> Result<Value> {
    let src = s.active_index().ok_or(EngineError::NoDocument)?;
    let sdoc = s.documents().get(src).ok_or(EngineError::NoDocument)?.doc.clone();
    let ids = match crate::commands::explicit_layer(s, p)? {
        Some(id) => vec![id],
        None => s.active().ok_or(EngineError::NoDocument)?.selected_layers().to_vec(),
    };
    if let Some(missing) = ids.iter().find(|id| sdoc.layer(**id).is_none()) {
        return Err(EngineError::NoLayer(*missing));
    }
    let ids = crate::layer_multi_cmds::top_level(&sdoc, &ids);
    if ids.is_empty() {
        return Err(bad("no layers to copy"));
    }
    if !layered(sdoc.mode) {
        return Err(EngineError::Other(format!("layers can't be duplicated with a {:?} document", sdoc.mode)));
    }
    let doc_name = p
        .get("documentName")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::cmd::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n)));
    let mut nd = Document::new(doc_name, sdoc.size, sdoc.mode, sdoc.depth);
    nd.resolution_dpi = sdoc.resolution_dpi;
    nd.icc_profile.clone_from(&sdoc.icc_profile);
    // A widened Grayscale source's colours are still in its gray from before (#29778).
    nd.gray_before_linear.clone_from(&sdoc.gray_before_linear);
    nd.patterns.clone_from(&sdoc.patterns);
    nd.global_light = sdoc.global_light;
    nd.text_styles.clone_from(&sdoc.text_styles);
    // A name other than the copy's own was typed (#9023).
    let mut typed = None;
    for id in &ids {
        let mut l = sdoc.layer(*id).ok_or(EngineError::NoLayer(*id))?.duplicate();
        // The Background stays one in the new document and keeps its name, whatever an action recorded (#28113).
        if ids.len() == 1
            && !sdoc.is_background(*id)
            && let Some(name) = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())
        {
            if l.name != name {
                typed = Some(name.to_string());
            }
            l.name = name.to_string();
        }
        nd.layers.push(l);
    }
    // The new document holds the `lnk` records its smart objects name (#16933).
    crate::edit_cmds::copy_linked_sources(&sdoc, &mut nd)?;
    // Contents ids belong to a document: fresh ones keep the copies independent of the
    // source while preserving sharing within the batch (as `adapt_copies` does).
    let mut contents = HashMap::new();
    let smart_ids: Vec<_> = nd.walk().into_iter().filter_map(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)).then_some(l.id)).collect();
    for id in smart_ids {
        if let Some(l) = nd.layer_mut(id)
            && let LayerContent::Smart(sm) = &mut l.content
        {
            sm.contents_id = *contents.entry(sm.contents_id).or_insert_with(SmartContentsId::fresh);
        }
    }
    // The new document gets the styles its type uses.
    adopt_text_styles(&mut nd, &TextStyles::default())?;
    // Its own Basic Paragraph is the source's: type that inherits from it must not gain overrides.
    nd.text_styles.basic.clone_from(&sdoc.text_styles.basic);
    let new_ids: Vec<LayerId> = nd.layers.iter().map(|l| l.id).collect();
    // Keep the copies in the opening snapshot and use a layer-free document for undo.
    let layers = std::mem::take(&mut nd.layers);
    let mut before = nd.clone();
    nd.layers = layers;
    let index = s.add_document(nd, None);
    if let (Some(name), [id]) = (typed, new_ids.as_slice()) {
        crate::type_cmds::note_typed_name(s, *id, &name);
    }
    crate::layer_multi_cmds::reselect(s, new_ids.clone(), new_ids.last().copied());
    if let Some(st) = s.active_mut() {
        // add_document can replace the ID to avoid collisions with open documents or clone sources.
        before.id = st.doc.id;
        st.history.set_current_layers(Default::default());
        st.history.record("Duplicate Layer", Arc::new(before), st.layer_target());
        // The copies have never been saved; closing the new document must ask before discarding them.
        st.saved_revision = 0;
    }
    let mut out = json!({"document": index, "layers": new_ids.iter().map(|l| l.0).collect::<Vec<_>>()});
    if let [one] = new_ids.as_slice()
        && let Some(map) = out.as_object_mut()
    {
        map.insert("layer".into(), json!(one.0));
    }
    Ok(out)
}

/// The topmost artboard of `ddoc` whose rectangle takes more than a tenth of the width and more than a tenth of the
/// height of `bounds` moved by `dx`, `dy`, as measured in the reference application (#27138). Hidden and locked
/// artboards were not measured. As for other new content ([`crate::layer_place::Place::AutoEditable`]), a hidden one is
/// passed over and a locked one keeps the copy out.
fn board_taking(ddoc: &Document, bounds: Rect, dx: i32, dy: i32) -> Option<(LayerId, Rect)> {
    // Tenfold in i64: exact, and out of reach of any coordinate.
    let takes = |(a0, a1): (i32, i32), (b0, b1): (i32, i32), d: i32| {
        let (a0, a1) = (i64::from(a0) + i64::from(d), i64::from(a1) + i64::from(d));
        10 * (a1.min(i64::from(b1)) - a0.max(i64::from(b0))) > a1 - a0
    };
    let on = |b: Rect| takes((bounds.x0, bounds.x1), (b.x0, b.x1), dx) && takes((bounds.y0, bounds.y1), (b.y0, b.y1), dy);
    let (id, _, board) = ddoc.artboards().into_iter().rev().find(|(id, _, board)| on(board.rect) && ddoc.layer(*id).is_some_and(|l| l.visible))?;
    let locks = &ddoc.layer(id)?.locks;
    let locked = locks.all || locks.pixels || locks.transparency || locks.position || locks.artboard;
    (!locked).then_some((id, board.rect))
}

/// The destination's artboard `artboardId` or `artboard` (its name) picks (#14613), with its rectangle; `None` when both
/// are absent or null. One that is not a top-level artboard of the destination is an error. The id is exact; with
/// several artboards of the name, the name means the topmost in the stack.
fn destination_artboard(ddoc: &Document, p: &Value) -> Result<Option<(LayerId, Rect)>> {
    if let Some(value) = p.get("artboardId").filter(|v| !v.is_null()) {
        let id = value.as_u64().map(LayerId).ok_or_else(|| bad(format!("`artboardId` must be an artboard's layer id, not {value}")))?;
        return ddoc
            .artboards()
            .into_iter()
            .find(|(board, ..)| *board == id)
            .map(|(id, _, board)| Some((id, board.rect)))
            .ok_or_else(|| bad(format!("`artboardId` {} is not an artboard of the destination document", id.0)));
    }
    match p.get("artboard") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => ddoc
            .artboards()
            .into_iter()
            .rfind(|(_, n, _)| *n == name.as_str())
            .map(|(id, _, board)| Some((id, board.rect)))
            .ok_or_else(|| bad(format!("`artboard` `{name}` is not an artboard of the destination document"))),
        Some(other) => Err(bad(format!("`artboard` must be an artboard's name, not {other}"))),
    }
}

/// The artboard of the same document that `layer.duplicate`'s `artboardId` or `artboard` picks for the copy of layer `id`
/// (#27140), with its rectangle. `None` without one, and for the artboard the layer is already on: the copy then stays
/// beside its original. A group or an artboard was not measured and can't go into another one yet.
pub(crate) fn duplicate_board(doc: &Document, id: LayerId, p: &Value) -> Result<Option<(LayerId, Rect)>> {
    let board = destination_artboard(doc, p).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => EngineError::BadParams { cmd: "layer.duplicate".into(), msg },
        e => e,
    })?;
    let Some(board) = board.filter(|(board, _)| doc.artboard_of(id) != Some(*board)) else { return Ok(None) };
    if doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Group(_))) {
        return Err(EngineError::BadParams { cmd: "layer.duplicate".into(), msg: "a group or an artboard can't be duplicated into another artboard".into() });
    }
    Ok(Some(board))
}

/// Puts `copy`, a duplicate of layer `id`, on top of the artboard `board` of the same document (#27140), at the place it
/// has relative to its own artboard, or to the canvas outside every artboard. One that would lie wholly off the board is
/// centred in it. Its masks come along, linked or not.
pub(crate) fn insert_on_board(doc: &mut Document, id: LayerId, mut copy: Layer, (board, rect): (LayerId, Rect)) -> Result<LayerId> {
    let own = doc.artboard_of(id).and_then(|b| doc.layer(b)).and_then(Layer::artboard).map_or(Rect::EMPTY, |b| b.rect);
    // Linked masks are measured and moved with the layer; the copy gets its own links back below.
    let mask_linked = copy.mask.as_mut().map(|m| std::mem::replace(&mut m.linked, true));
    let vector_linked = copy.vector_mask.as_mut().map(|m| std::mem::replace(&mut m.linked, true));
    prepare_shapes(std::slice::from_mut(&mut copy), doc, false);
    let snapshot = doc.clone();
    let paints = photocraft_compose::shape_paint::ShapePaints::new(&snapshot);
    // Every pixel the copy stores moves, also the clear ones that keep a colour, which the measure below leaves out.
    let mut moved = stored_bounds(&copy).union(&mask_bounds(&copy));
    if matches!(copy.content, LayerContent::Adjustment(_) | LayerContent::Filter(_)) {
        moved = moved.union(&moving_pixels(&copy, &snapshot, &paints));
    }
    // One layer with linked masks only, so nothing stays behind. A filter layer has no place of its own.
    let placement = match copy.content {
        LayerContent::Filter(_) => None,
        _ => copy_placement(&copy, false, &snapshot, rect, &paints, &mut moved),
    };
    let placed = match placement {
        Some(CopyPlacement::Bounds(r) | CopyPlacement::Unbounded(r)) => r,
        _ => Rect::EMPTY,
    };
    // In i64: a board can lie at either end of the coordinates (#931). Each axis: the layer, the board, the own origin.
    let axes = [(placed.x0, placed.x1, rect.x0, rect.x1, own.x0), (placed.y0, placed.y1, rect.y0, rect.y1, own.y0)]
        .map(|(p0, p1, b0, b1, o)| [p0, p1, b0, b1, o].map(i64::from));
    // Nothing that has a place (an unmasked fill or adjustment, an empty layer) keeps its own.
    let off = !placed.is_empty() && axes.iter().any(|[p0, p1, b0, b1, o]| *p1 <= *o || *p0 >= o + (b1 - b0));
    let [dx, dy] = axes.map(|[p0, p1, b0, b1, o]| {
        if !off {
            return b0 - o;
        }
        // Centred as measured: right or down it ends on the last whole pixel before the centre, left or up on the
        // centre (a half rounded down). One pixel on a board one pixel wide or high would end beside it: it stays on.
        let twice = (b0 + b1) - (p0 + p1);
        if twice > 0 { (twice - 1).div_euclid(2).max(b0 - p1 + 1) } else { twice.div_euclid(2) }
    });
    let fits = |v: i32, d: i64| i32::try_from(i64::from(v) + d).is_ok();
    let (Ok(sx), Ok(sy), true) = (i32::try_from(dx), i32::try_from(dy), fits(moved.x0, dx) && fits(moved.x1, dx) && fits(moved.y0, dy) && fits(moved.y1, dy))
    else {
        return Err(EngineError::Other("the copy would land outside the coordinates a layer can have on that artboard".into()));
    };
    crate::commands::translate_layer(&snapshot, &mut copy, sx, sy);
    crate::vector_cmds::translate_vectors(&snapshot, &mut copy, f64::from(sx), f64::from(sy));
    if let (Some(m), Some(linked)) = (copy.mask.as_mut(), mask_linked) {
        m.linked = linked;
    }
    if let (Some(m), Some(linked)) = (copy.vector_mask.as_mut(), vector_linked) {
        m.linked = linked;
    }
    let top = doc.layer(board).and_then(Layer::children).and_then(<[Layer]>::last).map(|l| l.id);
    if top.is_some() {
        return Ok(crate::layer_place::insert_new(doc, top, copy, crate::layer_place::Place::Above));
    }
    // Nothing below it on the empty board to clip to.
    copy.clipped = false;
    let nid = copy.id;
    doc.layer_mut(board).and_then(Layer::children_mut).ok_or(EngineError::NoLayer(board))?.push(copy);
    Ok(nid)
}

/// The `start_params` hook: a journaled step names the document a tab index picked (#32900) and the artboard its
/// `artboardId` picked, since neither means anything among other open documents. Resolved before the copy runs: it can
/// make the destination the active document, and the tabs can move while it runs as a job.
pub(crate) fn journal_names(s: &Session, id: &str, params: &Value) -> Option<Value> {
    if id != CMD && id != "layer.duplicate" {
        return None;
    }
    let mut params = params.clone();
    journal_artboard(s, id, &mut params);
    if id == CMD
        && let Ok(Some(dest)) = doc_index(s, &params, "document")
    {
        params["document"] = json!(s.documents()[dest].doc.name);
    }
    Some(params)
}

/// [`journal_names`] for the artboard.
fn journal_artboard(s: &Session, id: &str, params: &mut Value) {
    let Some(board) = params.get("artboardId").map(|v| v.as_u64().map(LayerId)) else { return };
    // Duplicate Layer takes an artboard only within the active document (#27140).
    let doc = match params.get("document").and_then(Value::as_str).filter(|_| id == CMD) {
        // Of several documents of the name, the one the copy goes to ([`destination`]): the first that is not the source,
        // whose artboard ids may repeat the destination's. With none but the source, the step copies within it.
        Some(name) => {
            let src = doc_index(s, params, "source").ok().flatten().or_else(|| s.active_index());
            let named = || s.documents().iter().enumerate().filter(|(_, d)| d.doc.name == name);
            named().find(|(i, _)| Some(*i) != src).or_else(|| named().next()).map(|(_, d)| &d.doc)
        }
        None => {
            let dest = if id == CMD { doc_index(s, params, "document") } else { Ok(s.active_index()) };
            dest.ok().flatten().and_then(|dest| s.documents().get(dest)).map(|d| &d.doc)
        }
    };
    let layer = board.and_then(|board| doc.and_then(|d| d.layer(board)));
    // A name alone means the topmost artboard of that name. Duplicate Layer's step keeps the id of another one, so a
    // replay in the same document puts the copy on that artboard or fails, and never on a different one (#27140).
    let topmost = |name: &str| doc.and_then(|d| d.artboards().into_iter().rfind(|(_, n, _)| *n == name)).map(|(top, ..)| top);
    let keep_id = id != CMD && layer.is_some_and(|l| topmost(&l.name).is_some_and(|top| Some(top) != board));
    let Some(p) = params.as_object_mut() else { return };
    if keep_id {
        p.remove("artboard");
        return;
    }
    p.remove("artboardId");
    if let Some(layer) = layer {
        p.insert("artboard".into(), json!(layer.name.clone()));
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Copy Layers to Document",
        menu: &[],
        shortcut: None,
        params: r##"{"document":index|str (destination: its tab's index, or its name, which a recorded step keeps; a played step without `source`, `layers`, `selectionOnly`, `center`, `at` or `offset` duplicates in the active document when no other open document has the name),"layers":[id,…]?=the source's selected layers,"source":index?=active,"selectionOnly":bool=false (copy selected pixels from one raster layer),"center":bool=false (centre on the destination's canvas),"centerOutside":bool=false (this is Duplicate Layer: a copy, other than an artboard, that lands right below clipped layers releases them, whether or not it is centred; centre only copies that would land wholly off the destination's canvas; without `artboard`, a destination whose active layer is inside an artboard takes the copies into that artboard as `artboard` does; with a layer outside every artboard or an artboard itself active there, or no layer active, and without `center` or `at`, one layer with pixels is not centred and goes into the topmost artboard that takes more than a tenth of its width and of its height; artboards copied without other layers, `center`, `at` or `offset` land right of the destination's artboards and layers, or of their own source position when it has no artboard; a copied artboard past the canvas grows it; layers that all come from one artboard count from its origin instead of the canvas's, unless `center`, `at` or `offset` places them),"at":[x,y]? (centre the copies on this point),"offset":[dx,dy]?=[0,0] (from their place in the source),"name":str? (one layer: the copy's name),"activate":bool=true (false: the active document stays active),"artboard":str? (an artboard of the destination, by name, the topmost of that name: the copies go inside it at their source position (from their own artboard's origin when they all come from one) offset by its origin, centred in it when that puts them wholly off it),"artboardId":int? (the same by layer id, instead of `artboard`: exact when several artboards share a name)}"##,
        enabled,
        run: copy_to_document,
        journal: true,
    }]
}

#[cfg(test)]
mod tests;
