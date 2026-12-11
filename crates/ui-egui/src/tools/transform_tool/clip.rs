//! Clipping masks in the Free Transform live preview (#6700).
//!
//! The box draws the moving layer on its own, over the document without it. A layer clipped to a
//! base that stays would show whole, and the layers clipped to a moving base would vanish with
//! the base hidden under the box. So a layer in a clipping group is composited each frame through
//! the styled preview's hook ([`StyledSource`]), as the commit will draw it: a moving clipped
//! layer shows only through its base's pixels, and a moving base carries the layers clipped to
//! it, which stay in place and show through it where it now is.
//!
//! Like the styled preview, the composite is drawn over the canvas with Normal blending: the
//! moving layer's blend mode shows against the layers under it only after the commit.

use craft::imaging::ui::transform_preview::{StylePlan, StyledContent, StyledSource};
use egui::ColorImage;
use photocraft_color::{BlendMode, ColorMode, PixelFormat};
use photocraft_compose::effects;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::preview::{read_surface, solo_layer};
use crate::PhotocraftApp;
use crate::transform_fx;

/// The clipping group a moving layer previews with.
pub(crate) enum ClipPreview {
    /// The moving layer is clipped to `base`, which stays: `shape` is the base's pixels.
    Clipped { base: LayerId, shape: Rendered },
    /// The moving layer is a clipping base: the layers clipped to it, from the bottom up, with
    /// their pixels (`None` for an adjustment layer, which has none of its own).
    Base { clipped: Vec<(LayerId, Option<Rendered>)> },
}

/// A layer rendered on its own: its pixels with its masks, without its style, opacity, fill or
/// blend mode (the work layer applies those live). Premultiplied texels over `rect`, of which
/// `uv` covers it, reduced like the moving texels when the layer is larger than a texture.
pub(crate) struct Rendered {
    rect: Rect,
    image: ColorImage,
    uv: [f32; 2],
}

impl ClipPreview {
    /// The clipping group the layer `id` of `doc` moves in, when it moves whole: `None` for a
    /// layer in no clipping group.
    pub(super) fn of(doc: &Document, id: LayerId, max_side: usize) -> Option<Self> {
        let path = doc.path_of(id)?;
        let (k, parent) = path.split_last()?;
        let siblings: &[Layer] = if parent.is_empty() {
            &doc.layers
        } else {
            match &doc.layer_at(parent)?.content {
                LayerContent::Group(g) => &g.children,
                _ => return None,
            }
        };
        let layer = siblings.get(*k)?;
        if layer.clipped {
            let base = siblings.get(..*k)?.iter().rev().find(|l| !l.clipped)?;
            return Some(Self::Clipped { base: base.id, shape: Rendered::of(doc, base.id, max_side)? });
        }
        let clipped: Vec<_> = siblings
            .get(k + 1..)?
            .iter()
            .take_while(|l| l.clipped)
            .map(|l| (l.id, (!matches!(l.content, LayerContent::Adjustment(_))).then(|| Rendered::of(doc, l.id, max_side)).flatten()))
            .collect();
        (!clipped.is_empty()).then_some(Self::Base { clipped })
    }

    /// Hide in `doc` (the document under the box) the layers this preview draws over the box.
    pub(super) fn hide_in(&self, doc: &mut Document) {
        if let Self::Base { clipped } = self {
            for (id, _) in clipped {
                if let Some(l) = doc.layer_mut(*id) {
                    l.visible = false;
                }
            }
        }
    }

    /// The layers drawn over the box besides the moving one.
    pub(super) fn drawn(&self) -> impl Iterator<Item = LayerId> + '_ {
        let ids: &[(LayerId, Option<Rendered>)] = match self {
            Self::Base { clipped } => clipped,
            Self::Clipped { .. } => &[],
        };
        ids.iter().map(|(id, _)| *id)
    }
}

impl Rendered {
    fn of(doc: &Document, id: LayerId, max_side: usize) -> Option<Self> {
        let layer = doc.layer(id)?;
        let canvas = doc.bounds();
        let rect = photocraft_compose::composite_bounds(layer, canvas).unwrap_or(canvas).intersect(&canvas);
        if rect.is_empty() {
            return Some(Self { rect, image: ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]), uv: [1.0, 1.0] });
        }
        let mut solo = doc.clone();
        solo_layer(&mut solo.layers, id);
        let l = solo.layer_mut(id)?;
        l.visible = true;
        l.effects.enabled = false;
        l.opacity = 1.0;
        l.fill_opacity = 1.0;
        l.blend = BlendMode::Normal;
        let buf = photocraft_compose::render(&solo, rect);
        let mut s = Surface::new(PixelFormat::RGBA8);
        let flat: Vec<f32> = buf.px.iter().flat_map(|p| *p).collect();
        s.write_region(rect, &flat);
        let pixels = read_surface(&s, rect, max_side);
        Some(Self { rect, image: pixels.image, uv: pixels.base_uv })
    }

    /// The straight `[r, g, b, a]` at the document point `(x, y)`, transparent outside.
    fn at(&self, x: f64, y: f64) -> [f32; 4] {
        let r = self.rect;
        let (w, h) = (f64::from(r.width()), f64::from(r.height()));
        let (u, v) = ((x - f64::from(r.x0)) / w, (y - f64::from(r.y0)) / h);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return [0.0; 4];
        }
        let [iw, ih] = self.image.size;
        let tx = ((u * f64::from(self.uv[0]) * iw as f64) as usize).min(iw.saturating_sub(1));
        let ty = ((v * f64::from(self.uv[1]) * ih as f64) as usize).min(ih.saturating_sub(1));
        self.image.pixels.get(ty * iw + tx).map_or([0.0; 4], |c| c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0))
    }

    /// These pixels over the work rectangle `area` at `scale` work pixels per document pixel, as
    /// a layer's surface.
    fn work_surface(&self, area: Rect, scale: f64) -> Surface {
        let mut s = Surface::new(PixelFormat::RGBA8);
        let r = self.rect;
        let edge = |v: i32, up: bool| {
            let v = f64::from(v) * scale;
            (if up { v.ceil() } else { v.floor() }) as i32
        };
        let area = area.intersect(&Rect::new(edge(r.x0, false), edge(r.y0, false), edge(r.x1, true), edge(r.y1, true)));
        if area.is_empty() {
            return s;
        }
        let mut flat = Vec::with_capacity(area.width() as usize * area.height() as usize * 4);
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                flat.extend(self.at((f64::from(x) + 0.5) / scale, (f64::from(y) + 0.5) / scale));
            }
        }
        s.write_region(area, &flat);
        s
    }
}

/// The open session's moving layer in its clipping group, as the framework's styled preview
/// composites it.
pub struct ClipSource<'a> {
    /// The document as it is now: the layers' opacity, fill, style and visibility, so edits made
    /// while the box is open show.
    doc: &'a Document,
    layer: &'a Layer,
    clip: &'a ClipPreview,
    revision: u64,
}

impl<'a> ClipSource<'a> {
    /// The source of the open session's moving layer. `None` for a layer in no clipping group or
    /// a hidden one.
    pub fn new(app: &'a PhotocraftApp) -> Option<Self> {
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        let clip = pv.clip.as_ref()?;
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let layer = st.doc.layer(LayerId(t.layer)).filter(|l| l.visible)?;
        Some(Self { doc: &st.doc, layer, clip, revision: transform_fx::revision_of(st.revision, layer) })
    }

    /// The still layers of the group as they are now.
    fn clipped(&self) -> impl Iterator<Item = (&'a Layer, Option<&'a Rendered>)> + '_ {
        let ids: &'a [(LayerId, Option<Rendered>)] = match self.clip {
            ClipPreview::Base { clipped } => clipped,
            ClipPreview::Clipped { .. } => &[],
        };
        ids.iter().filter_map(|(id, px)| Some((self.doc.layer(*id)?, px.as_ref())))
    }
}

impl StyledSource for ClipSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        // The clip itself is one lookup per pixel; each clipped layer is composited again.
        self.clipped().fold(transform_fx::pixel_cost_ns(self.layer) + 4.0, |c, (l, _)| c + transform_fx::pixel_cost_ns(l))
    }

    fn reach(&self, scale: f64) -> i32 {
        // What is clipped stays inside the base: only the moving layer's own style reaches out.
        effects::margin(&transform_fx::work_layer(self.layer, scale))
    }

    fn compose(&self, plan: &StylePlan, content: &StyledContent) -> Option<ColorImage> {
        let work = transform_fx::work_layer(self.layer, plan.scale);
        match self.clip {
            ClipPreview::Clipped { base, shape } => {
                let mut buf = transform_fx::compose(self.doc, &work, plan, content)?;
                // The base shows its clipped layers at its opacity; hidden, it hides them.
                let opacity = self.doc.layer(*base).map_or(0.0, |b| if b.visible { b.opacity } else { 0.0 });
                let (s, w) = (plan.scale, buf.rect.width().max(1) as usize);
                let (x0, y0) = (buf.rect.x0, buf.rect.y0);
                for (i, p) in buf.px.iter_mut().enumerate() {
                    let (x, y) = (x0 + (i % w) as i32, y0 + (i / w) as i32);
                    p[3] *= shape.at((f64::from(x) + 0.5) / s, (f64::from(y) + 0.5) / s)[3] * opacity;
                }
                Some(transform_fx::image(&buf))
            }
            ClipPreview::Base { .. } => self.compose_group(work, plan, content),
        }
    }
}

impl ClipSource<'_> {
    /// The moving base (`work`, with `content` as its pixels) and the layers clipped to it,
    /// composited at `plan.scale` over `plan.shown` by the compositor that draws the document.
    fn compose_group(&self, mut work: Layer, plan: &StylePlan, content: &StyledContent) -> Option<ColorImage> {
        let area = Rect::new(content.rect.x0, content.rect.y0, content.rect.x1, content.rect.y1);
        if content.texels.len() != area.width() as usize * area.height() as usize {
            return None;
        }
        let flat: Vec<f32> = content.texels.iter().flat_map(|p| *p).collect();
        if let Some(s) = work.surface_mut() {
            s.write_region(area, &flat);
        }
        work.clipped = false;
        let s = plan.scale;
        let mut layers = vec![work];
        for (l, px) in self.clipped() {
            let mut c = l.clone();
            c.clipped = true;
            c.mask = None;
            c.vector_mask = None;
            c.fill_cache = None;
            if let Some(px) = px {
                c.content = LayerContent::Raster(px.work_surface(area, s));
            }
            photocraft_engine::image_cmds::scale_effects_preview(&mut c.effects, s as f32);
            c.effects.reference = c.effects.reference.map(|(x, y)| (x * s, y * s));
            layers.push(c);
        }
        let shown = Rect::new(plan.shown.x0, plan.shown.y0, plan.shown.x1, plan.shown.y1);
        let size = photocraft_geom::Size::new(shown.x1.max(1) as u32, shown.y1.max(1) as u32);
        // At the document's depth: 32-bit documents blend in linear light.
        let mut group = Document::new("", size, ColorMode::Rgb, self.doc.depth);
        group.global_light = self.doc.global_light;
        group.patterns = self.doc.patterns.clone();
        group.layers = layers.into();
        Some(transform_fx::image(&photocraft_compose::render(&group, shown)))
    }
}
