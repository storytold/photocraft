//! OpenType SVG glyphs: the documents of a font's `SVG ` table, drawn in their own colours and
//! gradients (#8336) through the shared bounded SVG renderer. The text colour fills what a
//! document leaves to it (`context-fill`, `context-stroke` and an unset `currentColor`), and its
//! opacity applies to the whole glyph, as for COLR glyphs ([`crate::color_glyphs`]).
//!
//! A glyph is the element `glyph<id>` of its document, or the whole document when its root
//! `<svg>` carries that id. Its units are font units with y pointing
//! down from the glyph origin on the baseline, and the document's initial viewport is the em
//! square (a root `viewBox` without a `width` and `height`, or with them as percentages, is
//! scaled into it). Parsed documents
//! are kept in a small cache: one text render looks a glyph up for its ink bounds, each colour
//! pass and the paint, and one document may hold many glyphs.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use craft_svg::tree::draw::{self, tiny_skia};
use craft_svg::tree::{self, usvg};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId};

use crate::raster::Xform;

/// Parsed documents kept for the next render, and the most their estimated sizes add up to.
const CACHE_LEN: usize = 256;
const CACHE_COST: usize = 128 << 20;
/// What a document that did not parse is charged in the cache.
const FAILED_COST: usize = 256;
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

/// A parsed glyph document and its root element's id, which the parsed tree drops (the root of
/// the tree is a group without the `<svg>` element's id).
pub(crate) struct Doc {
    tree: usvg::Tree,
    root_id: String,
    /// Where each glyph element is in the tree (see [`index`]), so that finding a glyph does not
    /// walk the document.
    elements: Elements,
    /// For a document without filters, whether it is within the filter check's visit and depth
    /// limits, which is then the same for every glyph and size. `None` when it has filters. A glyph
    /// element is checked on its own ([`SvgGlyph::render`]), so only a document drawn whole is
    /// refused for exceeding them.
    unfiltered: Option<bool>,
    /// What the parsed tree is charged against [`CACHE_COST`]: its estimated size in memory.
    pub(crate) cost: usize,
}

/// Glyph element ids (and those of the elements [`prepare`] adds around them), each with the
/// child indices leading to the element from the root.
type Elements = HashMap<String, Box<[u32]>>;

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

/// Where a font's bytes come from, to tell its documents apart without reading them: the blob's
/// unique id (no two blobs share one, while a freed blob's address can come back), the face in
/// its collection, and where the bytes begin.
#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub blob: u64,
    pub index: u32,
    pub base: usize,
}

/// The text colour a glyph document is parsed for when only its shape matters (ink bounds, whether
/// it draws): one cache entry per document, whatever colours the text has.
pub(crate) const NEUTRAL: [f32; 3] = [0.0; 3];

/// The font and document (its place in the font's bytes and its length), em size, text colour and
/// edge mode a cached tree was parsed for.
type Key = (u64, u32, usize, usize, u16, [u32; 3], bool);

/// A cache entry: its key, the tree (`None` for a document that does not parse) and its cost. The
/// least recently used entry comes first.
struct Entry {
    key: Key,
    doc: Option<Arc<Doc>>,
    cost: usize,
}

static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Whether the font has an SVG document for `id`, parsed or not.
pub(crate) fn has(font: &FontRef, id: GlyphId) -> bool {
    font.svg().ok().and_then(|t| t.glyph_data(id)).is_some()
}

/// The SVG glyph for `id`, when the font's SVG table has a document that parses within
/// [`limits`] and holds the glyph's element. `upem` sizes the initial viewport; `foreground`
/// (straight sRGB) fills `context-fill`, `context-stroke` and `currentColor`; `crisp` draws its shapes without
/// smoothed edges.
pub(crate) fn load(font: &FontRef, source: Source, id: GlyphId, upem: u16, foreground: [f32; 3], crisp: bool) -> Option<Arc<SvgGlyph>> {
    let data = font.svg().ok()?.glyph_data(id)?;
    let offset = (data.as_ptr() as usize).wrapping_sub(source.base);
    let key = (source.blob, source.index, offset, data.len(), upem, foreground.map(|c| (c + 0.0).to_bits()), crisp);
    let find = |cache: &mut Vec<Entry>| {
        let at = cache.iter().position(|e| e.key == key)?;
        let entry = cache.remove(at);
        let doc = entry.doc.clone();
        cache.push(entry);
        Some(doc)
    };
    let cached = CACHE.lock().ok().and_then(|mut cache| find(&mut cache));
    let doc = match cached {
        Some(doc) => doc,
        None => {
            let parsed = parse(data, upem, foreground, crisp).map(Arc::new);
            match CACHE.lock() {
                Ok(mut cache) => {
                    // Another thread may have parsed the same document meanwhile; its entry stays.
                    if let Some(doc) = find(&mut cache) {
                        doc
                    } else {
                        let cost = parsed.as_ref().map_or(FAILED_COST, |d| d.cost);
                        let mut total: usize = cache.iter().map(|e| e.cost).sum();
                        while !cache.is_empty() && (cache.len() >= CACHE_LEN || total.saturating_add(cost) > CACHE_COST) {
                            total -= cache.remove(0).cost;
                        }
                        cache.push(Entry { key, doc: parsed.clone(), cost });
                        parsed
                    }
                }
                Err(_) => parsed,
            }
        }
    }?;
    let glyph = SvgGlyph { doc, id: format!("glyph{}", id.to_u32()) };
    glyph.part()?;
    Some(Arc::new(glyph))
}

/// A glyph document, `context-fill`, `context-stroke` and an unset `currentColor` in
/// `foreground`.
pub(crate) fn parse(data: &[u8], upem: u16, foreground: [f32; 3], crisp: bool) -> Option<Doc> {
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
    let text = prepare(&text, root, &fg, &root_id, upem)?;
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
    let mut elements = Elements::new();
    index(tree.root(), &mut Vec::new(), &mut elements);
    let mut size = Measure::default();
    size.tree(tree.root());
    let unfiltered = (!size.filters).then(|| draw::check_filter_cost(&tree, tiny_skia::Transform::identity(), 0, MAX_FILTER_VISITS, MAX_FILTER_DEPTH).is_ok());
    let index_bytes: usize = elements.iter().map(|(id, path)| 96 + id.len() + path.len() * size_of::<u32>()).sum();
    let cost = size.bytes.saturating_add(index_bytes).saturating_add(root_id.len()).max(FAILED_COST);
    Some(Doc { tree, root_id, elements, unfiltered, cost })
}

/// Whether `id` names a glyph element: `glyph` and a glyph number.
fn is_glyph(id: &str) -> bool {
    id.strip_prefix("glyph").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Records where the glyph elements under `group` are; the first element of an id keeps it.
fn index(group: &usvg::Group, path: &mut Vec<u32>, out: &mut Elements) {
    for (i, node) in group.children().iter().enumerate() {
        let Ok(i) = u32::try_from(i) else { return };
        path.push(i);
        let id = node.id();
        if is_glyph(id.strip_prefix(DEFS_USE).unwrap_or(id)) && !out.contains_key(id) {
            out.insert(id.to_owned(), path.as_slice().into());
        }
        if let usvg::Node::Group(g) = node {
            index(g, path, out);
        }
        path.pop();
    }
}

/// An estimate of the memory a parsed tree holds. It is counted from the tree, not the text: a
/// `use` copies its target, so a short document can parse into a large tree.
#[derive(Default)]
struct Measure {
    bytes: usize,
    filters: bool,
    /// Shared definitions, path data and image bytes already counted, by address.
    seen: HashSet<usize>,
}

impl Measure {
    fn add(&mut self, bytes: usize) {
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn first<T>(&mut self, shared: &T) -> bool {
        self.seen.insert(std::ptr::from_ref(shared) as usize)
    }

    fn tree(&mut self, root: &usvg::Group) {
        let mut stack = vec![root];
        while let Some(group) = stack.pop() {
            self.add(size_of::<usvg::Group>() + group.id().len());
            let mut clip = group.clip_path();
            while let Some(c) = clip {
                if !self.first(c) {
                    break;
                }
                self.add(size_of::<usvg::ClipPath>());
                stack.push(c.root());
                clip = c.clip_path();
            }
            let mut mask = group.mask();
            while let Some(m) = mask {
                if !self.first(m) {
                    break;
                }
                self.add(size_of::<usvg::Mask>());
                stack.push(m.root());
                mask = m.mask();
            }
            self.add(std::mem::size_of_val(group.filters()));
            for filter in group.filters() {
                self.filters = true;
                if !self.first(&**filter) {
                    continue;
                }
                self.add(size_of::<usvg::filter::Filter>());
                for primitive in filter.primitives() {
                    self.add(size_of::<usvg::filter::Primitive>() + 256);
                    match primitive.kind() {
                        usvg::filter::Kind::Image(image) => stack.push(image.root()),
                        usvg::filter::Kind::ConvolveMatrix(conv) => {
                            self.add((conv.matrix().columns() as usize).saturating_mul(conv.matrix().rows() as usize).saturating_mul(size_of::<f32>()));
                        }
                        _ => {}
                    }
                }
            }
            for node in group.children() {
                self.add(size_of::<usvg::Node>() + node.id().len());
                match node {
                    usvg::Node::Group(g) => stack.push(g),
                    usvg::Node::Text(t) => {
                        self.add(size_of::<usvg::Text>());
                        stack.push(t.flattened());
                    }
                    usvg::Node::Path(p) => {
                        self.add(size_of::<usvg::Path>());
                        let data = p.data();
                        if self.first(data) {
                            self.add(size_of_val(data) + size_of_val(data.points()) + size_of_val(data.verbs()));
                        }
                        if let Some(dashes) = p.stroke().and_then(|s| s.dasharray()) {
                            self.add(size_of_val(dashes));
                        }
                        for paint in p.fill().map(|f| f.paint()).into_iter().chain(p.stroke().map(|s| s.paint())) {
                            match paint {
                                usvg::Paint::Color(_) => {}
                                usvg::Paint::LinearGradient(g) => {
                                    if self.first(&**g) {
                                        self.add(size_of::<usvg::LinearGradient>() + size_of_val(g.stops()));
                                    }
                                }
                                usvg::Paint::RadialGradient(g) => {
                                    if self.first(&**g) {
                                        self.add(size_of::<usvg::RadialGradient>() + size_of_val(g.stops()));
                                    }
                                }
                                usvg::Paint::Pattern(pattern) => {
                                    if self.first(&**pattern) {
                                        self.add(size_of::<usvg::Pattern>());
                                        stack.push(pattern.root());
                                    }
                                }
                            }
                        }
                    }
                    usvg::Node::Image(i) => {
                        self.add(size_of::<usvg::Image>());
                        match i.kind() {
                            usvg::ImageKind::JPEG(data) | usvg::ImageKind::PNG(data) | usvg::ImageKind::GIF(data) | usvg::ImageKind::WEBP(data) => {
                                if self.first(&**data) {
                                    self.add(data.capacity());
                                }
                            }
                            usvg::ImageKind::SVG(tree) => stack.push(tree.root()),
                        }
                    }
                }
            }
        }
    }
}

/// The id prefix of the elements [`prepare`] adds around glyphs: a `use` for each glyph a `defs`
/// holds, and a link (parsed as a group) around each bare shape that is a glyph itself.
const DEFS_USE: &str = "photocraft-use-";

/// `text` ready to parse: the root `<svg>` takes `fg` as its inherited `color` (what
/// `currentColor` paints) unless it sets its own, and each glyph element inside a `defs` gets a
/// `use` drawing it, since the parsed tree leaves out definitions nothing references. A glyph
/// that is a bare shape (`path`, `line`, `polyline`, `polygon`) is put in a group of its own: the
/// renderer cannot draw a lone shape whose fill has no area (a stroked line), only a group. That
/// group is an `a` element, which the parser reads as a group, so a style sheet's `g` rules
/// (`g { fill: red }`, `g path`) do not reach it and the shape keeps what it inherits from the
/// root; its inline style undoes rules for every element that would draw it twice. A document
/// whose root is a glyph is drawn whole, so it gets none of them. A root with a `viewBox` and no
/// size, or a size in percent, is given its size in the em square, so the `viewBox` is scaled into
/// it instead of setting the size itself.
fn prepare(text: &str, root: usvg::roxmltree::Node, fg: &str, root_id: &str, upem: u16) -> Option<String> {
    let span = root.range();
    let element = text.get(span.clone())?;
    let name_len = element.get(1..)?.find(|c: char| c.is_whitespace() || c == '/' || c == '>')?;
    let name = element.get(1..1 + name_len)?;
    let prefix = name.rsplit_once(':').map_or(String::new(), |(p, _)| format!("{p}:"));
    // Text to insert, and the range it replaces (empty for an insertion), in document order.
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut head = String::new();
    if root.attribute("color").is_none() {
        head.push_str(&format!(r#" color="{fg}""#));
    }
    let mut sizes: Vec<(Range<usize>, String)> = Vec::new();
    if root.attribute("viewBox").is_some() {
        let percent = |v: &str| v.trim().strip_suffix('%')?.parse::<f32>().ok().filter(|p| p.is_finite());
        let given = ["width", "height"].map(|name| root.attribute_node(name));
        // With one absolute size and the other left out, the `viewBox`'s aspect ratio gives the other.
        let relative = given.iter().all(|a| a.is_none_or(|a| percent(a.value()).is_some()));
        for (name, attribute) in ["width", "height"].into_iter().zip(given) {
            match attribute {
                None if relative => head.push_str(&format!(r#" {name}="{upem}""#)),
                None => {}
                Some(a) => {
                    if let Some(p) = percent(a.value()) {
                        sizes.push((a.range_value(), (f32::from(upem) * p / 100.0).to_string()));
                    }
                }
            }
        }
        sizes.sort_by_key(|(range, _)| range.start);
    }
    let after_name = span.start + 1 + name_len;
    edits.push((after_name..after_name, head));
    edits.append(&mut sizes);
    let mut uses = String::new();
    if !is_glyph(root_id) {
        let in_defs = |n: &usvg::roxmltree::Node| n.ancestors().skip(1).any(|a| a.is_element() && a.tag_name().name() == "defs");
        let holder = |n: &usvg::roxmltree::Node| n.parent().is_some_and(|p| matches!(p.tag_name().name(), "svg" | "g"));
        let shape = |n: &usvg::roxmltree::Node| matches!(n.tag_name().name(), "path" | "line" | "polyline" | "polygon");
        for n in root.descendants().filter(|n| n.is_element()) {
            let Some(id) = n.attribute("id").filter(|id| is_glyph(id)) else { continue };
            if in_defs(&n) {
                uses.push_str(&format!(r##"<{prefix}use id="{DEFS_USE}{id}" href="#{id}"/>"##));
            } else if shape(&n) && holder(&n) {
                let range = n.range();
                let style = r#"style="opacity:1;filter:none;mask:none;clip-path:none""#;
                edits.push((range.start..range.start, format!(r#"<{prefix}a id="{DEFS_USE}{id}" {style}>"#)));
                edits.push((range.end..range.end, format!("</{prefix}a>")));
            }
        }
    }
    if !uses.is_empty() {
        // A root with children ends in its closing tag; the `use` elements go just before it.
        let end = span.start + element.rfind("</")?;
        edits.push((end..end, uses));
    }
    let mut out = String::with_capacity(text.len() + edits.iter().map(|e| e.1.len()).sum::<usize>());
    let mut at = 0;
    for (range, insert) in edits {
        out.push_str(text.get(at..range.start)?);
        out.push_str(&insert);
        at = range.end;
    }
    out.push_str(text.get(at..)?);
    Some(out)
}

/// The text colour as an SVG colour.
fn hex([r, g, b]: [f32; 3]) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The element at `path` (see [`index`]) under `root`, and the transform of the group holding it
/// (document units to the canvas), which [`draw::render_node`] draws it through.
fn element<'t>(root: &'t usvg::Group, path: &[u32]) -> Option<(&'t usvg::Node, usvg::Transform)> {
    let (last, groups) = path.split_last()?;
    let mut group = root;
    for &i in groups {
        let usvg::Node::Group(g) = group.children().get(i as usize)? else { return None };
        group = g;
    }
    Some((group.children().get(*last as usize)?, group.abs_transform()))
}

/// A rectangle `[left, top, right, bottom]`.
type Span = [f32; 4];

fn span(r: &usvg::tiny_skia_path::Rect) -> Span {
    [r.left(), r.top(), r.right(), r.bottom()]
}

/// `r` with some area, as a [`Span`].
fn solid(r: usvg::tiny_skia_path::Rect) -> Option<Span> {
    (r.width() > 0.0 && r.height() > 0.0).then(|| span(&r))
}

fn union(a: Option<Span>, b: Span) -> Option<Span> {
    Some(a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]))
}

/// The part of `a` inside `b`, when it has any area.
fn clip_to(a: Span, b: Span) -> Option<Span> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// Where `node` paints, in document units: strokes included, a group's clip path, mask and
/// filter region applied. (The tree's own layer box leaves out clips and masks, so artwork far
/// outside its clip would stretch it, and a bare path's box leaves out its stroke.)
fn ink(node: &usvg::Node) -> Option<Span> {
    match node {
        usvg::Node::Group(g) => group_ink(g),
        usvg::Node::Path(p) => solid(p.abs_stroke_bounding_box()),
        usvg::Node::Image(i) => solid(i.abs_bounding_box()),
        usvg::Node::Text(t) => solid(t.abs_stroke_bounding_box()),
    }
}

fn group_ink(g: &usvg::Group) -> Option<Span> {
    let mut r = if g.filters().is_empty() {
        g.children().iter().filter_map(ink).fold(None, union)?
    } else {
        // A filter's region is where its result paints, whatever the children are.
        span(&g.abs_layer_bounding_box().to_rect())
    };
    let abs = g.abs_transform();
    let mut clip = g.clip_path();
    while let Some(c) = clip {
        let area = c.root().bounding_box().transform(abs.pre_concat(c.transform()))?;
        r = clip_to(r, span(&area))?;
        clip = c.clip_path();
    }
    let mut mask = g.mask();
    while let Some(m) = mask {
        let area = m.rect().to_rect().transform(abs)?;
        r = clip_to(r, span(&area))?;
        mask = m.mask();
    }
    Some(r)
}

impl SvgGlyph {
    fn part(&self) -> Option<Part<'_>> {
        let root = self.doc.tree.root();
        let elements = &self.doc.elements;
        match elements.get(&format!("{DEFS_USE}{}", self.id)).or_else(|| elements.get(&self.id)).and_then(|path| element(root, path)) {
            Some((node, parent)) => Some(Part::Node(node, parent)),
            None => (self.doc.root_id == self.id && root.has_children()).then_some(Part::Whole),
        }
    }

    /// Where the glyph paints, `[x0, y0, x1, y1]` in glyph units (y down); `None` when it
    /// paints nothing.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let r = match self.part()? {
            Part::Node(node, _) => ink(node)?,
            Part::Whole => group_ink(self.doc.tree.root())?,
        };
        Some(r.map(f64::from))
    }

    /// The glyph drawn through `to_window` (glyph units to pixels) on a transparent `w × h`
    /// pixmap, premultiplied sRGB, its buffers within `budget` bytes and its filters within
    /// `work` pixel reads, with the filter work it estimated (which the caller takes off its
    /// allowance). Only this glyph's element and what it references are charged, not the other
    /// glyphs of its document. `None` when it does not fit.
    pub fn render(&self, to_window: &Xform, w: u32, h: u32, budget: u64, work: u64) -> Option<(tiny_skia::Pixmap, u64)> {
        let part = self.part()?;
        let [a, b, c, d, e, f] = to_window.0.map(|v| v as f32);
        let ts = tiny_skia::Transform::from_row(a, b, c, d, e, f);
        // The target is allocated before the check below charges it; its allocation must not abort.
        if u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)? > budget {
            return None;
        }
        let Part::Node(node, parent) = part else {
            // The whole document is drawn, so the whole document is charged. Without filters its
            // answer was found once, when the document was parsed.
            let filters = match self.doc.unfiltered {
                Some(true) => 0,
                Some(false) => return None,
                None => draw::filter_work(&self.doc.tree, ts, work, MAX_FILTER_VISITS, MAX_FILTER_DEPTH).ok()?,
            };
            return Some((draw::render(&self.doc.tree, ts, w, h, 0, budget).ok()?, filters));
        };
        let ts = ts.pre_concat(parent);
        // The renderer moves a node's bounds to the pixmap's origin (it draws nodes for export);
        // moving them back first draws the glyph where `ts` puts it.
        let bbox = node.abs_layer_bounding_box()?;
        let ts = ts.pre_translate(bbox.x(), bbox.y());
        // The check takes the transform the node is drawn with. A document without filters that is
        // within the visit limits needs no walk.
        let filters = match self.doc.unfiltered {
            Some(true) => 0,
            _ => draw::check_node_filter_cost(node, ts, work, MAX_FILTER_VISITS, MAX_FILTER_DEPTH).ok()?,
        };
        let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
        draw::render_node(node, ts, &mut pixmap, 0, budget).ok()?;
        Some((pixmap, filters))
    }
}
