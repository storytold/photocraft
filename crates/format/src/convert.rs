//! Document ⇄ manifest conversion. Binary data is routed through a
//! [`Sink`] (save) or [`Fetch`] (load) keyed by BLAKE3 hash.

use std::collections::HashSet;
use std::sync::Arc;

use photocraft_color::{PixelFormat, SampleType};
use photocraft_doc::{
    AlphaChannel, ColorIndices, CompAppearance, CompLayerState, DocId, Document, Effects, FillCache, Group, Layer, LayerComp, LayerContent, LayerId, LayerMask,
    Metadata, NamedPath, Pattern, ShapeLayer, SmartContentsId, SmartObject, SmartSource, TextLayer,
};
use photocraft_geom::{TILE_SIZE, TileCoord};
use photocraft_raster::{Surface, Tile, decode_pixel, encode_pixel};

use crate::manifest::{
    ChannelM, ColorIndicesM, CompAppearanceM, CompStateM, ContentM, DocM, EffectsM, FillCacheM, Hash, LayerCompM, LayerM, LinkedStampM, MaskM, MetadataM,
    NamedPathM, PatternM, SmartSourceM, StrokeM, SurfaceM, TileRef, VectorPreviewM,
};
use crate::{FormatError, Result};

/// Deepest group nesting a bundle may hold — the one nesting limit every consumer of the layer
/// tree shares; see [`photocraft_doc::MAX_GROUP_DEPTH`].
pub use photocraft_doc::MAX_GROUP_DEPTH;

/// A linked file's stamp `(size, nanoseconds since 1970)` as the manifest keeps it; `None` past the year 2554.
fn linked_stamp_m(path: &str, (size, modified): (u64, u128)) -> Option<LinkedStampM> {
    const NANOS: u128 = 1_000_000_000;
    let modified_secs = u64::try_from(modified / NANOS).ok()?;
    let modified_nanos = u32::try_from(modified % NANOS).ok()?;
    Some(LinkedStampM { path: path.to_owned(), size, modified_secs, modified_nanos })
}

fn linked_stamp(l: &LinkedStampM) -> (u64, u128) {
    (l.size, u128::from(l.modified_secs) * 1_000_000_000 + u128::from(l.modified_nanos))
}

fn too_deep() -> FormatError {
    FormatError::LimitExceeded(format!("layer groups nested deeper than {MAX_GROUP_DEPTH}"))
}

/// Refuses to save a document the loader would reject for its group nesting.
pub(crate) fn check_nesting(layers: &[Layer]) -> Result<()> {
    // Bounded recursion: it stops at the first layer past the limit.
    fn too_deep_at(layers: &[Layer], depth: usize) -> bool {
        (depth > MAX_GROUP_DEPTH && !layers.is_empty())
            || layers.iter().any(|l| matches!(&l.content, LayerContent::Group(g) if too_deep_at(&g.children, depth + 1)))
    }
    if too_deep_at(layers, 0) { Err(too_deep()) } else { Ok(()) }
}

pub(crate) trait Sink {
    /// Register a tile, returning its hash.
    fn tile(&mut self, format: PixelFormat, tile: &Arc<Tile>) -> Hash;
    fn blob(&mut self, data: &Arc<Vec<u8>>) -> Hash;
}

pub(crate) trait Fetch {
    /// Charge `n` bytes the loader holds beyond what a fetch charged (a decoded copy of a blob) to
    /// the load's memory budget.
    fn charge(&mut self, n: usize) -> Result<()>;
    /// The most bytes the whole load may hold, which what it would draw from what it read must fit.
    fn budget(&self) -> u64;
    /// Canonical (little-endian) tile bytes of the given expected length.
    fn tile(&mut self, hash: &str, len: usize) -> Result<Vec<u8>>;
    fn blob(&mut self, hash: &str) -> Result<Arc<Vec<u8>>>;
    /// Fetch an optional display payload without allocating beyond its stricter limit.
    fn blob_bounded(&mut self, hash: &str, limit: usize) -> Result<Arc<Vec<u8>>>;
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}

pub(crate) fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(FormatError::corrupt(format!("bad hex `{s}`")));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            let pair = s.get(i..i + 2).unwrap_or("x");
            // `from_str_radix` accepts a leading `+`; reject anything that is not
            // two ASCII hex digits so a malformed string fails as corrupt (#1818).
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(FormatError::corrupt(format!("bad hex `{s}`")));
            }
            u8::from_str_radix(pair, 16).map_err(|_| FormatError::corrupt(format!("bad hex `{s}`")))
        })
        .collect()
}

fn key4(s: &str) -> Result<[u8; 4]> {
    unhex(s)?.try_into().map_err(|_| FormatError::corrupt(format!("bad 4-byte key `{s}`")))
}

/// Convert native-endian sample bytes to little-endian in place (and back:
/// the swap is an involution).
pub(crate) fn swap_to_le(bytes: &mut [u8], sample: SampleType) {
    if cfg!(target_endian = "big") {
        match sample {
            SampleType::U8 => {}
            SampleType::U16 => bytes.as_chunks_mut::<2>().0.iter_mut().for_each(|c| c.reverse()),
            SampleType::F32 => bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.reverse()),
        }
    }
}

pub(crate) fn tile_len(format: &PixelFormat) -> usize {
    (TILE_SIZE * TILE_SIZE) as usize * format.bytes_per_pixel()
}

// ---------------------------------------------------------------------------
// Save
// ---------------------------------------------------------------------------

fn surface_m(s: &Surface, sink: &mut dyn Sink) -> SurfaceM {
    let f = s.format();
    let mut dp = vec![0u8; f.bytes_per_pixel()];
    encode_pixel(&f, &s.default_pixel(), &mut dp);
    swap_to_le(&mut dp, f.sample);
    SurfaceM { format: f, default: hex(&dp), tiles: s.tiles().map(|(c, t)| TileRef::new(c.tx, c.ty, sink.tile(f, t))).collect() }
}

fn opt_blob(b: &Option<Arc<Vec<u8>>>, sink: &mut dyn Sink) -> Option<Hash> {
    b.as_ref().map(|b| sink.blob(b))
}

/// The fractional widths setting (`/EngineDict /UseFractionalGlyphWidths`) in the EngineData of
/// a type layer's `TySh` block, if it has one.
fn tysh_fractional_widths(tysh: &[u8]) -> Option<bool> {
    let t = craft_psd::text::envelope::parse_tysh(tysh)?;
    let Some(craft_psd::descriptor::Value::RawData(data)) = t.text.get("EngineData") else {
        return None;
    };
    craft_psd::engine_data::parse(data).ok()?.path(&["EngineDict", "UseFractionalGlyphWidths"]).and_then(craft_psd::engine_data::Value::as_bool)
}

fn video_m(v: &photocraft_doc::VideoData, sink: &mut dyn Sink) -> crate::manifest::VideoDataM {
    crate::manifest::VideoDataM {
        frames: v.frames.iter().map(|f| surface_m(f, sink)).collect(),
        original_frames: v.original_frames.as_ref().map(|frames| frames.iter().map(|f| surface_m(f, sink)).collect()),
        source: v.source.clone(),
        fps: v.fps,
        show_altered: v.show_altered,
        start: v.start,
    }
}

/// Bytes of one stroke point in a [`StrokeM`] blob: x, y, width and opacity as little-endian `f32`.
const STROKE_POINT_BYTES: usize = 16;

/// A stroke layer's stroke for the manifest, its points in a blob ([`StrokeM`]).
fn stroke_m(k: &photocraft_doc::VectorStroke, sink: &mut dyn Sink) -> StrokeM {
    let mut bytes = Vec::with_capacity(k.points.len() * STROKE_POINT_BYTES);
    for p in k.points.iter() {
        for v in [p.x, p.y, p.width, p.opacity] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    StrokeM { points: sink.blob(&Arc::new(bytes)), color: k.color, hardness: k.hardness, parts: k.parts.to_vec() }
}

fn layer_m(l: &Layer, sink: &mut dyn Sink) -> LayerM {
    let content = match &l.content {
        LayerContent::Raster(s) => ContentM::Raster { surface: surface_m(s, sink), strokes: None },
        LayerContent::Strokes(st) => {
            ContentM::Raster { surface: surface_m(&st.cache, sink), strokes: Some(st.strokes.iter().map(|k| stroke_m(k, sink)).collect()) }
        }
        LayerContent::Group(g) => ContentM::Group {
            children: g.children.iter().map(|c| layer_m(c, sink)).collect(),
            expanded: g.expanded,
            artboard: g.artboard.clone(),
            frame_stroke: g.frame_stroke.clone(),
        },
        LayerContent::Adjustment(a) => ContentM::Adjustment { adjustment: a.clone() },
        LayerContent::Fill(f) => ContentM::Fill { fill: f.clone() },
        LayerContent::Text(t) => ContentM::Text {
            text: t.text.clone(),
            font_family: t.font_family.clone(),
            size_pt: t.size_pt,
            color: t.color,
            transform: t.transform,
            cache: t.cache.as_ref().map(|s| surface_m(s, sink)),
            cache_from_file: t.cache_from_file,
            psd_raw: opt_blob(&t.psd_raw, sink),
            runs: t.runs.clone(),
            paragraphs: t.paragraphs.clone(),
            shape: t.shape.clone(),
            orientation: t.orientation,
            antialias: t.antialias,
            warp: t.warp.clone(),
            fractional_widths: (!t.fractional_widths).then_some(false),
            dynamic: t.dynamic.map(photocraft_doc::text::DynamicText::normalized),
            hyphenation_limits: true,
            paragraph_spacing: true,
            hanging_punctuation: true,
        },
        LayerContent::Shape(s) => ContentM::Shape {
            fill: s.fill.clone(),
            cache: s.cache.as_ref().map(|c| surface_m(c, sink)),
            psd_raw: opt_blob(&s.psd_raw, sink),
            path: s.path.clone(),
            stroke: s.stroke.clone(),
            use_aligned_rendering: s.use_aligned_rendering,
            // Older PhotoCraft versions cannot deserialize ArrowLine.
            // The saved path preserves the arrow's visual appearance.
            live: match &s.live {
                Some(photocraft_doc::LiveShape::ArrowLine { .. } | photocraft_doc::LiveShape::Triangle { .. }) => None,
                other => other.clone(),
            },
            arrow_live: match &s.live {
                Some(arrow @ photocraft_doc::LiveShape::ArrowLine { .. }) => Some(arrow.clone()),
                _ => None,
            },
            // Likewise for a triangle: older builds cannot read the kind, so they open its path.
            triangle_live: match &s.live {
                Some(triangle @ photocraft_doc::LiveShape::Triangle { .. }) => Some(triangle.clone()),
                _ => None,
            },
            density: s.density,
            feather: s.feather,
        },
        LayerContent::Smart(s) => ContentM::Smart {
            contents_id: Some(s.contents_id.0),
            source: match &s.source {
                SmartSource::Embedded { file_name, bytes } => SmartSourceM::Embedded { file_name: file_name.clone(), blob: sink.blob(bytes) },
                SmartSource::Linked { path } => SmartSourceM::Linked { path: path.clone() },
            },
            source_size: s.source_size.filter(|_| matches!(s.source, SmartSource::Linked { .. })),
            vector_preview: s.vector_preview.as_ref().map(|preview| VectorPreviewM { source_hash: preview.source_hash, svg: sink.blob(&preview.svg) }),
            svgz_as_vector: s.svgz_as_vector,
            transform: s.transform,
            smart_filters: s.smart_filters.clone(),
            cache: s.cache.as_ref().map(|c| surface_m(c, sink)),
            psd_raw: opt_blob(&s.psd_raw, sink),
            filters_enabled: s.filters_enabled,
            filter_mask: s.filter_mask.as_ref().map(|m| MaskM {
                surface: surface_m(&m.surface, sink),
                enabled: m.enabled,
                linked: m.linked,
                density: m.density,
                feather: m.feather,
            }),
            warp: s.warp.clone(),
            stack_mode: s.stack_mode,
            interpolation: s.interpolation,
            drawn_interpolation: s.drawn_interpolation,
            perspective: s.perspective,
        },
        LayerContent::Filter(f) => ContentM::Filter { filter: f.clone() },
    };
    LayerM {
        id: l.id.0,
        name: l.name.clone(),
        visible: l.visible,
        locks: l.locks,
        blend: l.blend,
        opacity: l.opacity,
        fill_opacity: l.fill_opacity,
        clipped: l.clipped,
        mask: l.mask.as_ref().map(|m| MaskM {
            surface: surface_m(&m.surface, sink),
            enabled: m.enabled,
            linked: m.linked,
            density: m.density,
            feather: m.feather,
        }),
        vector_mask: l.vector_mask.clone(),
        frame: l.frame.as_deref().cloned(),
        effects: EffectsM {
            enabled: l.effects.enabled,
            items: l.effects.items.clone(),
            psd_raw: opt_blob(&l.effects.psd_raw, sink),
            reference: l.effects.reference,
        },
        label: l.label,
        content,
        psd_blocks: l.psd_blocks.iter().map(|(k, d)| (hex(k), sink.blob(d))).collect(),
        psd_id: l.psd_id,
        psd_rect: l.psd_rect,
        fill_cache: l.fill_cache.as_ref().map(|fc| FillCacheM { fill: fc.fill.clone(), surface: surface_m(&fc.surface, sink) }),
        link_group: l.link_group,
        excluded_channels: l.excluded_channels,
        blend_if: l.blend_if.clone(),
        advanced: l.advanced,
        video: l.video.as_ref().map(|v| video_m(v, sink)),
        xmp: l.xmp.as_deref().map(str::to_string),
        // One with no variations, or showing one it doesn't have, would not load again: it is
        // saved as the pixels it shows.
        generative: l.generative.as_ref().filter(|g| g.shown().is_some()).map(|g| crate::manifest::GenerativeM {
            prompt: g.prompt.clone(),
            variations: g.variations.iter().map(|v| surface_m(v, sink)).collect(),
            selected: g.selected,
        }),
    }
}

/// `shown_gray`: a saved channel (the gray it shows); the Quick Mask stores selection strength.
fn channel_m(c: &AlphaChannel, sink: &mut dyn Sink, shown_gray: bool) -> ChannelM {
    // Destructured so a new `AlphaChannel` field fails to compile here until it is saved. Only `id` isn't: a loaded channel is another one.
    let AlphaChannel { name, surface, spot, color, opacity, indicates, id: _ } = c;
    ChannelM { name: name.clone(), surface: surface_m(surface, sink), spot: *spot, color: *color, opacity: *opacity, indicates: *indicates, shown_gray }
}

/// A Selected Areas alpha saved before #17641 holds selection strength; it now stores the gray it
/// shows, so invert it to keep the selection it loads. Only the default pixel and the stored tiles
/// change: empty canvas stays unallocated, and tiles past the canvas keep their meaning too.
fn shown_gray_from_legacy(ch: &mut AlphaChannel) {
    if ch.spot.is_none() && ch.indicates == photocraft_doc::ColorIndicates::SelectedAreas {
        ch.surface.map_color(|v| 1.0 - v);
    }
}

/// The comp the manifest names as `last_applied_comp`. A duplicated comp takes the apply marker
/// without being applied, and a build that does not know `layout_comp` would compare the layers with
/// that copy. So while `layout_comp` is set, `last_applied_comp` names the comp the layers came from
/// (none for the document's own state or a comp that no longer exists) and `marked_comp` carries the
/// real marker. Such a build reads and saves a consistent file, which at worst loses the marker on
/// the copy.
fn written_last_applied(d: &Document) -> Option<u32> {
    match d.layout_comp {
        Some(source) => Some(source).filter(|id| *id != 0 && d.comp(*id).is_some()),
        None => d.last_applied_comp,
    }
}

/// Keep ancestry marks for current roots only, in their document order, so stale marks and
/// reordering the roots do not make a native save/load/save change the manifest.
fn artboard_roots(layers: &[Layer], ids: impl IntoIterator<Item = LayerId>) -> Vec<LayerId> {
    let marked: HashSet<_> = ids.into_iter().collect();
    if marked.is_empty() {
        return Vec::new();
    }
    layers.iter().filter(|l| marked.contains(&l.id)).map(|l| l.id).collect()
}

/// Build native document manifest data, sending durable conversion provenance through the same bounded content sink as
/// other stored data.
pub(crate) fn doc_m(d: &Document, sink: &mut dyn Sink) -> Result<DocM> {
    let import_conversion = d.metadata.import_conversion.as_deref().map(|report| crate::import_conversion::to_manifest(report, sink)).transpose()?;
    Ok(DocM {
        id: d.id.0,
        name: d.name.clone(),
        committed_recovery: None,
        size: d.size,
        resolution_dpi: d.resolution_dpi,
        mode: d.mode,
        depth: d.depth,
        icc_profile: opt_blob(&d.icc_profile, sink),
        layers: d.layers.iter().map(|l| layer_m(l, sink)).collect(),
        channels: d.channels.iter().map(|c| channel_m(c, sink, true)).collect(),
        guides: d.guides.clone(),
        ruler_origin: d.ruler_origin,
        selection: d.selection.as_ref().map(|s| surface_m(s, sink)),
        metadata: MetadataM {
            import_conversion,
            xmp: d.metadata.xmp.as_deref().map(str::to_owned),
            exif: opt_blob(&d.metadata.exif, sink),
            text: d.metadata.text.clone(),
            psd_resources: d.metadata.psd_resources.iter().map(|(id, n, b)| (*id, n.clone(), sink.blob(b))).collect(),
            psd_global_blocks: d.metadata.psd_global_blocks.iter().map(|(s, k, b)| (hex(s), hex(k), sink.blob(b))).collect(),
            linked_stamps: d.metadata.linked_stamps.iter().filter_map(|(path, stamp)| linked_stamp_m(path, *stamp)).collect(),
        },
        global_light: d.global_light,
        paths: d
            .paths
            .iter()
            .map(|p| NamedPathM { name: p.name.clone(), path: p.path.clone(), psd_raw: opt_blob(&p.psd_raw, sink), symmetry: p.symmetry.clone() })
            .collect(),
        work_path: d.work_path.clone(),
        clipping_path: d.clipping_path.clone(),
        quick_mask: d.quick_mask.as_ref().map(|c| channel_m(c, sink, false)),
        quick_mask_unselected: d.quick_mask_unselected,
        mask_overlay: d.mask_overlay,
        patterns: d
            .patterns
            .iter()
            .map(|p| PatternM {
                id: p.id.clone(),
                name: p.name.clone(),
                width: p.width,
                height: p.height,
                source_mode: p.source_mode,
                source_table: p.source_table.clone(),
                surface: surface_m(&p.surface, sink),
            })
            .collect(),
        color_table: d.color_table.clone(),
        // Only while they hold for the layer saved here (and the document is Indexed Color): on
        // open, identical tiles load as one, so loaded pixels can't show a change made since.
        // Indices that no longer hold are saved as the marker of lost indices, so a reopened
        // document knows its pixels' origin is lost, as the open one does.
        color_indices: d.color_indices.as_ref().filter(|_| d.color_table.is_some()).and_then(|c| {
            let pixels = d.layer(c.layer).and_then(Layer::surface)?;
            let indices = if c.holds(c.layer, pixels) { surface_m(&c.indices, sink) } else { surface_m(&ColorIndices::unknown(c.layer).indices, sink) };
            Some(ColorIndicesM { layer: c.layer.0, indices })
        }),
        duotone: d.duotone.clone(),
        variables: d.variables.clone(),
        timeline: d.timeline.clone(),
        file_encoding: d.file_encoding,
        content_credentials: d.content_credentials,
        layer_comps: d.layer_comps.iter().map(|c| comp_m(c, sink)).collect(),
        last_applied_comp: written_last_applied(d),
        layout_comp: d.layout_comp,
        marked_comp: d.layout_comp.and(d.last_applied_comp),
        last_document_state: d.last_document_state.as_ref().map(|c| comp_m(c, sink)),
        measurement: d.measurement.clone(),
        notes: d.notes.clone(),
        text_styles: d.text_styles.clone(),
        from_artboard: artboard_roots(&d.layers, d.from_artboard.iter().copied()).into_iter().map(|id| id.0).collect(),
        slices: d.slices.clone(),
    })
}

fn effects_m(e: &Effects, sink: &mut dyn Sink) -> EffectsM {
    EffectsM { enabled: e.enabled, items: e.items.clone(), psd_raw: opt_blob(&e.psd_raw, sink), reference: e.reference }
}

fn comp_m(c: &LayerComp, sink: &mut dyn Sink) -> LayerCompM {
    // Destructured so a new `LayerComp` field fails to compile here until it is saved.
    let LayerComp { id, name, comment, apply_visibility, apply_position, apply_appearance, states } = c;
    LayerCompM {
        id: *id,
        name: name.clone(),
        comment: comment.clone(),
        apply_visibility: *apply_visibility,
        apply_position: *apply_position,
        apply_appearance: *apply_appearance,
        states: states
            .iter()
            .map(|s| {
                let CompLayerState { layer, visible, position, appearance } = s;
                CompStateM {
                    layer: layer.0,
                    visible: *visible,
                    position: *position,
                    appearance: appearance.as_ref().map(|a| {
                        let CompAppearance { blend, opacity, fill_opacity, effects } = a;
                        CompAppearanceM { blend: *blend, opacity: *opacity, fill_opacity: *fill_opacity, effects: effects_m(effects, sink) }
                    }),
                }
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Load
// ---------------------------------------------------------------------------

/// How far from the origin stroke pixels are drawn (px, each way), as
/// `photocraft_vector::strokes::STROKE_REACH`: strokes past it are cut there.
const STROKE_REACH: f64 = (1 << 20) as f64;

/// The most tile visits [`strokes_fit_tiles`] makes before it gives up (and refuses).
const MAX_TILE_VISITS: u64 = 1 << 28;

/// Whether drawing `strokes` touches at most `max` tiles of the stroke reach. A superset of the
/// tiles their swept tips can reach: the squares around dabs at most half a tile apart along each
/// segment, each grown by the dab's radius and a quarter tile; so a long thin stroke counts the
/// tiles along it, not its bounding box. The count stops at the first tile past `max`.
fn strokes_fit_tiles(strokes: &[photocraft_doc::VectorStroke], max: usize) -> bool {
    let size = f64::from(TILE_SIZE);
    let mut tiles: std::collections::HashSet<(i32, i32)> = std::collections::HashSet::new();
    let mut visits = 0u64;
    // Adds the tiles of the square of half-side `r` around `(x, y)` that lie in reach.
    let mut add = |x: f64, y: f64, r: f64| -> bool {
        let span = |c: f64| {
            let (lo, hi) = (c - r, c + r);
            (hi >= -STROKE_REACH && lo < STROKE_REACH).then(|| {
                let tile = |v: f64| (v.clamp(-STROKE_REACH, STROKE_REACH - 1.0) / size).floor() as i32;
                (tile(lo), tile(hi))
            })
        };
        let (Some((tx0, tx1)), Some((ty0, ty1))) = (span(x), span(y)) else { return true };
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                visits += 1;
                tiles.insert((ty, tx));
                if tiles.len() > max || visits > MAX_TILE_VISITS {
                    return false;
                }
            }
        }
        true
    };
    for stroke in strokes {
        for part in stroke.polylines() {
            let radius = |p: &photocraft_doc::StrokePoint| f64::from(p.width) / 2.0 + 1.0 + size / 4.0;
            for (i, p) in part.iter().enumerate() {
                let (x, y) = (f64::from(p.x), f64::from(p.y));
                if !add(x, y, radius(p)) {
                    return false;
                }
                let Some(prev) = i.checked_sub(1).and_then(|j| part.get(j)) else { continue };
                let (px, py) = (f64::from(prev.x), f64::from(prev.y));
                let r = radius(p).max(radius(prev));
                // The part of the segment within reach of the area, so a segment that runs far
                // outside it is not walked past it.
                let (dx, dy) = (x - px, y - py);
                let lim = STROKE_REACH + r;
                let (mut t0, mut t1) = (0.0f64, 1.0f64);
                for (from, d) in [(px, dx), (py, dy)] {
                    if d.abs() < 1e-12 {
                        if from.abs() > lim {
                            t1 = -1.0;
                        }
                    } else {
                        let (u, v) = ((-lim - from) / d, (lim - from) / d);
                        t0 = t0.max(u.min(v));
                        t1 = t1.min(u.max(v));
                    }
                }
                if t0 > t1 {
                    continue;
                }
                let steps = ((t1 - t0) * dx.hypot(dy) / (size / 2.0)).ceil().max(1.0) as u64;
                for k in 1..steps {
                    let t = t0 + (t1 - t0) * k as f64 / steps as f64;
                    if !add(px + dx * t, py + dy * t, r) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

pub(crate) struct Loader<'a> {
    pub fetch: &'a mut dyn Fetch,
    pub preserve_ids: bool,
    /// Stored layer id → loaded id (differs when ids are remapped), for layer comp states.
    pub id_map: std::collections::HashMap<u64, LayerId>,
    pub contents_id_map: std::collections::HashMap<u64, SmartContentsId>,
    pub legacy_linked_contents: std::collections::HashMap<String, SmartContentsId>,
    /// Decoded tiles by content hash and sample type. Saves store a tile once however often it
    /// is referenced (a solid fill shares one tile), so a load decodes and charges the byte
    /// budget once per distinct tile and hands every reference the same copy-on-write `Arc`
    /// (#3315). Grouped by sample type: in-memory byte order depends on it.
    pub tiles: std::collections::HashMap<SampleType, std::collections::HashMap<Hash, Arc<Tile>>>,
    /// Decoded stroke points by blob hash: strokes that name the same blob share one decoded list,
    /// so a load holds each distinct blob's points once, and charges them once (beside the blob's
    /// own bytes, which the fetch charges and keeps).
    pub stroke_points: std::collections::HashMap<Hash, Arc<Vec<photocraft_doc::StrokePoint>>>,
}

impl Loader<'_> {
    fn video(&mut self, m: &crate::manifest::VideoDataM) -> Result<photocraft_doc::VideoData> {
        let frames = m.frames.iter().map(|f| self.surface(f)).collect::<Result<Vec<_>>>()?;
        if m.original_frames.as_ref().is_some_and(|o| o.len() != frames.len()) {
            return Err(FormatError::corrupt("video original frame count differs from edited frame count"));
        }
        let original_frames = m.original_frames.as_ref().map(|source| source.iter().map(|f| self.surface(f)).collect::<Result<Vec<_>>>()).transpose()?;
        Ok(photocraft_doc::VideoData { frames, original_frames, source: m.source.clone(), fps: m.fps, show_altered: m.show_altered, start: m.start })
    }

    fn generative(&mut self, m: &crate::manifest::GenerativeM) -> Result<Arc<photocraft_doc::Generative>> {
        let variations = m.variations.iter().map(|v| self.surface(v)).collect::<Result<Vec<_>>>()?;
        if m.selected >= variations.len() {
            return Err(FormatError::corrupt("a generative layer selects a variation it doesn't have"));
        }
        Ok(Arc::new(photocraft_doc::Generative { prompt: m.prompt.clone(), variations, selected: m.selected }))
    }

    /// A stroke layer's stroke: its points from their blob, each finite, with a width of at least 0
    /// and an opacity within 0..=1, and a finite colour, as `paint.stroke` makes them; a damaged
    /// blob is refused.
    fn stroke(&mut self, k: &StrokeM) -> Result<photocraft_doc::VectorStroke> {
        if !k.hardness.is_finite() {
            return Err(FormatError::corrupt("a stroke's hardness is not a finite number"));
        }
        // A JSON number past the `f32` range reads as infinity; a transform or a redraw would fail on it.
        if !k.color.c.iter().chain([&k.color.alpha]).all(|v| v.is_finite()) {
            return Err(FormatError::corrupt("a stroke's colour is not a finite number"));
        }
        let points = self.stroke_points(&k.points)?;
        let stroke = photocraft_doc::VectorStroke { points, color: k.color, hardness: k.hardness.clamp(0.0, 1.0), parts: Arc::new(k.parts.clone()) };
        if !stroke.parts_valid() {
            return Err(FormatError::corrupt("a stroke's parts do not start at increasing points inside it"));
        }
        Ok(stroke)
    }

    /// Refuses a stroke layer whose strokes would draw more pixels than the load may hold. Every
    /// whole-layer redraw (an artboard edit, a mode change, a crop) draws all of them, so strokes
    /// that reach far or wide (a width of 1e7 covers the whole reach) would hang or exhaust memory
    /// on an unrelated edit after opening the file.
    fn admit_stroke_tiles(&self, strokes: &[photocraft_doc::VectorStroke], format: PixelFormat) -> Result<()> {
        let tile_bytes = tile_len(&PixelFormat { alpha: true, ..format }).max(1) as u64;
        let max = usize::try_from(self.fetch.budget() / tile_bytes).unwrap_or(usize::MAX);
        if strokes_fit_tiles(strokes, max) {
            return Ok(());
        }
        Err(FormatError::LimitExceeded(format!(
            "a stroke layer's strokes would draw more than {} bytes of pixels, beyond what this load may hold ({} bytes)",
            max as u64 * tile_bytes,
            self.fetch.budget()
        )))
    }

    /// The points of blob `hash`, decoded once per load and shared by every stroke naming it.
    fn stroke_points(&mut self, hash: &Hash) -> Result<Arc<Vec<photocraft_doc::StrokePoint>>> {
        if let Some(points) = self.stroke_points.get(hash) {
            return Ok(points.clone());
        }
        let bytes = self.fetch.blob(hash)?;
        if bytes.is_empty() || !bytes.len().is_multiple_of(STROKE_POINT_BYTES) {
            return Err(FormatError::corrupt(format!("stroke points take {} bytes, not a whole number of points", bytes.len())));
        }
        let at = |c: &[u8], i: usize| c.get(i..i + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map_or(f32::NAN, f32::from_le_bytes);
        let mut points = Vec::with_capacity(bytes.len() / STROKE_POINT_BYTES);
        for c in bytes.as_chunks::<STROKE_POINT_BYTES>().0 {
            let p = photocraft_doc::StrokePoint { x: at(c, 0), y: at(c, 4), width: at(c, 8), opacity: at(c, 12) };
            let valid = p.x.is_finite() && p.y.is_finite() && p.width.is_finite() && p.width >= 0.0 && (0.0..=1.0).contains(&p.opacity);
            if !valid {
                return Err(FormatError::corrupt("a stroke point is not finite, or its width or opacity is out of range"));
            }
            points.push(p);
        }
        // The decoded list is held beside the blob it came from.
        self.fetch.charge(points.len() * std::mem::size_of::<photocraft_doc::StrokePoint>())?;
        let points = Arc::new(points);
        self.stroke_points.insert(hash.clone(), points.clone());
        Ok(points)
    }

    fn surface(&mut self, m: &SurfaceM) -> Result<Surface> {
        let f = m.format;
        let mut dp = unhex(&m.default)?;
        if dp.len() != f.bytes_per_pixel() {
            return Err(FormatError::corrupt("default pixel has wrong size for its format"));
        }
        swap_to_le(&mut dp, f.sample);
        let mut s = Surface::with_default(f, &decode_pixel(&f, &dp));
        let len = tile_len(&f);
        // Both edges of a tile's rectangle must fit in i32 (`TileCoord::rect` multiplies by the
        // tile size): -8388608 ..= 8388606. A damaged manifest can name any index (#938).
        let fits = |i: i32| i.checked_mul(TILE_SIZE).is_some() && i.checked_add(1).and_then(|e| e.checked_mul(TILE_SIZE)).is_some();
        for t in &m.tiles {
            if !fits(t.tx) || !fits(t.ty) {
                return Err(FormatError::corrupt(format!("tile ({}, {}) is outside the coordinate range", t.tx, t.ty)));
            }
            let c = TileCoord::new(t.tx, t.ty);
            if s.tile(c).is_some() {
                return Err(FormatError::corrupt(format!("duplicate tile ({}, {})", t.tx, t.ty)));
            }
            if let Some(tile) = self.tiles.get(&f.sample).and_then(|m| m.get(&t.hash)) {
                // One hash names one byte string, so a cached tile of another length means
                // the same hash was referenced from formats of different pixel sizes.
                if tile.len() != len {
                    return Err(FormatError::corrupt(format!("tile {} is referenced with different sizes", t.hash)));
                }
                s.put_tiles([(c, tile.clone())]);
                continue;
            }
            let mut bytes = self.fetch.tile(&t.hash, len)?;
            swap_to_le(&mut bytes, f.sample);
            s.tile_mut(c).bytes_mut().copy_from_slice(&bytes);
            if let Some(tile) = s.tile(c) {
                self.tiles.entry(f.sample).or_default().insert(t.hash.clone(), tile.clone());
            }
        }
        Ok(s)
    }

    fn opt_surface(&mut self, m: &Option<SurfaceM>) -> Result<Option<Surface>> {
        m.as_ref().map(|s| self.surface(s)).transpose()
    }

    fn opt_blob(&mut self, h: &Option<Hash>) -> Result<Option<Arc<Vec<u8>>>> {
        h.as_ref().map(|h| self.fetch.blob(h)).transpose()
    }

    fn id(&mut self, raw: u64) -> LayerId {
        let id = if self.preserve_ids { LayerId(raw) } else { LayerId::fresh() };
        self.id_map.insert(raw, id);
        id
    }

    fn contents_id(&mut self, raw: Option<u64>, source: &SmartSourceM) -> SmartContentsId {
        if let Some(raw) = raw {
            return *self.contents_id_map.entry(raw).or_insert_with(|| if self.preserve_ids { SmartContentsId(raw) } else { SmartContentsId::fresh() });
        }
        // Legacy embedded blobs may be deduplicated despite representing independent objects.
        // Only a nonempty linked path provides an existing shared-source identity.
        if let SmartSourceM::Linked { path } = source
            && !path.is_empty()
        {
            return *self.legacy_linked_contents.entry(path.clone()).or_insert_with(SmartContentsId::fresh);
        }
        SmartContentsId::fresh()
    }

    fn comp(&mut self, m: &LayerCompM) -> Result<LayerComp> {
        let mut states = Vec::with_capacity(m.states.len());
        for s in &m.states {
            let appearance = match &s.appearance {
                Some(a) => {
                    // Same normalisation as a live layer's effects on load (see `layer_with`).
                    let mut items = a.effects.items.clone();
                    photocraft_doc::sort_effects_canonical(&mut items);
                    Some(CompAppearance {
                        blend: a.blend,
                        opacity: a.opacity,
                        fill_opacity: a.fill_opacity,
                        effects: Effects { enabled: a.effects.enabled, items, psd_raw: self.opt_blob(&a.effects.psd_raw)?, reference: a.effects.reference },
                    })
                }
                None => None,
            };
            // States of layers deleted before the save keep their (now dangling) id, which
            // `layerComp.updateWarnings` reports; it must not collide with a live layer.
            let layer = self.id_map.get(&s.layer).copied().unwrap_or(LayerId(u64::MAX - s.layer.min(u64::MAX / 2)));
            states.push(CompLayerState { layer, visible: s.visible, position: s.position, appearance });
        }
        Ok(LayerComp {
            id: m.id,
            name: m.name.clone(),
            comment: m.comment.clone(),
            apply_visibility: m.apply_visibility,
            apply_position: m.apply_position,
            apply_appearance: m.apply_appearance,
            states,
        })
    }

    fn layer(&mut self, m: &LayerM, depth: usize) -> Result<Layer> {
        if depth > MAX_GROUP_DEPTH {
            return Err(too_deep());
        }
        // Children first, from this small frame: the conversion's large locals stay off the stack
        // that grows with each nesting level.
        let mut children = Vec::new();
        if let ContentM::Group { children: kids, .. } = &m.content {
            children.reserve(kids.len());
            for c in kids {
                children.push(self.layer(c, depth + 1)?);
            }
        }
        self.layer_with(m, children)
    }

    /// One layer, given its already converted group children.
    #[inline(never)]
    fn layer_with(&mut self, m: &LayerM, children: Vec<Layer>) -> Result<Layer> {
        // Unusable frame metadata is dropped rather than making the whole document unreadable;
        // the group and its vector mask still load.
        let frame = m.frame.clone().filter(|f| f.valid() && matches!(m.content, ContentM::Group { .. }));
        let content = match &m.content {
            ContentM::Raster { surface, strokes: None } => LayerContent::Raster(self.surface(surface)?),
            ContentM::Raster { surface, strokes: Some(strokes) } => {
                let strokes = strokes.iter().map(|k| self.stroke(k)).collect::<Result<Vec<_>>>()?;
                self.admit_stroke_tiles(&strokes, surface.format)?;
                LayerContent::Strokes(photocraft_doc::StrokeLayer { strokes: Arc::new(strokes), cache: self.surface(surface)? })
            }
            ContentM::Group { expanded, artboard, frame_stroke, .. } => {
                LayerContent::Group(Group { artboard: artboard.clone(), children, expanded: *expanded, frame_stroke: frame_stroke.clone() })
            }
            ContentM::Adjustment { adjustment } => LayerContent::Adjustment(adjustment.clone()),
            ContentM::Fill { fill } => LayerContent::Fill(fill.clone()),
            ContentM::Text {
                text,
                font_family,
                size_pt,
                color,
                transform,
                cache,
                cache_from_file,
                psd_raw,
                runs,
                paragraphs,
                shape,
                orientation,
                antialias,
                warp,
                fractional_widths,
                dynamic,
                hyphenation_limits: _,
                paragraph_spacing: _,
                hanging_punctuation: _,
            } => {
                let cache = self.opt_surface(cache)?;
                let psd_raw = self.opt_blob(psd_raw)?;
                // Not in the manifest: on, or what the layer's `TySh` says for a document saved
                // before the manifest kept the setting, so its next re-render keeps it (#5608).
                let fractional_widths =
                    fractional_widths.unwrap_or_else(|| psd_raw.as_deref().and_then(|raw| tysh_fractional_widths(raw.as_slice())) != Some(false));
                LayerContent::Text(TextLayer {
                    text: text.clone(),
                    font_family: font_family.clone(),
                    size_pt: *size_pt,
                    color: *color,
                    transform: *transform,
                    cache,
                    cache_from_file: *cache_from_file,
                    psd_raw,
                    runs: runs.clone(),
                    paragraphs: paragraphs.clone(),
                    shape: shape.clone(),
                    orientation: *orientation,
                    antialias: *antialias,
                    warp: warp.clone(),
                    fractional_widths,
                    dynamic: dynamic.map(photocraft_doc::text::DynamicText::normalized),
                })
            }
            ContentM::Shape { fill, cache, psd_raw, path, stroke, use_aligned_rendering, live, arrow_live, triangle_live, density, feather } => {
                LayerContent::Shape(ShapeLayer {
                    path: path.clone(),
                    fill: fill.clone(),
                    stroke: stroke.clone(),
                    use_aligned_rendering: *use_aligned_rendering,
                    live: arrow_live
                        .as_ref()
                        .filter(|shape| matches!(shape, photocraft_doc::LiveShape::ArrowLine { .. }))
                        .or_else(|| triangle_live.as_ref().filter(|shape| matches!(shape, photocraft_doc::LiveShape::Triangle { .. })))
                        .cloned()
                        .or_else(|| live.clone()),
                    cache: self.opt_surface(cache)?,
                    psd_raw: self.opt_blob(psd_raw)?,
                    density: *density,
                    feather: *feather,
                })
            }
            ContentM::Smart {
                contents_id,
                source,
                source_size,
                vector_preview,
                svgz_as_vector,
                transform,
                smart_filters,
                cache,
                psd_raw,
                filters_enabled,
                filter_mask,
                warp,
                stack_mode,
                interpolation,
                drawn_interpolation,
                perspective,
            } => LayerContent::Smart(SmartObject {
                contents_id: self.contents_id(*contents_id, source),
                source: match source {
                    SmartSourceM::Embedded { file_name, blob } => SmartSource::Embedded { file_name: file_name.clone(), bytes: self.fetch.blob(blob)? },
                    SmartSourceM::Linked { path } => SmartSource::Linked { path: path.clone() },
                },
                source_size: source_size
                    .filter(|size| !size.is_empty() && size.width.max(size.height) <= crate::MAX_CANVAS_SIDE && matches!(source, SmartSourceM::Linked { .. })),
                svgz_as_vector: *svgz_as_vector,
                vector_preview: match vector_preview {
                    // A display-only preview must not prevent recovery of the native source
                    // and cached pixels if its optional blob is missing or damaged.
                    Some(preview) => {
                        self.fetch.blob_bounded(&preview.svg, 16 << 20).ok().map(|svg| photocraft_doc::VectorPreview { source_hash: preview.source_hash, svg })
                    }
                    None => None,
                },
                transform: *transform,
                smart_filters: smart_filters.clone(),
                cache: self.opt_surface(cache)?,
                psd_raw: self.opt_blob(psd_raw)?,
                filters_enabled: *filters_enabled,
                filter_mask: match filter_mask {
                    Some(mm) => Some(LayerMask {
                        surface: self.surface(&mm.surface)?,
                        enabled: mm.enabled,
                        linked: mm.linked,
                        density: mm.density,
                        feather: mm.feather,
                    }),
                    None => None,
                },
                filter_mask_deleted: false,
                warp: warp.clone().filter(|w| w.mesh.as_ref().is_none_or(|m| m.is_valid())),
                stack_mode: *stack_mode,
                interpolation: *interpolation,
                drawn_interpolation: *drawn_interpolation,
                perspective: perspective.filter(|p| p.iter().all(|v| v.is_finite())),
            }),
            ContentM::Filter { filter } => LayerContent::Filter(filter.clone()),
        };
        let mask = match &m.mask {
            Some(mm) => {
                Some(LayerMask { surface: self.surface(&mm.surface)?, enabled: mm.enabled, linked: mm.linked, density: mm.density, feather: mm.feather })
            }
            None => None,
        };
        let fill_cache = match &m.fill_cache {
            Some(fc) => Some(FillCache { fill: fc.fill.clone(), surface: self.surface(&fc.surface)? }),
            None => None,
        };
        let mut psd_blocks = Vec::with_capacity(m.psd_blocks.len());
        for (k, h) in &m.psd_blocks {
            psd_blocks.push((key4(k)?, self.fetch.blob(h)?));
        }
        Ok(Layer {
            id: self.id(m.id),
            name: m.name.clone(),
            visible: m.visible,
            locks: m.locks,
            blend: m.blend,
            opacity: m.opacity,
            fill_opacity: m.fill_opacity,
            clipped: m.clipped,
            mask,
            vector_mask: m.vector_mask.clone(),
            frame: frame.map(Box::new),
            effects: {
                // A bundle saved before effects became canonical can hold them in add order; the
                // open normalises to Photoshop's canonical list order, as the PSD import does.
                let mut items = m.effects.items.clone();
                photocraft_doc::sort_effects_canonical(&mut items);
                Effects { enabled: m.effects.enabled, items, psd_raw: self.opt_blob(&m.effects.psd_raw)?, reference: m.effects.reference }
            },
            label: m.label,
            content,
            psd_blocks,
            psd_id: m.psd_id,
            psd_rect: m.psd_rect,
            fill_cache,
            link_group: m.link_group,
            excluded_channels: m.excluded_channels,
            blend_if: m.blend_if.clone(),
            advanced: m.advanced,
            video: m.video.as_ref().map(|v| self.video(v)).transpose()?,
            xmp: m.xmp.as_deref().map(Arc::from),
            generative: m.generative.as_ref().map(|g| self.generative(g)).transpose()?,
        })
    }

    /// Reconstruct checked native data while reserving/remapping IDs, validating resources and preserving references
    /// plus opaque conversion provenance.
    pub(crate) fn document(&mut self, m: &DocM) -> Result<Document> {
        // Reserve every stored id before allocating identities missing from older bundles. If an
        // id is implausibly large, remap the whole document while retaining shared contents groups.
        if self.preserve_ids {
            fn max_ids(layers: &[LayerM], depth: usize, max: &mut u64) -> Result<()> {
                if depth > MAX_GROUP_DEPTH && !layers.is_empty() {
                    return Err(too_deep());
                }
                for l in layers {
                    *max = (*max).max(l.id);
                    match &l.content {
                        ContentM::Group { children, .. } => max_ids(children, depth + 1, max)?,
                        ContentM::Smart { contents_id: Some(id), .. } => *max = (*max).max(*id),
                        _ => {}
                    }
                }
                Ok(())
            }
            let mut max = m.id;
            max_ids(&m.layers, 0, &mut max)?;
            self.preserve_ids = reserve_ids_through(max);
        }
        let layers = m.layers.iter().map(|l| self.layer(l, 0)).collect::<Result<Vec<_>>>()?;
        let mut channels = Vec::with_capacity(m.channels.len());
        for c in &m.channels {
            let mut ch = self.channel(c)?;
            if !c.shown_gray {
                shown_gray_from_legacy(&mut ch);
            }
            channels.push(ch);
        }
        let quick_mask = m.quick_mask.as_ref().map(|c| self.channel(c)).transpose()?;
        let mut md = Metadata {
            import_conversion: m.metadata.import_conversion.as_ref().map(|report| crate::import_conversion::from_manifest(report, self.fetch)).transpose()?,
            xmp: m.metadata.xmp.as_deref().map(std::sync::Arc::from),
            exif: self.opt_blob(&m.metadata.exif)?,
            text: m.metadata.text.clone(),
            psd_resources: Vec::new(),
            psd_global_blocks: Vec::new(),
            linked_stamps: m.metadata.linked_stamps.iter().map(|l| (l.path.clone(), linked_stamp(l))).collect(),
            psd_merged: None,
        };
        for (id, n, h) in &m.metadata.psd_resources {
            md.psd_resources.push((*id, n.clone(), self.fetch.blob(h)?));
        }
        for (s, k, h) in &m.metadata.psd_global_blocks {
            md.psd_global_blocks.push((key4(s)?, key4(k)?, self.fetch.blob(h)?));
        }
        let mut paths = Vec::with_capacity(m.paths.len());
        for p in &m.paths {
            paths.push(NamedPath { name: p.name.clone(), path: p.path.clone(), psd_raw: self.opt_blob(&p.psd_raw)?, symmetry: p.symmetry.clone() });
        }
        let mut patterns = Vec::with_capacity(m.patterns.len());
        for p in &m.patterns {
            // Sizes come from the file: a pattern with no tiles can claim any size, and renderers
            // allocate per pixel.
            let max = photocraft_doc::pattern::MAX_EDGE;
            if p.width == 0 || p.height == 0 {
                return Err(FormatError::corrupt(format!("pattern `{}` is {}×{} px", p.name, p.width, p.height)));
            }
            if p.width > max || p.height > max {
                return Err(FormatError::LimitExceeded(format!("pattern `{}` is {}×{} px (max {max} per side)", p.name, p.width, p.height)));
            }
            patterns.push(Pattern {
                id: p.id.clone(),
                name: p.name.clone(),
                width: p.width,
                height: p.height,
                source_mode: p.source_mode,
                source_table: p.source_table.clone(),
                surface: self.surface(&p.surface)?,
            });
        }
        let layer_comps = m.layer_comps.iter().map(|c| self.comp(c)).collect::<Result<Vec<_>>>()?;
        let last_document_state = m.last_document_state.as_ref().map(|c| self.comp(c)).transpose()?;
        // Layer-based slices follow their layer through id remapping; a dangling one becomes a
        // user slice (its rect stays where it was).
        let mut slices = m.slices.clone();
        for sl in &mut slices.list {
            if let Some(l) = sl.layer {
                sl.layer = self.id_map.get(&l.0).copied();
                if sl.layer.is_none() && sl.origin == photocraft_doc::SliceOrigin::Layer {
                    sl.origin = photocraft_doc::SliceOrigin::User;
                }
            }
        }
        // Variable targets follow their layers through id remapping; a dangling one keeps a
        // non-colliding placeholder so it stays a missing-layer skip rather than driving an
        // unrelated layer (#4969). With preserved ids the map is the identity and defs stay as saved.
        let mut variables = m.variables.clone();
        if !self.preserve_ids {
            for vd in &mut variables.defs {
                vd.layer = self.id_map.get(&vd.layer.0).copied().unwrap_or(LayerId(u64::MAX - vd.layer.0.min(u64::MAX / 2)));
            }
        }
        let from_artboard = artboard_roots(&layers, m.from_artboard.iter().filter_map(|id| self.id_map.get(id).copied()));
        let id = if self.preserve_ids { DocId(m.id) } else { DocId::fresh() };
        let mut doc = Document {
            id,
            name: m.name.clone(),
            size: m.size,
            resolution_dpi: m.resolution_dpi,
            mode: m.mode,
            depth: m.depth,
            icc_profile: self.opt_blob(&m.icc_profile)?,
            gray_before_linear: None,
            layers: layers.into(),
            channels,
            guides: m.guides.clone(),
            ruler_origin: m.ruler_origin,
            artboard_origin: [0, 0],
            selection: self.opt_surface(&m.selection)?,
            metadata: md,
            global_light: m.global_light,
            paths,
            work_path: m.work_path.clone(),
            clipping_path: m.clipping_path.clone(),
            quick_mask,
            quick_mask_unselected: m.quick_mask_unselected,
            // An opacity outside 0..1 is damage: the session's value applies instead.
            mask_overlay: m.mask_overlay.filter(|o| (0.0..=1.0).contains(&o.opacity)),
            patterns,
            color_table: m.color_table.clone(),
            color_indices: None,
            duotone: m.duotone.clone(),
            variables,
            timeline: m.timeline.clone(),
            file_encoding: m.file_encoding,
            content_credentials: m.content_credentials,
            layer_comps,
            // With `layout_comp` the manifest's `last_applied_comp` names the layout source (see
            // `written_last_applied`) and the marker is `marked_comp`.
            last_applied_comp: if m.layout_comp.is_some() { m.marked_comp } else { m.last_applied_comp },
            layout_comp: m.layout_comp,
            last_document_state,
            measurement: m.measurement.clone(),
            notes: m.notes.clone(),
            text_styles: m.text_styles.clone(),
            slices,
            from_artboard,
            first_ids: Default::default(),
            effects_hidden: false,
            canvas_state: Default::default(),
        };
        // A type layer saved before paragraphs kept their hyphenation limits, or their word spacing, letter spacing
        // and glyph scaling, holds the defaults in them; the values are in its kept type data and the document's shared
        // text block, which an unedited PSD export compares them with (#29151, #29156). One saved before they
        // kept hanging punctuation has it off, and its type data says what the file had (#31472).
        let mut legacy = Vec::new();
        legacy_paragraph_layers(&m.layers, &mut legacy);
        if !legacy.is_empty() {
            let txt2 = m
                .metadata
                .psd_global_blocks
                .iter()
                .find(|(_, k, _)| key4(k).is_ok_and(|k| &k == b"Txt2"))
                .and_then(|(_, _, h)| self.fetch.blob(h).ok())
                .and_then(|data| crate::legacy_hyphenation::parse_txt2(&data));
            for (raw, missing) in legacy {
                if let Some(LayerContent::Text(t)) = self.id_map.get(&raw).and_then(|id| doc.layer_mut(*id)).map(|l| &mut l.content) {
                    crate::legacy_hyphenation::restore(t, txt2.as_ref(), missing);
                }
            }
        }
        // Saved only while they held for the layer as saved, so they pair with its pixels as
        // loaded. Optional side data: indices of a layer the file doesn't hold, or damaged ones,
        // are dropped (Color Table then maps by nearest colour) rather than failing the open.
        doc.color_indices = m.color_indices.as_ref().and_then(|c| {
            let layer = *self.id_map.get(&c.layer)?;
            let pixels = doc.layer(layer)?.surface()?.clone();
            Some(ColorIndices { layer, pixels, indices: self.surface(&c.indices).ok()? })
        });
        Ok(doc)
    }

    fn channel(&mut self, c: &ChannelM) -> Result<AlphaChannel> {
        Ok(AlphaChannel {
            spot: c.spot,
            color: c.color,
            opacity: c.opacity,
            indicates: c.indicates,
            ..AlphaChannel::new(c.name.clone(), self.surface(&c.surface)?)
        })
    }
}

/// The ids of the type layers in `layers` (and their groups) that carry type data but were saved
/// before paragraphs kept their hyphenation limits, spacing ranges or hanging punctuation, with what they lack.
fn legacy_paragraph_layers(layers: &[LayerM], out: &mut Vec<(u64, crate::legacy_hyphenation::Missing)>) {
    for l in layers {
        match &l.content {
            ContentM::Text { psd_raw: Some(_), hyphenation_limits, paragraph_spacing, hanging_punctuation, .. }
                if !(*hyphenation_limits && *paragraph_spacing && *hanging_punctuation) =>
            {
                out.push((
                    l.id,
                    crate::legacy_hyphenation::Missing { limits: !hyphenation_limits, spacing: !paragraph_spacing, hanging: !hanging_punctuation },
                ));
            }
            ContentM::Group { children, .. } => legacy_paragraph_layers(children, out),
            _ => {}
        }
    }
}

/// Advance the global id counter past `max` so ids loaded from a file never
/// collide with ids minted later in this process. Returns `false` if `max`
/// is implausibly far ahead (the caller then remaps ids instead).
pub(crate) fn reserve_ids_through(max: u64) -> bool {
    let probe = LayerId::fresh().0;
    if max < probe {
        return true;
    }
    if max - probe > 10_000_000 {
        return false;
    }
    photocraft_doc::ensure_ids_above(max);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unhex_rejects_leading_plus() {
        // `u8::from_str_radix` accepts a leading `+`; unhex must not (#1818).
        assert!(unhex("+5").is_err());
        assert!(unhex("ab+5").is_err());
        assert!(unhex("+5cd").is_err());
    }

    #[test]
    fn unhex_rejects_non_hex_characters() {
        assert!(unhex("zz").is_err());
        assert!(unhex(" 1").is_err());
        assert!(unhex("g0").is_err());
    }

    #[test]
    fn unhex_accepts_valid_hex() {
        assert_eq!(unhex("00").unwrap(), vec![0x00]);
        assert_eq!(unhex("ff").unwrap(), vec![0xff]);
        assert_eq!(unhex("0123456789abcdef").unwrap(), vec![0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        assert_eq!(unhex("FF").unwrap(), vec![0xff]);
    }

    /// A fetch that serves one blob of stroke points, and counts what the loader charges.
    struct OneBlob {
        bytes: Arc<Vec<u8>>,
        charged: usize,
    }

    impl Fetch for OneBlob {
        fn charge(&mut self, n: usize) -> Result<()> {
            self.charged += n;
            Ok(())
        }
        fn budget(&self) -> u64 {
            1 << 30
        }
        fn tile(&mut self, _: &str, _: usize) -> Result<Vec<u8>> {
            Err(FormatError::corrupt("no tiles"))
        }
        fn blob(&mut self, _: &str) -> Result<Arc<Vec<u8>>> {
            Ok(self.bytes.clone())
        }
        fn blob_bounded(&mut self, _: &str, _: usize) -> Result<Arc<Vec<u8>>> {
            Ok(self.bytes.clone())
        }
    }

    fn load_stroke(fetch: &mut OneBlob, color: photocraft_color::Color) -> Result<photocraft_doc::VectorStroke> {
        let mut loader = Loader {
            fetch,
            preserve_ids: false,
            id_map: Default::default(),
            contents_id_map: Default::default(),
            legacy_linked_contents: Default::default(),
            tiles: Default::default(),
            stroke_points: Default::default(),
        };
        loader.stroke(&StrokeM { points: "h".into(), color, hardness: 1.0, parts: Vec::new() })
    }

    /// A stroke's colour is checked as its points are: an infinity (a JSON number past the `f32`
    /// range) would fail every later transform of the layer and put NaN into its pixels.
    #[test]
    fn a_stroke_colour_that_is_not_finite_is_refused() {
        let mut bytes = Vec::new();
        for v in [1.0f32, 2.0, 3.0, 1.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let mut fetch = OneBlob { bytes: Arc::new(bytes), charged: 0 };
        assert!(load_stroke(&mut fetch, photocraft_color::Color::rgb(1.0, 0.0, 0.0)).is_ok());
        for bad in [f32::INFINITY, f32::NAN] {
            let mut color = photocraft_color::Color::rgb(1.0, 0.0, 0.0);
            color.c[1] = bad;
            assert!(load_stroke(&mut fetch, color).is_err(), "{bad}");
            let mut color = photocraft_color::Color::rgb(1.0, 0.0, 0.0);
            color.alpha = bad;
            assert!(load_stroke(&mut fetch, color).is_err(), "alpha {bad}");
        }
    }

    /// The decoded points are held beside the blob they came from, so the load is charged for them.
    #[test]
    fn decoded_stroke_points_are_charged_to_the_load() {
        let bytes: Vec<u8> = [1.0f32, 2.0, 3.0, 1.0].iter().cycle().take(8).flat_map(|v| v.to_le_bytes()).collect();
        let mut fetch = OneBlob { bytes: Arc::new(bytes), charged: 0 };
        load_stroke(&mut fetch, photocraft_color::Color::BLACK).unwrap();
        assert_eq!(fetch.charged, 2 * STROKE_POINT_BYTES, "two points of 16 bytes");
    }

    #[test]
    fn unhex_rejects_odd_length() {
        assert!(unhex("0").is_err());
        assert!(unhex("abc").is_err());
    }
}
