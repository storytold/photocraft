//! OpenType SVG glyphs: the documents of a font's `SVG ` table, drawn in their own colours and
//! gradients (#8336) through the shared bounded SVG renderer. The text colour fills only what a
//! document leaves to it (`context-fill`, `context-stroke`), and its opacity applies to the whole
//! glyph, as for COLR glyphs ([`crate::color_glyphs`]).
//!
//! A glyph is the element `glyph<id>` of its document. Its units are font units with y pointing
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

/// One SVG glyph: its element in a parsed document.
pub(crate) struct SvgGlyph {
    tree: Arc<usvg::Tree>,
    id: String,
}

/// The document (a hash of its bytes and their length), em size and text colour a cached tree
/// was parsed for.
type Key = (u64, usize, u16, [u32; 3]);

static CACHE: Mutex<Vec<(Key, Option<Arc<usvg::Tree>>)>> = Mutex::new(Vec::new());

/// Whether the font has an SVG document for `id`, parsed or not.
pub(crate) fn has(font: &FontRef, id: GlyphId) -> bool {
    font.svg().ok().and_then(|t| t.glyph_data(id)).is_some()
}

/// The SVG glyph for `id`, when the font's SVG table has a document that parses within
/// [`limits`] and holds the glyph's element. `upem` sizes the initial viewport; `foreground`
/// (straight sRGB) fills `context-fill` and `context-stroke`.
pub(crate) fn load(font: &FontRef, id: GlyphId, upem: u16, foreground: [f32; 3]) -> Option<Arc<SvgGlyph>> {
    let data = font.svg().ok()?.glyph_data(id)?;
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let key = (h.finish(), data.len(), upem, foreground.map(|c| (c + 0.0).to_bits()));
    let cached = CACHE.lock().ok().and_then(|cache| cache.iter().find(|(k, _)| *k == key).map(|(_, tree)| tree.clone()));
    let tree = match cached {
        Some(tree) => tree,
        None => {
            let tree = parse(data, upem, foreground).map(Arc::new);
            if let Ok(mut cache) = CACHE.lock() {
                if cache.len() >= CACHE_LEN {
                    cache.remove(0);
                }
                cache.push((key, tree.clone()));
            }
            tree
        }
    }?;
    let glyph = SvgGlyph { tree, id: format!("glyph{}", id.to_u32()) };
    glyph.node()?;
    Some(Arc::new(glyph))
}

/// A glyph document, `context-fill` and `context-stroke` in `foreground`.
fn parse(data: &[u8], upem: u16, foreground: [f32; 3]) -> Option<usvg::Tree> {
    let limits = limits();
    // Gzip-compressed documents are allowed (the table's documents may be).
    let text = craft_svg::svgz::text(data, limits.bytes).ok()?;
    let fg = hex(foreground);
    let text = text.replace("context-fill", &fg).replace("context-stroke", &fg);
    let options = usvg::Options {
        default_size: usvg::Size::from_wh(f32::from(upem), f32::from(upem))?,
        // Only data URLs, bounded; a font never reads files beside it.
        image_href_resolver: tree::image_resolver(limits),
        ..Default::default()
    };
    tree::parse_text(&text, &limits, &options).ok()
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
    fn node(&self) -> Option<(&usvg::Node, usvg::Transform)> {
        find(self.tree.root(), &self.id)
    }

    /// Where the glyph paints, `[x0, y0, x1, y1]` in glyph units (y down); `None` when it
    /// paints nothing.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let r = self.node()?.0.abs_layer_bounding_box()?;
        Some([r.left(), r.top(), r.right(), r.bottom()].map(f64::from))
    }

    /// The glyph drawn through `to_window` (glyph units to pixels) on a transparent `w × h`
    /// pixmap, premultiplied sRGB, its buffers within `budget` bytes and its filters within
    /// `work` pixel reads. `None` when it does not fit.
    pub fn render(&self, to_window: &Xform, w: u32, h: u32, budget: u64, work: u64) -> Option<tiny_skia::Pixmap> {
        let (node, parent) = self.node()?;
        let [a, b, c, d, e, f] = to_window.0.map(|v| v as f32);
        let ts = tiny_skia::Transform::from_row(a, b, c, d, e, f).pre_concat(parent);
        // The target is allocated before the check below charges it; its allocation must not abort.
        if u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)? > budget {
            return None;
        }
        draw::check_filter_cost(&self.tree, ts, work, MAX_FILTER_VISITS, MAX_FILTER_DEPTH).ok()?;
        // The renderer moves a node's bounds to the pixmap's origin (it draws nodes for export);
        // moving them back first draws the glyph where `ts` puts it.
        let bbox = node.abs_layer_bounding_box()?;
        let ts = ts.pre_translate(bbox.x(), bbox.y());
        let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
        draw::render_node(node, ts, &mut pixmap, 0, budget).ok()?;
        Some(pixmap)
    }
}
