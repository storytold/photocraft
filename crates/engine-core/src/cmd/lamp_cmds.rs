//! Filter › Render › Place Lamps: lights the active pixel layer with a lamp placed in the photo,
//! which casts shadows ([`photocraft_algo::lamps`]).
//!
//! The shape of the photo comes from a depth map the document has, chosen as Lens Blur's is: the
//! layer's mask, its transparency or an alpha channel, white where things are near. The light
//! multiplies the layer's own pixels; nothing is drawn. The shape is measured on a reduced copy and
//! the last one is kept, so a lamp can be dragged live.

use std::hash::Hasher as _;
use std::sync::{Arc, Mutex, PoisonError};

use photocraft_algo::lamps::{Lamp, Scene};
use photocraft_algo::resample::{Resample, resize_surface_in_canvas};
use photocraft_color::convert::srgb_to_linear;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session, lens_cmds};

pub const PLACE_LAMPS: &str = "filter.render.placeLamps";

const LABEL: &str = "Place Lamps";

/// The longer side of the copy the scene is measured on, at most. The light is lined up with the
/// full photo's edges.
const SCENE_SIDE: u32 = 800;
/// Rows of the layer lit at a time.
const BAND: i32 = 256;

fn bad(msg: String) -> EngineError {
    EngineError::BadParams { cmd: PLACE_LAMPS.into(), msg }
}

/// The number `key` of `p`, `default` when absent, refused outside `range`.
fn number(p: &Value, key: &str, default: f32, range: std::ops::RangeInclusive<f32>) -> Result<f32> {
    let Some(v) = p.get(key) else { return Ok(default) };
    let v = v.as_f64().map(|v| v as f32).filter(|v| range.contains(v));
    v.ok_or_else(|| bad(format!("\"{key}\" must be a number from {} to {}", range.start(), range.end())))
}

/// The lamp's colour as linear RGB, from `#rrggbb`. White when absent.
fn color(p: &Value) -> Result<[f32; 3]> {
    let Some(v) = p.get("color") else { return Ok([1.0; 3]) };
    let hex = v.as_str().and_then(crate::commands::parse_hex);
    hex.map(|c| [c[0], c[1], c[2]].map(srgb_to_linear)).ok_or_else(|| bad("\"color\" must be #rrggbb".into()))
}

/// What a run lights a photo with.
struct Lighting {
    lamp: Lamp,
    /// How much of the photo's own light stays, 0 to 1.
    keep: f32,
}

impl Lighting {
    fn read(p: &Value) -> Result<Lighting> {
        let lamp = Lamp {
            x: number(p, "x", 0.3, -0.5..=1.5)?,
            y: number(p, "y", 0.25, -0.5..=1.5)?,
            height: number(p, "height", 0.5, -0.3..=2.0)?,
            color: color(p)?,
            // Half is a normal exposure, so there is as much room above it as below.
            power: number(p, "intensity", 50.0, 0.0..=100.0)? / 50.0,
            size: 0.02 + 0.003 * number(p, "diffusion", 20.0, 0.0..=100.0)?,
        };
        Ok(Lighting { lamp, keep: number(p, "ambient", 30.0, 0.0..=100.0)? / 100.0 })
    }
}

/// Where the depth of the photo is.
enum DepthMap {
    /// The lit layer's own transparency.
    Transparency,
    /// The first channel of a layer mask or an alpha channel.
    Surface(Surface),
}

/// The depth map `p` names for layer `id`, or `Err` saying what is missing.
fn depth_map(doc: &Document, id: LayerId, p: &Value) -> Result<DepthMap> {
    let missing = |msg: String| Err(EngineError::Other(msg));
    match p.get("depthMap").and_then(Value::as_str).unwrap_or("none") {
        "transparency" => Ok(DepthMap::Transparency),
        "layerMask" => match doc.layer(id).and_then(|l| l.mask.as_ref()) {
            Some(mask) => Ok(DepthMap::Surface(mask.surface.clone())),
            None => missing("Place Lamps: the layer has no layer mask to read the depth from".into()),
        },
        "channel" => {
            let Some(channel) = p.get("depthChannel") else {
                return missing("Place Lamps: `depthMap` channel needs `depthChannel` (an alpha channel's index or name)".into());
            };
            match crate::edit_menu_cmds::channel_mask(doc, channel) {
                Some(surface) => Ok(DepthMap::Surface(surface.clone())),
                None => missing(format!("Place Lamps: the document has no alpha channel {channel}")),
            }
        }
        _ => missing(
            "Place Lamps needs a depth map: choose an alpha channel or a layer mask that is white where things are near and black where they are far".into(),
        ),
    }
}

/// Which photo a scene is of: the layer, and where its depth is read.
#[derive(Clone, PartialEq)]
struct Source {
    layer: (DocId, LayerId),
    /// The params `depthMap` and `depthChannel`.
    map: [Value; 2],
    inverted: bool,
}

impl Source {
    fn of(layer: (DocId, LayerId), p: &Value) -> Source {
        Source { layer, map: [p["depthMap"].clone(), p["depthChannel"].clone()], inverted: p["invert"] == true }
    }
}

/// The scene last measured, kept while the lamp in it moves.
struct Measured {
    /// The photo and its depth.
    of: u64,
    source: Source,
    scene: Arc<Scene>,
}

static LAST_SCENE: Mutex<Option<Measured>> = Mutex::new(None);

/// The scene in `photo`, a copy of the layer of `source`, by the `depth` of its pixels. It is measured only when `last` is of
/// another photo or depth. `None` when the photo is too thin to have a shape.
fn scene_of(last: &Mutex<Option<Measured>>, source: Source, photo: &Reduced, depth: &[f32]) -> Option<Arc<Scene>> {
    let mut hash = std::hash::DefaultHasher::new();
    hash.write_usize(photo.size.0);
    hash.write_u8(photo.linear.into());
    for v in photo.px.iter().flatten().chain(depth) {
        hash.write_u32(v.to_bits());
    }
    let of = hash.finish();
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = last.as_mut().filter(|kept| kept.of == of) {
        kept.source = source;
        return Some(Arc::clone(&kept.scene));
    }
    let scene = Arc::new(Scene::from_depth(&photo.px, depth, photo.size.0, photo.size.1, photo.linear)?);
    *last = Some(Measured { of, source, scene: Arc::clone(&scene) });
    Some(scene)
}

/// The `height` that stands a lamp just in front of what the active layer shows at (`x`, `y`), fractions of the
/// canvas, by the depth map the command's params `p` name. `None` until a preview has measured that; it never waits
/// for one.
pub fn height_at(s: &Session, p: &Value, x: f32, y: f32) -> Option<f64> {
    let d = s.active()?;
    let last = LAST_SCENE.try_lock().ok()?;
    height_in(last.as_ref()?, &Source::of((d.doc.id, d.active_layer?), p), x, y)
}

fn height_in(kept: &Measured, source: &Source, x: f32, y: f32) -> Option<f64> {
    // Whole steps of the dialog's slider.
    (kept.source == *source).then(|| (f64::from(kept.scene.height_at(x, y)) * 100.0).round() / 100.0)
}

/// A copy of an image, at most [`SCENE_SIDE`] a side.
struct Reduced {
    /// Straight RGBA.
    px: Vec<[f32; 4]>,
    size: (usize, usize),
    linear: bool,
}

/// `surf`, a layer or a mask of an image that fills `canvas`, reduced so the image's longer side is at most [`SCENE_SIDE`].
fn reduced(surf: &Surface, canvas: Rect) -> Reduced {
    let (w, h) = (canvas.width(), canvas.height());
    let zoom = (f64::from(SCENE_SIDE) / f64::from(w.max(h).max(1))).min(1.0);
    let small = Rect::new(0, 0, (f64::from(w) * zoom).round().max(1.0) as i32, (f64::from(h) * zoom).round().max(1.0) as i32);
    let size = (small.width() as usize, small.height() as usize);
    let mut px = vec![[0.0f32; 4]; size.0 * size.1];
    if zoom < 1.0 {
        let (sx, sy) = (f64::from(small.width()) / f64::from(w), f64::from(small.height()) / f64::from(h));
        resize_surface_in_canvas(surf, sx, sy, Resample::Bilinear, canvas).read_rgba_into(small, &mut px);
    } else {
        surf.read_rgba_into(small, &mut px);
    }
    Reduced { px, size, linear: surf.format().sample == SampleType::F32 }
}

/// `surf`, a layer of an image that fills `canvas`, lit as `lighting` says. `scene` finds the scene in a reduced copy
/// of it; without one the layer stays as it is.
fn light_surface(surf: &Surface, canvas: Rect, lighting: &Lighting, scene: impl FnOnce(&Reduced) -> Option<Arc<Scene>>) -> Surface {
    let fmt = surf.format();
    // A layer can be one opaque colour without holding a single pixel.
    let filled = !fmt.alpha || surf.default_pixel().last().is_some_and(|alpha| *alpha > 0.0);
    let area = if filled { surf.content_bounds().union(&canvas) } else { surf.content_bounds() };
    let mut out = surf.clone();
    if area.is_empty() {
        return out;
    }
    let photo = reduced(surf, canvas);
    let Some(scene) = scene(&photo) else { return out };
    let light = scene.light(&[lighting.lamp], lighting.keep);
    // Band by band, so a large photo isn't held twice as floats.
    for y in (area.y0..area.y1).step_by(BAND as usize) {
        let band = Rect::new(area.x0, y, area.x1, (y + BAND).min(area.y1));
        let mut px = vec![[0.0f32; 4]; band.width() as usize * band.height() as usize];
        surf.read_rgba_into(band, &mut px);
        light.apply(&mut px, band, (canvas.width(), canvas.height()), photo.linear);
        let mut data = vec![0.0f32; px.len() * fmt.channels()];
        for (p, o) in px.iter().zip(data.chunks_exact_mut(fmt.channels())) {
            from_rgba_into(&fmt, *p, o);
        }
        out.write_region_par(band, &data);
    }
    out.prune();
    out
}

fn place_lamps(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::layer_param(s, p)?;
    if d.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Smart(_))) {
        return Err(bad(NEEDS_PIXELS.into()));
    }
    let lighting = Lighting::read(p)?;
    let map = depth_map(&d.doc, id, p)?;
    let source = Source::of((d.doc.id, id), p);
    lens_cmds::run_filter(
        s,
        PLACE_LAMPS,
        LABEL,
        p,
        p.clone(),
        false,
        false,
        move |surf, canvas| {
            light_surface(surf, canvas, &lighting, |photo| {
                let near: Vec<f32> = match &map {
                    DepthMap::Transparency => photo.px.iter().map(|p| p[3]).collect(),
                    DepthMap::Surface(map) => reduced(map, canvas).px.iter().map(|p| p[0]).collect(),
                };
                let depth: Vec<f32> = if source.inverted { near.iter().map(|v| 1.0 - v).collect() } else { near };
                scene_of(&LAST_SCENE, source, photo, &depth)
            })
        },
        |id, ms| json!({ "layer": id.0, "ms": ms }),
    )
}

const NEEDS_PIXELS: &str = "Place Lamps needs a pixel layer: rasterize the smart object first";

/// A pixel layer in an RGB or Grayscale document.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    crate::filters::has_filterable_layer(s)?;
    let d = s.active().ok_or("no document open")?;
    if d.active_layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Smart(_))) {
        return Err(NEEDS_PIXELS.into());
    }
    match d.doc.mode {
        ColorMode::Rgb | ColorMode::Grayscale => Ok(()),
        m => Err(format!("Place Lamps needs an RGB or Grayscale document (this one is {m:?})")),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: PLACE_LAMPS,
        label: "Place Lamps…",
        menu: &["Filter", "Render"],
        shortcut: None,
        params: r##"{"depthMap":"none|transparency|layerMask|channel","depthChannel":index|name?,"invert":bool,"x":-0.5..1.5=0.3,"y":-0.5..1.5=0.25,"height":-0.3..2=0.5,"color":color=#ffffff,"intensity":0..100=50,"diffusion":0..100=20,"ambient":0..100=30,"layer":id?} (depthMap: the depth of the photo, white where things are near, invert: where they are far; needed; x, y: where the lamp stands, as fractions of the canvas, also outside it; height: 0.3 is level with the nearest thing, less is farther back, more is nearer the camera; diffusion: how soft its shadows are; ambient: how much of the photo's own light stays)"##,
        enabled,
        run: place_lamps,
        journal: true,
    }]
}

#[cfg(test)]
#[path = "lamp_cmds_tests.rs"]
mod tests;
