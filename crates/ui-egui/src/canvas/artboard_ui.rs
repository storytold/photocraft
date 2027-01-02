//! Artboards in the shell: the page frames and loose-work holes the canvas draws its pasteboard
//! from, and the Properties panel section (X/Y/W/H, preset, background). Everything that changes
//! the document is `layer.artboard.set` and friends. View › Fit Artboard on Screen is the
//! canvas's `ViewCommands::FitArtboard`, aimed at the active frame `pages` marks.

use std::sync::Arc;

use craft::behavior::EditEvent;
use craft::behavior::kurbo::{Rect as DocRect, Size};
use craft::draw::ui::artboard::{ArtboardBackground as BoardBackground, ArtboardItem, ArtboardPreset, ArtboardProperties, ArtboardWords};
use craft::theme::Srgba;
use craft::ui::canvas::PageFrame;
use craft::ui::runtime::env::Env;
use photocraft_color::BlendMode;
use photocraft_doc::{ArtboardBackground, Document, Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// A document rect in the framework's document units. Each i32 coordinate widens on its own
/// before any arithmetic: a board near ±2^30, or one whose far edge saturated at `i32::MAX`,
/// overflows an i32 sum (#981).
fn doc_rect(r: photocraft_geom::Rect) -> DocRect {
    DocRect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1))
}

/// One frame per artboard of document `idx`, in `doc.artboards()` order. The active layer's board
/// is the active frame, the others are marked inactive. The frames carry no fill: the document
/// picture paints each board's background.
pub(crate) fn pages(app: &PhotocraftApp, idx: usize) -> Arc<[PageFrame]> {
    let Some(st) = app.session.documents().get(idx) else { return Arc::new([]) };
    let show_names = app.ui.view.shows(!app.session.prefs().artboard_names_hidden);
    app.doc_queries.pages(&app.session, st, show_names, || {
        let active = st.active_layer.and_then(|id| st.doc.artboard_of(id));
        st.doc
            .artboards()
            .into_iter()
            .map(|(id, name, a)| {
                let frame = PageFrame::new(doc_rect(a.rect)).active(active == Some(id));
                if show_names { frame.name(name) } else { frame }
            })
            .collect()
    })
}

/// Where visible layers outside the boards draw. Loose work stays over the pasteboard (#5712).
/// Pixels spanning the canvas (a bounded pixel layer or smart object, also inside ordinary groups)
/// open it unless a canvas-wide fill above them keeps the pasteboard; a fill under opaque
/// canvas-wide pixels is hidden and doesn't (#19313). A visible Background opens the part it covers
/// when no other canvas-wide layer is visible (#17309). The framework subtracts these rects and the
/// pages from the pasteboard.
pub(crate) fn uncovered(doc: &Document) -> Vec<DocRect> {
    let canvas = doc.bounds();
    let background = doc.background();
    let background_id = background.map(|layer| layer.id);
    let mut regions = Vec::new();
    let mut wide = CanvasWide { canvas, mode: doc.mode, layer: false, pixels: false, fill: false };
    // A layer at 0% opacity composites nothing: it neither opens, covers nor hides the Background.
    for layer in doc.layers.iter().filter(|l| l.visible && l.opacity > 0.0 && !is_artboard(l) && Some(l.id) != background_id) {
        let Some(bounds) = photocraft_compose::composite_bounds(layer, canvas) else {
            wide.layer = true;
            wide.fill |= shows_fill(layer, 0);
            continue;
        };
        if bounds.is_empty() {
            continue;
        }
        if bounds.contains_rect(&canvas) {
            wide.layer = true;
            wide.add(layer, true, 0);
        } else {
            regions.push(doc_rect(bounds));
        }
    }
    if canvas.is_empty() {
        return regions;
    }
    if wide.pixels && !wide.fill {
        regions.push(doc_rect(canvas));
    } else if let Some(layer) = background.filter(|layer| layer.visible && !wide.layer) {
        // Only where the Background has pixels: a board past the edge grows the canvas but not
        // the Background, so a deleted board's area there is pasteboard again (#9549).
        let extent = photocraft_compose::composite_bounds(layer, canvas).unwrap_or(canvas);
        if !extent.is_empty() {
            regions.push(doc_rect(extent));
        }
    }
    regions
}

/// The visible canvas-wide layers outside the boards, added bottom to top.
struct CanvasWide {
    canvas: photocraft_geom::Rect,
    mode: photocraft_color::ColorMode,
    /// Some canvas-wide layer is visible: it hides the Background.
    layer: bool,
    /// Pixels (a pixel layer or a smart object) span the canvas.
    pixels: bool,
    /// A canvas-wide fill that no opaque canvas-wide pixels above it hide.
    fill: bool,
}

impl CanvasWide {
    /// Adds `layer`, which spans the canvas, and inside an ordinary group its canvas-wide
    /// descendants, bottom to top. `passes` says whether the groups around it show an opaque
    /// layer as it is, so that it hides what lies below. A layer or group at 0% opacity composites
    /// nothing, so it neither opens nor covers anything.
    fn add(&mut self, layer: &Layer, passes: bool, depth: usize) {
        if layer.opacity <= 0.0 {
            return;
        }
        match &layer.content {
            LayerContent::Raster(_) | LayerContent::Smart(_) => {
                self.pixels = true;
                // Only checked over a fill: reading the alpha scans the canvas (whole tiles once).
                if self.fill && passes && plain(layer, self.mode) && layer.surface().is_some_and(|s| opaque_over(s, self.canvas)) {
                    self.fill = false;
                }
            }
            LayerContent::Fill(_) => self.fill = true,
            LayerContent::Group(g) if g.artboard.is_none() && depth < photocraft_doc::MAX_GROUP_DEPTH => {
                let passes = passes && matches!(layer.blend, BlendMode::Normal | BlendMode::PassThrough) && plain(layer, self.mode);
                for child in g.children.iter().filter(|c| c.visible && !is_artboard(c)) {
                    if photocraft_compose::composite_bounds(child, self.canvas).is_some_and(|b| !b.is_empty() && b.contains_rect(&self.canvas)) {
                        self.add(child, passes, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether `layer` composites its pixels as they are: unclipped, at full opacity and fill, with no
/// masks, effects, channel restrictions, Blend If or advanced blending (`Normal` mode is checked
/// by the caller for groups, which may also pass through).
fn plain(layer: &Layer, mode: photocraft_color::ColorMode) -> bool {
    (layer.is_group() || layer.blend == BlendMode::Normal)
        && !layer.clipped
        && layer.opacity >= 1.0
        && layer.fill_opacity >= 1.0
        && !layer.mask.as_ref().is_some_and(|m| m.enabled)
        && !layer.vector_mask.as_ref().is_some_and(|m| m.enabled)
        && !photocraft_compose::effects::has_effects(layer)
        && layer.excluded_channels == 0
        && !photocraft_compose::blend_if_active(layer, mode)
        && layer.advanced.is_default()
}

/// Whether every pixel of `surface` inside `canvas` is fully opaque. A whole tile inside the canvas
/// is scanned once per copy-on-write tile ([`opaque_tiles`]), so a change that leaves the pixels
/// alone (a layer selection moves the document revision) doesn't scan them again; the edge tiles
/// the canvas cuts are scanned over their part inside it, and missing tiles read the default
/// pixel. Tiles run in parallel on native targets and stop at the first transparent one.
fn opaque_over(surface: &photocraft_raster::Surface, canvas: photocraft_geom::Rect) -> bool {
    let format = surface.format();
    if !format.alpha {
        return true;
    }
    let Some(alpha) = format.channels().checked_sub(1) else { return false };
    let default_opaque = surface.default_pixel().get(alpha).is_some_and(|a| *a >= 1.0);
    let tile_opaque = |coord: photocraft_geom::TileCoord| {
        let whole = coord.rect();
        let part = whole.intersect(&canvas);
        match surface.tile(coord) {
            None => default_opaque,
            Some(tile) if part == whole => opaque_tiles::opaque(tile, &format, || rows_opaque(surface, part, alpha)),
            Some(_) => rows_opaque(surface, part, alpha),
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        canvas.tiles().collect::<Vec<_>>().into_par_iter().all(tile_opaque)
    }
    #[cfg(target_arch = "wasm32")]
    {
        canvas.tiles().all(tile_opaque)
    }
}

/// Whether every pixel of `surface` in `rect` has full alpha (channel `alpha`).
fn rows_opaque(surface: &photocraft_raster::Surface, rect: photocraft_geom::Rect, alpha: usize) -> bool {
    let mut row = vec![0.0; rect.width() as usize];
    (rect.y0..rect.y1).all(|y| {
        surface.sample_row_strided(y, rect.x0, 1, alpha, &mut row);
        row.iter().all(|a| *a >= 1.0)
    })
}

/// Whole-tile opacity cached by copy-on-write tile identity, like the compositor's content-bounds
/// cache (`photocraft_compose::bounds`). An entry holds a `Weak` to its tile: the allocation can't
/// be reused for another tile while it lives, and a surface writes a tile only through
/// `Arc::get_mut` or `Arc::make_mut`, which refuse or move one that has weak references, so the
/// write lands in a new allocation and an entry never names changed pixels.
mod opaque_tiles {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

    use photocraft_color::PixelFormat;
    use photocraft_raster::Tile;

    struct Entry {
        tile: Weak<Tile>,
        format: PixelFormat,
        opaque: bool,
    }

    /// Entries past this many are swept of dead tiles (then twice the survivors, at least this).
    const MIN_SWEEP: usize = 1 << 14;

    struct Cache {
        entries: HashMap<usize, Entry>,
        sweep_at: usize,
    }

    fn cache() -> &'static Mutex<Cache> {
        static C: OnceLock<Mutex<Cache>> = OnceLock::new();
        C.get_or_init(|| Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP }))
    }

    fn hit(cache: &Cache, tile: &Arc<Tile>, format: &PixelFormat) -> Option<bool> {
        let entry = cache.entries.get(&(Arc::as_ptr(tile) as usize))?;
        (entry.format == *format && entry.tile.upgrade().is_some_and(|t| Arc::ptr_eq(&t, tile))).then_some(entry.opaque)
    }

    /// Whether `tile` (of a surface in `format`) is opaque throughout: the cached answer, else
    /// `scan`'s, run without holding the lock and kept only when no scratch read failed under it.
    pub(super) fn opaque(tile: &Arc<Tile>, format: &PixelFormat, scan: impl FnOnce() -> bool) -> bool {
        if let Some(opaque) = hit(&cache().lock().unwrap_or_else(PoisonError::into_inner), tile, format) {
            return opaque;
        }
        let generation = photocraft_raster::spill::read_error_generation();
        let opaque = scan();
        if photocraft_raster::spill::check_since(generation).is_ok() && tile.scratch_health().is_ok() {
            let mut c = cache().lock().unwrap_or_else(PoisonError::into_inner);
            if c.entries.len() > c.sweep_at {
                c.entries.retain(|_, e| e.tile.strong_count() > 0);
                c.sweep_at = (c.entries.len().saturating_mul(2)).max(MIN_SWEEP);
            }
            c.entries.insert(Arc::as_ptr(tile) as usize, Entry { tile: Arc::downgrade(tile), format: *format, opaque });
        }
        opaque
    }

    /// The cached answer for `tile`, if any.
    #[cfg(test)]
    pub(super) fn cached(tile: &Arc<Tile>, format: &PixelFormat) -> Option<bool> {
        hit(&cache().lock().unwrap_or_else(PoisonError::into_inner), tile, format)
    }
}

/// Whether `layer` is a fill, or an ordinary group holding a visible fill that composites something
/// (a descendant at 0% opacity composites nothing).
fn shows_fill(layer: &Layer, depth: usize) -> bool {
    if !layer.visible || layer.opacity <= 0.0 {
        return false;
    }
    match &layer.content {
        LayerContent::Fill(_) => true,
        LayerContent::Group(g) if g.artboard.is_none() && depth < photocraft_doc::MAX_GROUP_DEPTH => g.children.iter().any(|c| shows_fill(c, depth + 1)),
        _ => false,
    }
}

fn is_artboard(l: &Layer) -> bool {
    matches!(&l.content, photocraft_doc::LayerContent::Group(g) if g.artboard.is_some())
}

/// The size presets the Properties section offers, from the engine's list.
fn presets() -> Vec<ArtboardPreset> {
    photocraft_engine::artboard_cmds::PRESETS.iter().map(|&(name, w, h)| ArtboardPreset::new(name, Size::new(f64::from(w), f64::from(h)))).collect()
}

/// The framework's snapshot of the artboard `layer` holds.
fn board_item(layer: &Layer, a: &photocraft_doc::Artboard) -> ArtboardItem {
    let mut item = ArtboardItem::new(layer.name.clone(), doc_rect(a.rect));
    item.background = match a.background {
        ArtboardBackground::White => BoardBackground::White,
        ArtboardBackground::Black => BoardBackground::Black,
        ArtboardBackground::Transparent => BoardBackground::Transparent,
        ArtboardBackground::Custom(c) => BoardBackground::Custom(Srgba::from_rgb_array(c.to_rgb())),
    };
    item
}

/// The canvas position of the artboards' zero point, which the panel's X and Y count from (#31362).
fn origin(app: &PhotocraftApp) -> [f64; 2] {
    app.session.active().map_or([0.0; 2], |st| st.doc.artboard_origin.map(f64::from))
}

/// Selected artboards in bottom-to-top layer stack order when the selection consists solely of
/// two or more artboards including `layer` (#31354). The first element is the lowest selected board.
fn selected_artboards(app: &PhotocraftApp, layer: &Layer) -> Option<Vec<Layer>> {
    let st = app.session.active()?;
    let sel = st.selected_layers();
    if sel.len() <= 1 || !sel.contains(&layer.id) || !sel.iter().all(|id| st.doc.layer(*id).is_some_and(|l| l.artboard().is_some())) {
        return None;
    }
    let boards: Vec<Layer> = st.doc.layers.iter().filter(|l| l.artboard().is_some() && sel.contains(&l.id)).cloned().collect();
    // Selections where any selected artboard is locked keep single-board behaviour so multi-board edits never bypass locks (#31354).
    if boards.iter().any(|l| l.locks.all || l.locks.position || l.locks.artboard) {
        return None;
    }
    (boards.len() > 1).then_some(boards)
}

/// Which single rect field (`"width"`, `"height"`, `"x"`, or `"y"`) an `ArtboardProperties` edit
/// event came from, matching its resolved label against [`ArtboardWords`].
fn rect_axis_from_label(ui: &egui::Ui, label: &str) -> Option<&'static str> {
    let env = Env::of(ui);
    let view = env.view();
    let words = view.words::<ArtboardWords>();
    if label == view.resolve(&words.width_name).as_str() {
        Some("width")
    } else if label == view.resolve(&words.height_name).as_str() {
        Some("height")
    } else if label == view.resolve(&words.x).as_str() {
        Some("x")
    } else if label == view.resolve(&words.y).as_str() {
        Some("y")
    } else {
        None
    }
}

fn rect_axis_fallback(before: DocRect, after: DocRect) -> Option<&'static str> {
    if (after.width() - before.width()).abs() > 0.5 {
        Some("width")
    } else if (after.height() - before.height()).abs() > 0.5 {
        Some("height")
    } else if (after.x0 - before.x0).abs() > 0.5 {
        Some("x")
    } else if (after.y0 - before.y0).abs() > 0.5 {
        Some("y")
    } else {
        None
    }
}

fn rect_axis_param(layer_ids: &[u64], axis: &'static str, rect: DocRect, coalesce: Option<u64>) -> Value {
    let mut p = match axis {
        "width" => json!({"layers": layer_ids, "resizeLayers": true, "width": rect.width().round()}),
        "height" => json!({"layers": layer_ids, "resizeLayers": true, "height": rect.height().round()}),
        "x" => json!({"layers": layer_ids, "x": rect.x0.round()}),
        _ => json!({"layers": layer_ids, "y": rect.y0.round()}),
    };
    if let Some(g) = coalesce {
        p["coalesce"] = json!(format!("artboards-rect-{g}"));
    }
    p
}

/// Runs a `layer.artboard.set` the Properties section asked for: a field edit, or the OK of its custom background
/// colour. One that changes the board switches the Move tool to the Artboard tool; one that leaves the board as it was
/// (a typed width of 180.1 rounds back to 180) keeps the tool. An edit of several boards (`layers`) counts as a change
/// when any listed board's rect, background or preset differs, or the canvas origin or size moved.
pub(crate) fn set_from_properties(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let id = params.get("layer").and_then(Value::as_u64).map(LayerId);
    let board = |app: &PhotocraftApp| app.session.active()?.doc.layer(id?)?.artboard().cloned();
    let several: Vec<LayerId> =
        params.get("layers").and_then(Value::as_array).map_or_else(Vec::new, |ids| ids.iter().filter_map(Value::as_u64).map(LayerId).collect());
    // The listed boards, with the canvas origin and size: a board moved past the left or top edge of the canvas shifts
    // the document, and can be stored at the numbers it had.
    let boards = |app: &PhotocraftApp| {
        app.session
            .active()
            .map(|st| (several.iter().map(|id| st.doc.layer(*id).and_then(Layer::artboard).cloned()).collect::<Vec<_>>(), st.doc.artboard_origin, st.doc.size))
    };
    let before = board(app);
    let before_several = boards(app);
    let result = app.run("layer.artboard.set", params)?;
    let changed_one = before.zip(board(app)).is_some_and(|(old, new)| {
        // The rect the command was asked for, not the stored one: a board moved past the left or top edge of the
        // canvas shifts the document, and can be stored at the numbers it had.
        let r = old.rect;
        result["rect"] != json!([r.x0, r.y0, r.width(), r.height()]) || new.background != old.background || new.preset != old.preset
    });
    let changed_several = !several.is_empty() && before_several != boards(app);
    let changed = changed_one || changed_several;
    if changed && crate::panels::layers_events::move_is_current(app) {
        crate::tool_memory::select(app, crate::state::Tool::Artboard);
    }
    Ok(result)
}

/// Properties panel for an artboard (or several selected artboards, showing the lowest selected
/// board in the layer stack and applying each edited property to all of them, #31354).
pub fn properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let multi = selected_artboards(app, layer);
    let shown = multi.as_ref().map_or(layer, |boards| &boards[0]);
    let Some(a) = shown.artboard() else { return };
    let layer_ids: Option<Vec<u64>> = multi.as_ref().map(|boards| boards.iter().map(|b| b.id.0).collect());
    let mut item = board_item(shown, a);
    let [ox, oy] = origin(app);
    item.rect = DocRect::new(item.rect.x0 - ox, item.rect.y0 - oy, item.rect.x1 - ox, item.rect.y1 - oy);
    let presets = presets();
    let out = ArtboardProperties::new(&item, &presets).show(ui);
    let id = shown.id.0;
    let mut edits: Vec<Value> = Vec::new();
    if let Some(i) = out.preset {
        // The engine resizes from the preset's name; the rect events of the same pick are not sent.
        if let Some(preset) = presets.get(i) {
            edits.push(match &layer_ids {
                Some(ids) => json!({"layers": ids, "preset": preset.name}),
                None => json!({"layer": id, "preset": preset.name}),
            });
        }
    } else {
        for event in out.rect.iter() {
            let axis_key = |g: u64| egui::Id::unique(("artboard-prop-axis", g));
            match event {
                EditEvent::Begin { id: g, label, .. } => {
                    if let Some(axis) = rect_axis_from_label(ui, label.as_ref()) {
                        ui.ctx().data_mut(|d| d.insert_temp(axis_key(g.0), axis));
                    }
                }
                EditEvent::Cancel { id: g, .. } => {
                    ui.ctx().data_mut(|d| d.remove_temp::<&'static str>(axis_key(g.0)));
                }
                EditEvent::Update { id: g, value, .. } => {
                    let axis = ui.ctx().data(|d| d.get_temp::<&'static str>(axis_key(g.0))).or_else(|| rect_axis_fallback(item.rect, *value));
                    if let Some(p) = build_rect_edit(id, layer_ids.as_deref(), *value, Some(g.0), axis) {
                        edits.push(p);
                    }
                }
                EditEvent::Commit { id: g, after, .. } => {
                    let axis = ui.ctx().data_mut(|d| d.remove_temp::<&'static str>(axis_key(g.0))).or_else(|| rect_axis_fallback(item.rect, *after));
                    if let Some(p) = build_rect_edit(id, layer_ids.as_deref(), *after, Some(g.0), axis) {
                        edits.push(p);
                    }
                }
                EditEvent::Set { after, label, .. } => {
                    let axis = rect_axis_from_label(ui, label.as_ref()).or_else(|| rect_axis_fallback(item.rect, *after));
                    if let Some(p) = build_rect_edit(id, layer_ids.as_deref(), *after, None, axis) {
                        edits.push(p);
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(bg) = out.background {
        let name = match bg {
            BoardBackground::White => "white",
            BoardBackground::Black => "black",
            BoardBackground::Transparent => "transparent",
            _ => "custom",
        };
        edits.push(match &layer_ids {
            Some(ids) => json!({"layers": ids, "background": name}),
            None => json!({"layer": id, "background": name}),
        });
    }
    for mut p in edits {
        // The command takes canvas coordinates. An edit before this one may have moved the zero point.
        for (key, origin) in ["x", "y"].into_iter().zip(origin(app)) {
            if let Some(shown) = p.get(key).and_then(Value::as_f64) {
                p[key] = json!(shown + origin);
            }
        }
        if let Err(e) = set_from_properties(app, p) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    if let Some(request) = out.pick_color {
        let title = request.title.as_ref().map_or_else(|| crate::color_picker_ui::title_for(tl!("Color")), |t| t.as_str().to_string());
        let rgb = if matches!(item.background, BoardBackground::Black) { [0.0; 3] } else { request.color.map_or([1.0; 3], Srgba::to_rgb_array) };
        let base = match &layer_ids {
            Some(ids) => json!({"layers": ids, "background": "custom"}),
            None => json!({"layer": id, "background": "custom"}),
        };
        crate::color_picker_ui::open_for_command(app, &title, rgb, "layer.artboard.set", base);
    }
}

fn build_rect_edit(id: u64, layer_ids: Option<&[u64]>, rect: DocRect, coalesce: Option<u64>, axis: Option<&'static str>) -> Option<Value> {
    if let Some(ids) = layer_ids {
        return axis.map(|axis| rect_axis_param(ids, axis, rect, coalesce));
    }
    let mut p = json!({"layer": id, "x": rect.x0.round(), "y": rect.y0.round(), "width": rect.width().round(), "height": rect.height().round()});
    if let Some(g) = coalesce {
        p["coalesce"] = json!(format!("artboard-{id}-rect-{g}"));
    }
    Some(p)
}

#[cfg(test)]
#[path = "artboard_properties_picker_start_tests.rs"]
mod artboard_properties_picker_start_tests;

#[cfg(test)]
#[path = "artboard_properties_several_tests.rs"]
mod artboard_properties_several_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (Box<PhotocraftApp>, egui::Context) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 50})).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        (app, ctx)
    }

    #[test]
    fn layers_outside_the_boards_show_over_the_pasteboard() {
        // #5712: a board drawn left of earlier work must not cover it with pasteboard.
        let (mut app, _) = app();
        app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 50]})).unwrap();
        let mut doc = (*app.session.active().unwrap().doc).clone();
        // Only the loose layer should open the pasteboard in this case.
        doc.background_mut().unwrap().visible = false;
        let mut px = photocraft_doc::Layer::raster("Work", doc.pixel_format());
        px.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(60, 10, 80, 30), &[1.0, 0.0, 0.0, 1.0]);
        doc.layers.insert(0, px);
        assert_eq!(uncovered(&doc), vec![DocRect::new(60.0, 10.0, 80.0, 30.0)]);
    }

    #[test]
    fn full_canvas_pixel_layers_open_the_canvas() {
        // An ordinary pixel layer filling the whole canvas draws around the boards (#18169), with or without a Background.
        let (mut app, _) = app();
        app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 50]})).unwrap();
        let mut doc = (*app.session.active().unwrap().doc).clone();
        let canvas = doc.bounds();
        assert!(doc.background().unwrap().visible);
        let mut px = photocraft_doc::Layer::raster("Wash", doc.pixel_format());
        px.surface_mut().unwrap().fill_rect(canvas, &[0.0, 0.0, 1.0, 1.0]);
        doc.layers.push(px);
        assert_eq!(uncovered(&doc), vec![doc_rect(canvas)], "a visible Background does not hide the full-canvas layer");
        doc.background_mut().unwrap().locks.position = false;
        assert!(doc.background().is_none());
        assert_eq!(uncovered(&doc), vec![doc_rect(canvas)], "the same rule applies without a Background");
    }

    #[test]
    fn layers_with_an_opaque_default_keep_the_pasteboard() {
        let (mut app, _) = app();
        app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 50]})).unwrap();
        let mut doc = (*app.session.active().unwrap().doc).clone();
        let canvas = doc.bounds();
        assert!(doc.background().unwrap().visible);

        // An empty ordinary layer has bounded, empty content. It does not hide the Background.
        let fmt = doc.pixel_format();
        doc.layers.push(Layer::raster("Empty", fmt));
        assert_eq!(uncovered(&doc), vec![doc_rect(canvas)]);

        // An opaque default can paint anywhere even without allocated raster tiles.
        let mut wash = Layer::raster("Opaque wash", fmt);
        *wash.surface_mut().unwrap() = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 1.0]);
        for layer in [wash.clone(), Layer::group("Wash group", vec![wash])] {
            assert!(photocraft_compose::composite_bounds(&layer, canvas).is_none());
            let mut shown = doc.clone();
            shown.layers.push(layer);
            assert!(uncovered(&shown).is_empty());
        }
    }

    #[test]
    fn pages_mark_only_the_active_layers_board() {
        let (mut app, _) = app();
        app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 50]})).unwrap();
        let first = app.session.active().unwrap().doc.artboards()[0].0;
        app.run("layer.new.artboard", json!({"rect": [60, 0, 40, 50]})).unwrap();
        app.run("layer.select", json!({"layer": first.0})).unwrap();
        let i = app.session.active_index().unwrap();
        let marks: Vec<Option<bool>> = pages(&app, i).iter().map(|f| f.active).collect();
        assert_eq!(marks, vec![Some(true), Some(false)]);
    }

    #[test]
    fn comp_target_follows_selection_then_last_applied() {
        let (mut app, _) = app();
        assert_eq!(crate::comps_ui::target(&app), None);
        let a = app.run("layerComp.new", json!({})).unwrap()["comp"].as_u64().unwrap() as u32;
        let b = app.run("layerComp.new", json!({})).unwrap()["comp"].as_u64().unwrap() as u32;
        assert_eq!(crate::comps_ui::target(&app), Some(b));
        crate::comps_ui::select(&mut app, Some(a));
        assert_eq!(crate::comps_ui::target(&app), Some(a));
        crate::comps_ui::select(&mut app, Some(999));
        assert_eq!(crate::comps_ui::target(&app), Some(b));
    }
}

#[cfg(test)]
#[path = "../artboard_top_level_background_tests.rs"]
mod top_level_background_tests;

#[cfg(test)]
#[path = "artboard_outside_layers_tests.rs"]
mod artboard_outside_layers_tests;

#[cfg(test)]
#[path = "artboard_properties_origin_tests.rs"]
mod artboard_properties_origin_tests;

#[cfg(test)]
#[path = "artboard_properties_show_on_creation_tests.rs"]
mod artboard_properties_show_on_creation_tests;

#[cfg(test)]
#[path = "artboard_canvas_wide_tests.rs"]
mod artboard_canvas_wide_tests;

#[cfg(test)]
#[path = "artboard_properties_tool_switch_tests.rs"]
mod artboard_properties_tool_switch_tests;
