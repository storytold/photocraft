//! OpenType SVG glyphs: the documents of a font's `SVG ` table, drawn in their own colours and
//! gradients (#8336) through the shared bounded SVG renderer. The text colour fills only what a
//! document leaves to it (`context-fill`, `context-stroke`), and its opacity applies to the whole
//! glyph, as for COLR glyphs ([`crate::color_glyphs`]).
//!
//! A glyph is the element `glyph<id>` of its document, or the whole document when its root
//! `<svg>` carries that id. Its units are font units with y pointing
//! down from the glyph origin on the baseline, and the document's initial viewport is the em
//! square. Parsed documents are kept in a small cache: one text render looks a glyph up for its
//! ink bounds, each colour pass and the paint, and one document may hold many glyphs.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};

use craft_svg::tree::draw::{self, tiny_skia};
use craft_svg::tree::{self, usvg};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId};

use crate::raster::Xform;

/// Parsed documents kept for the next render.
const CACHE_LEN: usize = 64;
/// Filters and references [`SvgGlyph::render`] follows at most.
const MAX_FILTER_VISITS: usize = 1_000_000;
const MAX_FILTER_DEPTH: usize = 64;

/// What one glyph document may use. Glyph documents are small artwork; the limits keep a hostile
/// font from nesting deep enough to exhaust a render thread's stack or from expanding without end.
fn limits() -> tree::Limits {
    tree::Limits {
        bytes: 8 << 20,
        depth: 64,
        tree_depth: 64,
        allow_dtd: false,
        xml_nodes: 200_000,
        embedded_bytes: 4 << 20,
        embedded_depth: 2,
        embedded_raster_pixels: 16_000_000,
        ..Default::default()
    }
}

/// A parsed glyph document and its root element's id, which the parsed tree drops (it keeps the
/// ids of groups only).
struct Doc {
    tree: usvg::Tree,
    root_id: String,
}

/// One SVG glyph: its element in a parsed document.
pub(crate) struct SvgGlyph {
    doc: Arc<Doc>,
    id: String,
}

/// What a glyph draws: an element, with the transform of the group holding it, or the whole
/// document.
enum Part<'t> {
    Node(&'t usvg::Node, usvg::Transform),
    Whole,
}

/// The document (a hash of its bytes and their length), em size, text colour and edge mode a
/// cached tree was parsed for.
type Key = (u64, usize, u16, [u32; 3], bool);

static CACHE: Mutex<Vec<(Key, Option<Arc<Doc>>)>> = Mutex::new(Vec::new());

/// Whether the font has an SVG document for `id`, parsed or not.
pub(crate) fn has(font: &FontRef, id: GlyphId) -> bool {
    font.svg().ok().and_then(|t| t.glyph_data(id)).is_some()
}

/// The SVG glyph for `id`, when the font's SVG table has a document that parses within
/// [`limits`] and holds the glyph's element. `upem` sizes the initial viewport; `foreground`
/// (straight sRGB) fills `context-fill`, `context-stroke` and `currentColor`; `crisp` draws its shapes without
/// smoothed edges.
pub(crate) fn load(font: &FontRef, id: GlyphId, upem: u16, foreground: [f32; 3], crisp: bool) -> Option<Arc<SvgGlyph>> {
    let data = font.svg().ok()?.glyph_data(id)?;
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let key = (h.finish(), data.len(), upem, foreground.map(|c| (c + 0.0).to_bits()), crisp);
    let cached = CACHE.lock().ok().and_then(|cache| cache.iter().find(|(k, _)| *k == key).map(|(_, doc)| doc.clone()));
    let doc = match cached {
        Some(doc) => doc,
        None => {
            let doc = parse(data, upem, foreground, crisp).map(Arc::new);
            if let Ok(mut cache) = CACHE.lock() {
                if cache.len() >= CACHE_LEN {
                    cache.remove(0);
                }
                cache.push((key, doc.clone()));
            }
            doc
        }
    }?;
    let glyph = SvgGlyph { doc, id: format!("glyph{}", id.to_u32()) };
    glyph.part()?;
    Some(Arc::new(glyph))
}

/// A glyph document, `context-fill`, `context-stroke` and an unset `currentColor` in
/// `foreground`.
fn parse(data: &[u8], upem: u16, foreground: [f32; 3], crisp: bool) -> Option<Doc> {
    let limits = limits();
    // Gzip-compressed documents are allowed (the table's documents may be).
    let text = craft_svg::svgz::text(data, limits.bytes).ok()?;
    let fg = hex(foreground);
    let text = text.replace("context-fill", &fg).replace("context-stroke", &fg);
    // The bounded check comes before the document is read for its root below.
    tree::preflight(&text, &limits).ok()?;
    let xml = usvg::roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: limits.xml_nodes, ..Default::default() };
    let doc = usvg::roxmltree::Document::parse_with_options(&text, xml).ok()?;
    let root = doc.root_element();
    let root_id = root.attribute("id").unwrap_or_default().to_owned();
    let text = prepare(&text, root, &fg, &root_id)?;
    let options = usvg::Options {
        default_size: usvg::Size::from_wh(f32::from(upem), f32::from(upem))?,
        // Only data URLs, bounded; a font never reads files beside it.
        image_href_resolver: tree::image_resolver(limits),
        shape_rendering: if crisp { usvg::ShapeRendering::CrispEdges } else { usvg::ShapeRendering::default() },
        // Without anti-aliasing no shape is smoothed, whatever mode the document asks for.
        style_sheet: crisp.then(|| "* { shape-rendering: crispEdges !important }".to_owned()),
        ..Default::default()
    };
    let tree = tree::parse_text(&text, &limits, &options).ok()?;
    Some(Doc { tree, root_id })
}

/// The id prefix of the `use` elements [`prepare`] adds for glyphs a `defs` holds.
const DEFS_USE: &str = "photocraft-use-";

/// `text` ready to parse: the root `<svg>` takes `fg` as its inherited `color` (what
/// `currentColor` paints) unless it sets its own, and each glyph element inside a `defs` gets a
/// `use` drawing it, since the parsed tree leaves out definitions nothing references. It is not
/// wrapped in a group, which a style sheet's group rules would also reach. A document whose root
/// is a glyph is drawn whole, so it gets no such `use`.
fn prepare(text: &str, root: usvg::roxmltree::Node, fg: &str, root_id: &str) -> Option<String> {
    let span = root.range();
    let element = text.get(span.clone())?;
    let name_len = element.get(1..)?.find(|c: char| c.is_whitespace() || c == '/' || c == '>')?;
    let name = element.get(1..1 + name_len)?;
    let prefix = name.rsplit_once(':').map_or(String::new(), |(p, _)| format!("{p}:"));
    let is_glyph = |id: &str| id.strip_prefix("glyph").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let mut uses = String::new();
    if !is_glyph(root_id) {
        let in_defs = |n: &usvg::roxmltree::Node| n.ancestors().skip(1).any(|a| a.is_element() && a.tag_name().name() == "defs");
        for id in root.descendants().filter(|n| n.is_element() && in_defs(n)).filter_map(|n| n.attribute("id")).filter(|id| is_glyph(id)) {
            uses.push_str(&format!(r##"<{prefix}use id="{DEFS_USE}{id}" href="#{id}"/>"##));
        }
    }
    let after_name = span.start + 1 + name_len;
    // A root with children ends in its closing tag; the `use` elements go just before it.
    let close = if uses.is_empty() { span.end } else { span.start + element.rfind("</")? };
    let mut out = String::with_capacity(text.len() + uses.len() + 20);
    out.push_str(text.get(..after_name)?);
    if root.attribute("color").is_none() {
        out.push_str(&format!(r#" color="{fg}""#));
    }
    out.push_str(text.get(after_name..close)?);
    out.push_str(&uses);
    out.push_str(text.get(close..)?);
    Some(out)
}

/// The text colour as an SVG colour.
fn hex([r, g, b]: [f32; 3]) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// `id`'s element under `group`, and the transform of the group holding it (document units to
/// the canvas), which [`draw::render_node`] draws it through.
fn find<'t>(group: &'t usvg::Group, id: &str) -> Option<(&'t usvg::Node, usvg::Transform)> {
    for node in group.children() {
        if node.id() == id {
            return Some((node, group.abs_transform()));
        }
        if let usvg::Node::Group(g) = node
            && let Some(found) = find(g, id)
        {
            return Some(found);
        }
    }
    None
}

impl SvgGlyph {
    fn part(&self) -> Option<Part<'_>> {
        let root = self.doc.tree.root();
        match find(root, &self.id).or_else(|| find(root, &format!("{DEFS_USE}{}", self.id))) {
            Some((node, parent)) => Some(Part::Node(node, parent)),
            None => (self.doc.root_id == self.id && root.has_children()).then_some(Part::Whole),
        }
    }

    /// Where the glyph paints, `[x0, y0, x1, y1]` in glyph units (y down); `None` when it
    /// paints nothing.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let r = match self.part()? {
            Part::Node(node, _) => node.abs_layer_bounding_box()?,
            Part::Whole => self.doc.tree.root().abs_layer_bounding_box(),
        };
        Some([r.left(), r.top(), r.right(), r.bottom()].map(f64::from))
    }

    /// The glyph drawn through `to_window` (glyph units to pixels) on a transparent `w × h`
    /// pixmap, premultiplied sRGB, its buffers within `budget` bytes and its filters within
    /// `work` pixel reads. `None` when it does not fit.
    pub fn render(&self, to_window: &Xform, w: u32, h: u32, budget: u64, work: u64) -> Option<tiny_skia::Pixmap> {
        let part = self.part()?;
        let [a, b, c, d, e, f] = to_window.0.map(|v| v as f32);
        let ts = tiny_skia::Transform::from_row(a, b, c, d, e, f);
        // The target is allocated before the check below charges it; its allocation must not abort.
        if u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)? > budget {
            return None;
        }
        // The cost walk adds each group's own transform from the document's root.
        draw::check_filter_cost(&self.doc.tree, ts, work, MAX_FILTER_VISITS, MAX_FILTER_DEPTH).ok()?;
        let Part::Node(node, parent) = part else {
            return draw::render(&self.doc.tree, ts, w, h, 0, budget).ok();
        };
        let ts = ts.pre_concat(parent);
        // The renderer moves a node's bounds to the pixmap's origin (it draws nodes for export);
        // moving them back first draws the glyph where `ts` puts it.
        let bbox = node.abs_layer_bounding_box()?;
        let ts = ts.pre_translate(bbox.x(), bbox.y());
        let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
        draw::render_node(node, ts, &mut pixmap, 0, budget).ok()?;
        Some(pixmap)
    }
}
