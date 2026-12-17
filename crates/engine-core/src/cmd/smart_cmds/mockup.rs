use super::{BlendMode, ColorMode, EngineError, LayerContent, LayerId, Rect, Result, Session, SmartFilter, Value, json, other};
use photocraft_algo::Image;

#[cfg(windows)]
mod depth;
mod perspective;

const DISPLACE: &str = "filter.distort.displace";
const MAX_SURFACE_PIXELS: u64 = 8_000_000;

fn layers(s: &Session) -> std::result::Result<(LayerId, Option<LayerId>, LayerId), String> {
    let st = s.active().ok_or("Open an image first.")?;
    let ids = crate::layer_multi_cmds::selected(s);
    let (base, depth, art) = match crate::layer_multi_cmds::top_level(&st.doc, &ids)[..] {
        [base, art] => (base, None, art),
        [base, depth, art] if st.doc.layer(depth).is_some_and(|l| !l.visible && matches!(&l.content, LayerContent::Raster(_))) => (base, Some(depth), art),
        _ => return Err("Select a base image, an optional hidden depth map and the artwork.".into()),
    };
    let doc = &st.doc;
    let base_layer = doc.layer(base).ok_or("Select a base image.")?;
    let art_layer = doc.layer(art).ok_or("Select an artwork layer.")?;
    if doc.mode != ColorMode::Rgb || !matches!(&base_layer.content, LayerContent::Raster(_) | LayerContent::Smart(_)) {
        return Err("Select a pixel or smart layer as the base in an RGB document.".into());
    }
    let base_path = doc.path_of(base).ok_or("Select a base image.")?;
    let art_path = doc.path_of(art).ok_or("Select an artwork layer.")?;
    let adjacent = |base_path: &[usize], art_path: &[usize]| match (base_path.split_last(), art_path.split_last()) {
        (Some((b, bp)), Some((a, ap))) => bp == ap && b + 1 == *a,
        _ => false,
    };
    let consecutive = match depth {
        Some(id) => doc.path_of(id).is_some_and(|path| adjacent(&base_path, &path) && adjacent(&path, &art_path)),
        None => adjacent(&base_path, &art_path),
    };
    let locks = doc.effective_locks(art);
    if !consecutive || !base_layer.visible || !art_layer.visible || art_layer.clipped || locks.all || locks.pixels {
        return Err("Select a visible, editable artwork layer immediately above the visible base image.".into());
    }
    let area = doc.bounds();
    if u64::from(area.width()) * u64::from(area.height()) > MAX_SURFACE_PIXELS {
        return Err("The mockup preview supports up to 8 megapixels.".into());
    }
    Ok((base, depth, art))
}

/// Keep live filter inputs attached when a command replaces a layer.
pub(crate) fn retarget_inputs(doc: &mut super::Document, from: LayerId, to: LayerId) {
    let ids: Vec<_> = doc.walk().into_iter().map(|(_, _, layer)| layer.id).collect();
    for id in ids {
        let Some(layer) = doc.layer_mut(id) else { continue };
        let LayerContent::Smart(sm) = &mut layer.content else { continue };
        for filter in sm.smart_filters.iter_mut().filter(|filter| filter.params["__mockupSurface"] == true) {
            for key in ["__mockupBaseLayer", "__mockupDepthLayer"] {
                if filter.params[key].as_u64() == Some(from.0) {
                    filter.params[key] = json!(to.0);
                }
            }
        }
    }
}

pub(super) fn enabled(s: &Session) -> std::result::Result<(), String> {
    layers(s).map(|_| ())
}

pub(super) fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = p["mode"].as_str().unwrap_or("fabric");
    if !matches!(mode, "auto" | "architecture" | "fabric") {
        return Err(other("Choose Architecture or Fabric."));
    }

    let wall = perspective::calibrate(p)?;
    let estimate_depth = mode != "fabric" && s.authorize.is_none();
    let (base, depth, art) = layers(s).map_err(other)?;
    super::placing::refuse_open_contents(s, &[art])?;
    let id = s.edit("Convert to Mockup", |doc, active| {
        let surface = doc.layer(base).ok_or(EngineError::NoLayer(base))?;
        let area = doc.bounds();
        let pixels = photocraft_compose::render_layer_in(doc, surface, area);
        if pixels.rect != area || !pixels.px.iter().any(|p| p[3] > 0.0) {
            return Err(other("The base layer has no visible pixels on the canvas."));
        }
        let (map, depth_source, mut plane_depth) = if let Some(depth) = depth {
            let mut layer = doc.layer(depth).ok_or(EngineError::NoLayer(depth))?.clone();
            layer.visible = true;
            let height = photocraft_compose::render_layer_in(doc, &layer, area);
            if height.rect != area || !height.px.iter().any(|p| p[3] > 0.0) {
                return Err(other("The depth map has no pixels on the canvas."));
            }
            (fold_map(&height, true, false), "layer", Value::Null)
        } else if mode == "fabric" {
            (fold_map(&pixels, false, true), "fabric", Value::Null)
        } else {
            automatic_map(&pixels, estimate_depth)?
        };
        if plane_depth.is_object() {
            plane_depth["guides"] = perspective::guide_image(&pixels);
        }
        // Displace samples in canvas coordinates, so moving the artwork keeps the folds fixed.
        let scale = (area.width().min(area.height()) as f32 * 0.045 / 1.28).clamp(12.0, 120.0);
        let artwork = doc.layer(art).ok_or(EngineError::NoLayer(art))?;
        let layer = super::layer_to_smart(doc, artwork)?;
        let LayerContent::Smart(sm) = &layer.content else { return Err(other("Could not create the mockup layer.")) };
        let bounds = sm.cache.as_ref().map(super::Surface::content_bounds).unwrap_or(area).intersect(&area);
        let seed = if bounds.is_empty() { area } else { bounds };
        let (color, segment) = surface_segment(&pixels, ((seed.x0 + seed.x1) / 2, (seed.y0 + seed.y1) / 2));
        if plane_depth.is_object() {
            let center = [f64::from(seed.x0) + f64::from(seed.width()) * 0.5, f64::from(seed.y0) + f64::from(seed.height()) * 0.5];
            plane_depth["referenceDepth"] = json!(perspective::sample_depth(&plane_depth, area, center));
        }
        let wall = if wall.is_object() { wall } else { perspective::estimate_scene(&plane_depth, area) };
        let mode = if mode == "auto" { if wall.is_object() { "architecture" } else { "fabric" } } else { mode };
        let fabric = mode == "fabric";
        if !fabric && !wall.is_object() && !plane_depth.is_object() {
            return Err(other("Could not calibrate the surface for Architecture. Supply wall guides or use Fabric."));
        }
        let settings = json!({
            "horizontal": scale, "vertical": scale, "__mockupSurface": true,
            "__mockupBaseLayer": base.0, "__mockupMode": mode,
            "__mockupDepth": if fabric { 50 } else { 100 },
            "__mockupPerspective": if fabric { 0 } else { 100 },
            "__mockupLighting": if fabric { 50 } else { 75 },
            "__mockupTexture": if fabric { 50 } else { 65 },
            "__mockupAccent": if fabric { 50 } else { 0 },
            "__mockupSegmentation": if fabric { 30 } else { 0 },
            "__mockupNormals": 0, "__mockupColorMask": 0,
            "__mockupColorTolerance": if fabric { 50 } else { 25 },
            "__mockupDepthLayer": depth.map(|id| id.0),
            "__mockupWall": wall, "__mockupFrame": frame_json(area),
            "__mockupWallReferenceX": f64::from(seed.x0) + f64::from(seed.width()) * 0.5,
            "__mockupMaskColor": color, "__mockupSegmentMap": segment, "__mockupDepthSource": depth_source, "__mockupPlaneDepth": plane_depth
        });
        let params = photocraft_io::smart_map::displace_embed_map(&settings, &map).ok_or_else(|| other("Could not embed the mockup displacement map."))?;
        let id = layer.id;
        doc.insert_above(Some(art), layer);
        let filter = SmartFilter { command: DISPLACE.into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true };
        super::filters::add_smart_filter(doc, id, filter, None)?;
        doc.remove(art).ok_or(EngineError::NoLayer(art))?;
        super::placing::retarget_layer_refs(doc, art, id, 1.0);
        crate::layer_multi_cmds::validate_mockup_dependencies(doc, id)?;
        *active = Some(id);
        Ok(id)
    })?;
    crate::layer_multi_cmds::reselect(s, vec![id], Some(id));
    let source = s.active().and_then(|st| st.doc.layer(id)).and_then(|layer| match &layer.content {
        LayerContent::Smart(sm) => sm.smart_filters.first()?.params["__mockupDepthSource"].as_str(),
        _ => None,
    });
    Ok(json!({"layer": id.0, "depthSource": source}))
}

fn automatic_map(base: &photocraft_compose::Buffer, _estimate_depth: bool) -> Result<(Image, &'static str, Value)> {
    #[cfg(windows)]
    if _estimate_depth && let Some((w, h, heights)) = depth::estimate(base)? {
        let depth: Vec<_> = heights.iter().map(|v| (v * 255.0).round() as u8).collect();
        return Ok((project_surface(w, h, &heights), "estimated", json!({"w": w, "h": h, "depth": depth})));
    }
    Ok((fold_map(base, false, false), "luminance", Value::Null))
}

/// Resample the supplied height map or the luminance fallback onto a small grid.
fn fold_map(base: &photocraft_compose::Buffer, explicit_depth: bool, calibrate_fabric: bool) -> Image {
    let width = base.rect.width() as usize;
    let height = base.rect.height() as usize;
    let step = width.max(height).div_ceil(192);
    let w = width.div_ceil(step);
    let h = height.div_ceil(step);
    let mut luma = vec![0.0; w * h];
    let mut weights = vec![0.0; w * h];
    for (i, p) in base.px.iter().enumerate() {
        let cell = (i / width / step) * w + (i % width) / step;
        luma[cell] += luminance(p) * p[3];
        weights[cell] += p[3];
    }
    let blur = |values: &[f32]| photocraft_algo::matting::gaussian_blur(values, w, h, 3.0);
    let weights = blur(&weights);
    let mut height_field = blur(&luma);
    for (value, weight) in height_field.iter_mut().zip(weights) {
        let height = if weight > 0.001 { (*value / weight).clamp(0.0, 1.0) } else { 0.5 };
        *value = if explicit_depth { height } else { height.sqrt() };
    }
    if calibrate_fabric { fabric_surface(w, h, &height_field) } else { project_surface(w, h, &height_field) }
}

/// Estimate fold relief at two scales and attenuate patches without a consistent
/// orientation. Removing the broad illumination component keeps a light gradient
/// from bending the artwork across the whole photograph.
fn fabric_surface(w: usize, h: usize, luma: &[f32]) -> Image {
    let blur = |values: &[f32], sigma| photocraft_algo::matting::gaussian_blur(values, w, h, sigma);
    let medium = blur(luma, 6.0);
    let broad = blur(&medium, 15.0);
    let folds: Vec<_> = luma.iter().zip(&medium).zip(&broad).map(|((&fine, &medium), &broad)| 0.55 * (fine - medium) + 0.8 * (medium - broad)).collect();
    let mut xx = vec![0.0; folds.len()];
    let mut xy = vec![0.0; folds.len()];
    let mut yy = vec![0.0; folds.len()];
    for (i, _) in folds.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        let dx = folds[y * w + (x + 1).min(w - 1)] - folds[y * w + x.saturating_sub(1)];
        let dy = folds[(y + 1).min(h - 1) * w + x] - folds[y.saturating_sub(1) * w + x];
        xx[i] = dx * dx;
        xy[i] = dx * dy;
        yy[i] = dy * dy;
    }
    let xx = blur(&xx, 4.0);
    let xy = blur(&xy, 4.0);
    let yy = blur(&yy, 4.0);
    let height = blur(&folds, 1.5);
    let mut map = Image::new(Rect::new(0, 0, w as i32, h as i32), 3);
    let radius = (w.min(h) / 15).clamp(3, 12) as i32;
    let encode = |offset: f32| (128.0 + 240.0 * offset.clamp(-0.49, 0.49)) / 255.0;
    for (i, dst) in map.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = (i % w) as f32;
        let y = (i / w) as f32;
        let coherence = (xx[i] - yy[i]).hypot(2.0 * xy[i]) / (xx[i] + yy[i] + 0.000_03);
        // The major axis is normal to the local fold. Allow the direction to
        // change across the image so diagonal and curved folds steer the warp.
        let angle = 0.5 * (2.0 * xy[i]).atan2(xx[i] - yy[i]);
        let (ny, nx) = angle.sin_cos();
        let sample = |t: i32| {
            let u = (x + nx * t as f32).clamp(0.0, (w - 1) as f32);
            let v = (y + ny * t as f32).clamp(0.0, (h - 1) as f32);
            let (left, top) = (u as usize, v as usize);
            let right = (left + 1).min(w - 1);
            let bottom = (top + 1).min(h - 1);
            let row = |j| height[j * w + left] * (1.0 - u.fract()) + height[j * w + right] * u.fract();
            row(top) * (1.0 - v.fract()) + row(bottom) * v.fract()
        };
        let arc = |direction: i32| {
            (1..=radius)
                .map(|t| {
                    let slope = (sample(t * direction) - sample((t - 1) * direction)) * 20.0;
                    (1.0 + slope * slope).sqrt() - 1.0
                })
                .sum::<f32>()
                / radius as f32
        };
        // Transport along the surface, then project its tilt into the image.
        // Reversing the unsigned normal reverses both terms and leaves the vector intact.
        let tilt = (sample(radius / 2) - sample(-radius / 2)) * 3.2;
        let compression = (arc(-1) - arc(1)) * 1.4;
        let offset = 0.49 * (coherence * (tilt + compression) / 0.49).tanh();
        dst[0] = encode(nx * offset);
        dst[1] = encode(ny * offset);
    }
    map
}

pub(super) fn calibrate_image(doc: &super::Document, artwork: LayerId, params: &Value) -> Result<Value> {
    let base = params["__mockupBaseLayer"].as_u64().map(LayerId).and_then(|id| doc.layer(id)).ok_or_else(|| other("The mockup base layer is missing."))?;
    let canvas = doc.bounds();
    if u64::from(canvas.width()) * u64::from(canvas.height()) > MAX_SURFACE_PIXELS {
        return Err(other("The mockup preview supports up to 8 megapixels."));
    }
    let pixels = photocraft_compose::render_layer_in(doc, base, canvas);
    if pixels.rect != canvas || !pixels.px.iter().any(|p| p[3] > 0.0) {
        return Ok(params.clone());
    }
    let mut params = params.clone();
    params["__mockupFrame"] = frame_json(canvas);
    let bounds = doc.layer(artwork).and_then(|layer| layer.surface()).map(super::Surface::content_bounds).unwrap_or(canvas).intersect(&canvas);
    let seed = if bounds.is_empty() { canvas } else { bounds };
    let (_, segment) = surface_segment(&pixels, (seed.x0 + seed.width() as i32 / 2, seed.y0 + seed.height() as i32 / 2));
    params["__mockupSegmentMap"] = json!(segment);
    params["__mockupPerspective"] = json!(0);
    if params["__mockupDepthLayer"].is_number() {
        return Ok(params);
    }
    let map = fold_map(&pixels, false, true);
    params["__mockupDepthSource"] = json!("fabric");
    photocraft_io::smart_map::displace_embed_map(&params, &map).ok_or_else(|| other("Could not embed the mockup displacement map."))
}

/// A stored Fabric map belongs to its source layer, not to the artwork.
pub(crate) fn refresh_changed_calibration(before: &super::Document, doc: &mut super::Document) -> Result<()> {
    let canvas = doc.bounds();
    if u64::from(canvas.width()) * u64::from(canvas.height()) > MAX_SURFACE_PIXELS {
        return Ok(());
    }
    let mut dirty = Vec::new();
    for (_, _, layer) in doc.walk() {
        let LayerContent::Smart(sm) = &layer.content else { continue };
        for (index, filter) in sm.smart_filters.iter().enumerate() {
            let params = &filter.params;
            let fabric = params["__mockupMode"] == "fabric";
            if params["__mockupSurface"] != true || !fabric {
                continue;
            }
            let Some(base_id) = params["__mockupBaseLayer"].as_u64().map(LayerId) else { continue };
            let Some(base) = doc.layer(base_id).filter(|base| base.visible) else { continue };
            if before.layer(layer.id).is_some()
                && (before.bounds() != doc.bounds() || before.layer(base_id).is_none_or(|old| !crate::damage::layer_pixels_equal(old, base)))
            {
                dirty.push((layer.id, index));
            }
        }
    }
    for (id, index) in dirty {
        let params = &super::filters::smart(doc, id)?.smart_filters[index].params;
        let calibrated = calibrate_image(doc, id, params)?;
        super::filters::smart_mut(doc, id)?.smart_filters[index].params = calibrated;
        super::rendering::refresh_or_fail(doc, id)?;
    }
    Ok(())
}

fn project_surface(w: usize, h: usize, height_field: &[f32]) -> Image {
    let mut map = Image::new(Rect::new(0, 0, w as i32, h as i32), 3);
    let radius = (w.min(h) / 13).clamp(3, 14);
    // Orthographic surface projection: use the arc length of the estimated
    // height field along both grid axes to compress the artwork on steep slopes.
    let relief = w.min(h) as f32 * 0.32;
    let arc = |a: f32, b: f32| (1.0 + ((b - a) * relief).powi(2)).sqrt() - 1.0;
    let mut along_x = vec![0.0; w * h];
    let mut along_y = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x > 0 {
                along_x[i] = along_x[i - 1] + arc(height_field[i - 1], height_field[i]);
            }
            if y > 0 {
                along_y[i] = along_y[i - w] + arc(height_field[i - w], height_field[i]);
            }
        }
    }
    for (i, dst) in map.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = i % w;
        let y = i / w;
        let sample = |x: usize, y: usize| height_field[y * w + x];
        let dx = sample((x + radius).min(w - 1), y) - sample(x.saturating_sub(radius), y);
        let dy = sample(x, (y + radius).min(h - 1)) - sample(x, y.saturating_sub(radius));
        let encode = |slope: f32| (128.0 + 240.0 * slope).clamp(0.0, 255.0) / 255.0;
        let x_center = along_x[y * w + w / 2];
        let y_center = along_y[h / 2 * w + x];
        let x_wrap = (along_x[i] - x_center) / w as f32;
        let y_wrap = (along_y[i] - y_center) / h as f32;
        dst[0] = encode(dx * 0.45 + x_wrap * 9.0);
        dst[1] = encode(dy * 0.45 + y_wrap * 9.0);
    }
    map
}

pub(super) fn amount(params: &Value, key: &str, default: f32, max: f32) -> f32 {
    params[key].as_f64().filter(|v| v.is_finite()).map_or(default, |v| v.clamp(0.0, f64::from(max)) as f32) / 100.0
}

/// Only Convert to Mockup can create private calibration and input references.
pub(crate) fn validate_filter_edit(current: &Value, request: &Value, replace: bool) -> Result<()> {
    let mockup = current["__mockupSurface"] == true;
    if mockup && !request.is_object() {
        return Err(other("Mockup settings must be an object."));
    }
    let adjustable = [
        "__mockupMode",
        "__mockupDepth",
        "__mockupPerspective",
        "__mockupLighting",
        "__mockupTexture",
        "__mockupAccent",
        "__mockupNormals",
        "__mockupSegmentation",
        "__mockupColorMask",
        "__mockupMaskColor",
        "__mockupColorTolerance",
    ];
    let reserved =
        request.as_object().is_some_and(|params| params.keys().any(|key| key.starts_with("__mockup") && (!mockup || !adjustable.contains(&key.as_str()))));
    if reserved || (mockup && replace) {
        return Err(other("Mockup inputs and calibration can only be set by Convert to Mockup."));
    }
    if mockup && request["__mockupMode"] == "architecture" && !current["__mockupWall"].is_object() && !current["__mockupPlaneDepth"].is_object() {
        return Err(other("This mockup has no Architecture calibration."));
    }
    Ok(())
}

pub(super) fn check_render_extent(canvas: Rect) -> Result<()> {
    if crate::jobs::authorization_installed() && u64::from(canvas.width()) * u64::from(canvas.height()) > MAX_SURFACE_PIXELS {
        return Err(other("Automation can render mockups on canvases up to 8 megapixels."));
    }
    Ok(())
}

fn frame_json(rect: Rect) -> Value {
    json!([rect.x0, rect.y0, rect.x1, rect.y1])
}

pub(crate) fn sampling_frame(params: &Value, fallback: Rect) -> Rect {
    let parse = || {
        let coords = params["__mockupFrame"].as_array()?;
        let [x0, y0, x1, y1] = coords.as_slice() else { return None };
        let int = |v: &Value| i32::try_from(v.as_i64()?).ok();
        Some(Rect::new(int(x0)?, int(y0)?, int(x1)?, int(y1)?))
    };
    parse().filter(|r| !r.is_empty()).unwrap_or(fallback)
}

pub(crate) fn offset_calibration(layer: &mut super::Layer, canvas: Rect, dx: i32, dy: i32) {
    let LayerContent::Smart(sm) = &mut layer.content else { return };
    for f in sm.smart_filters.iter_mut().filter(|f| f.params["__mockupSurface"] == true) {
        let p = &mut f.params;
        let rect = sampling_frame(p, canvas);
        p["__mockupFrame"] = frame_json(rect.translate(dx, dy));
        let shift = |v: &mut Value, delta| {
            if let Some(n) = v.as_f64() {
                *v = json!(n + f64::from(delta));
            }
        };
        shift(&mut p["__mockupWallReferenceX"], dx);
        if p["__mockupWall"].is_object() {
            let wall = &mut p["__mockupWall"];
            shift(&mut wall["x"], dx);
            shift(&mut wall["y"], dy);
            if let Some(base) = wall["base"].as_array_mut()
                && let [a, b, c] = base.as_mut_slice()
                && let (Some(a), Some(b), Some(intercept)) = (a.as_f64(), b.as_f64(), c.as_f64())
            {
                *c = json!(intercept - a * f64::from(dx) - b * f64::from(dy));
            }
        }
    }
}

pub(crate) fn scale_calibration(layer: &mut super::Layer, canvas: Rect, sx: f64, sy: f64) {
    let LayerContent::Smart(sm) = &mut layer.content else { return };
    for f in sm.smart_filters.iter_mut().filter(|f| f.params["__mockupSurface"] == true) {
        let p = &mut f.params;
        let rect = sampling_frame(p, canvas);
        let edge = |coord: i32, scale: f64| (f64::from(coord) * scale).round() as i32;
        p["__mockupFrame"] = frame_json(Rect::new(edge(rect.x0, sx), edge(rect.y0, sy), edge(rect.x1, sx), edge(rect.y1, sy)));
        let scale_number = |v: &mut Value, factor| {
            if let Some(n) = v.as_f64() {
                *v = json!(n * factor);
            }
        };
        scale_number(&mut p["horizontal"], sx);
        scale_number(&mut p["vertical"], sy);
        scale_number(&mut p["__mockupWallReferenceX"], sx);
        if p["__mockupWall"].is_object() {
            let wall = &mut p["__mockupWall"];
            scale_number(&mut wall["x"], sx);
            scale_number(&mut wall["y"], sy);
            if let Some(base) = wall["base"].as_array_mut()
                && let [a, b, c] = base.as_mut_slice()
                && let (Some(x), Some(y), Some(intercept)) = (a.as_f64(), b.as_f64(), c.as_f64())
            {
                let (x, y) = (x / sx, y / sy);
                let length = x.hypot(y);
                if length > 0.0 {
                    *a = json!(x / length);
                    *b = json!(y / length);
                    *c = json!(intercept / length);
                }
            }
        }
    }
}

pub(super) fn project_onto_plane(art: &super::Surface, canvas: Rect, params: &Value) -> Result<Option<super::Surface>> {
    perspective::warp(art, canvas, params)
}

fn luminance(p: &[f32; 4]) -> f32 {
    (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]).clamp(0.0, 1.0)
}

fn color_distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).take(3).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

const SEGMENT_SIDE: usize = 64;

/// Find the connected region of similar surface color under the original artwork
/// on a coarse grid so individual threads do not break the region apart.
fn surface_segment(base: &photocraft_compose::Buffer, seed: (i32, i32)) -> (String, Vec<u8>) {
    let n = SEGMENT_SIDE;
    let width = base.rect.width() as usize;
    let height = base.rect.height() as usize;
    let mut sums = vec![[0.0; 4]; n * n];
    for (i, p) in base.px.iter().enumerate() {
        let cell = (i / width * n / height) * n + (i % width) * n / width;
        for (sum, channel) in sums[cell][..3].iter_mut().zip(p) {
            *sum += channel * p[3];
        }
        sums[cell][3] += p[3];
    }
    for (i, p) in sums.iter_mut().enumerate() {
        // With a source smaller than the grid, sample the empty cells from
        // their nearest source pixel instead of creating gaps in the segment.
        if width < n || height < n {
            let x = ((2 * (i % n) + 1) * width / (2 * n)).min(width - 1);
            let y = ((2 * (i / n) + 1) * height / (2 * n)).min(height - 1);
            *p = base.px[y * width + x];
            continue;
        }
        let alpha = p[3];
        if alpha > 0.0 {
            for c in &mut p[..3] {
                *c /= alpha;
            }
        }
    }
    let sx = ((seed.0 - base.rect.x0).max(0) as usize * n / width).min(n - 1);
    let sy = ((seed.1 - base.rect.y0).max(0) as usize * n / height).min(n - 1);
    let start = sy * n + sx;
    let color = sums[start];
    let color_hex = crate::adjust_params::hex([color[0], color[1], color[2]]);
    let mut mask = vec![0; n * n];
    if color[3] <= 0.0 {
        mask.fill(255);
        return (color_hex, mask);
    }
    // Normalize out most brightness variation so highlights and shadows on
    // the same fabric do not create holes in its connected region.
    let chroma = |p: &[f32; 4]| {
        let scale = luminance(p) + 0.03;
        [p[0] / scale, p[1] / scale, p[2] / scale]
    };
    let seed_chroma = chroma(&color);
    let mut pending = vec![start];
    mask[start] = 255;
    while let Some(i) = pending.pop() {
        let x = i % n;
        let y = i / n;
        let neighbors = [(x > 0).then(|| i - 1), (x + 1 < n).then(|| i + 1), (y > 0).then(|| i - n), (y + 1 < n).then(|| i + n)];
        for j in neighbors.into_iter().flatten() {
            if mask[j] == 0 && sums[j][3] > 0.0 && color_distance(&chroma(&sums[j]), &seed_chroma) < 0.38 {
                mask[j] = 255;
                pending.push(j);
            }
        }
    }
    (color_hex, mask)
}

fn segment_coverage(mask: &[f32], canvas: Rect, x: i32, y: i32) -> f32 {
    let n = SEGMENT_SIDE;
    let index = |v: i32, start: i32, span: f32| ((v - start) as f32 * n as f32 / span - 0.5).clamp(0.0, (n - 1) as f32);
    let u = index(x, canvas.x0, canvas.width() as f32);
    let v = index(y, canvas.y0, canvas.height() as f32);
    let (a, b) = (u as usize, v as usize);
    let (c, d) = ((a + 1).min(n - 1), (b + 1).min(n - 1));
    let lerp = |a, b, t| a + (b - a) * t;
    lerp(lerp(mask[b * n + a], mask[b * n + c], u.fract()), lerp(mask[d * n + a], mask[d * n + c], u.fract()), v.fract())
}

/// Transfer illumination and weave at the artwork's current canvas position.
pub(super) fn shade(doc: &super::Document, art: &mut super::Surface, params: &Value, ctx: &super::JobCtx) -> Result<()> {
    let light = amount(params, "__mockupLighting", 75.0, 100.0);
    let texture = amount(params, "__mockupTexture", 65.0, 100.0);
    let accent = amount(params, "__mockupAccent", 0.0, 100.0);
    let normals = amount(params, "__mockupNormals", 0.0, 100.0);
    let segmentation = amount(params, "__mockupSegmentation", 0.0, 100.0);
    let color_mask = amount(params, "__mockupColorMask", 0.0, 100.0);
    let tolerance = amount(params, "__mockupColorTolerance", 25.0, 100.0).max(0.01);
    let key_color = params["__mockupMaskColor"].as_str().and_then(crate::commands::parse_hex);
    let segment: Option<Vec<f32>> = params["__mockupSegmentMap"].as_array().filter(|m| segmentation > 0.0 && m.len() == SEGMENT_SIDE * SEGMENT_SIDE).map(|m| {
        let coverage: Vec<_> = m.iter().map(|v| v.as_u64().unwrap_or(0).min(255) as f32 / 255.0).collect();
        photocraft_algo::matting::gaussian_blur(&coverage, SEGMENT_SIDE, SEGMENT_SIDE, 0.8)
    });
    let depth_layer = params["__mockupDepthLayer"].as_u64().and_then(|id| doc.layer(LayerId(id))).map(|layer| {
        let mut layer = layer.clone();
        layer.visible = true;
        layer
    });
    let Some(base) = params["__mockupBaseLayer"].as_u64().and_then(|id| doc.layer(LayerId(id))) else { return Ok(()) };
    let area = art.content_bounds().intersect(&doc.bounds());
    if area.is_empty()
        || (light == 0.0 && texture == 0.0 && accent == 0.0 && normals == 0.0 && segmentation == 0.0 && color_mask == 0.0)
        || art.format().mode != ColorMode::Rgb
    {
        return Ok(());
    }

    // Render in strips with a halo so large art stays bounded and the blur
    // has the same inputs on both sides of each strip boundary.
    const SIGMA: f32 = 4.0;
    let halo = if normals > 0.0 { 33 } else { 12 };
    let channels = art.channels();
    let frame = sampling_frame(params, doc.bounds());
    for y in (area.y0..area.y1).step_by(96) {
        ctx.check()?;
        let strip = Rect::new(area.x0, y, area.x1, (y + 96).min(area.y1));
        let sample = strip.inflate(halo).intersect(&doc.bounds());
        let background = photocraft_compose::render_layer_in(doc, base, sample);
        if background.rect != sample {
            continue;
        }
        let w = sample.width() as usize;
        let h = sample.height() as usize;
        let luma: Vec<f32> = background.px.iter().map(|p| if p[3] < 0.01 { 0.5 } else { luminance(p) }).collect();
        let soft = photocraft_algo::matting::gaussian_blur(&luma, w, h, SIGMA);
        let relief = (normals > 0.0).then(|| {
            let depth = depth_layer.as_ref().map(|layer| photocraft_compose::render_layer_in(doc, layer, sample));
            if let Some(depth) = depth.filter(|depth| depth.rect == sample) {
                let heights: Vec<_> = depth.px.iter().map(luminance).collect();
                photocraft_algo::matting::gaussian_blur(&heights, w, h, 8.0)
            } else {
                photocraft_algo::matting::gaussian_blur(&luma, w, h, 8.0)
            }
        });
        let mut pixels = art.read_region(strip);
        for (i, p) in pixels.chunks_exact_mut(channels).enumerate() {
            let px = strip.x0 + (i % strip.width() as usize) as i32;
            let py = strip.y0 + (i / strip.width() as usize) as i32;
            let x = (px - sample.x0) as usize;
            let y = (py - sample.y0) as usize;
            let j = y * w + x;
            let coverage = background.px[j][3].clamp(0.0, 1.0);
            let broad = (soft[j] / 0.5).clamp(0.08, 1.35);
            let fine = ((luma[j] + 0.08) / (soft[j] + 0.08)).clamp(0.2, 1.8);
            let mut gain = (1.0 + light * coverage * (broad - 1.0)) * (1.0 + texture * coverage * (fine - 1.0));
            gain *= 1.0 + accent * coverage * ((soft[j] - 0.5) * 1.5).clamp(-0.7, 0.7);
            // A dark print still reflects light from the folds and fibers.
            // Keep the reflection small and let the existing gain darken it.
            let mut reflection = light * soft[j] * 0.035 + texture * (luma[j] - soft[j]).max(0.0) * 0.18 + accent * (soft[j] - 0.12).max(0.0) * 0.10;
            if let Some(height) = &relief {
                let dx = 5.0 * (height[y * w + (x + 8).min(w - 1)] - height[y * w + x.saturating_sub(8)]);
                let dy = 5.0 * (height[(y + 8).min(h - 1) * w + x] - height[y.saturating_sub(8) * w + x]);
                let facing = (1.0 + 0.65 * dx + 0.40 * dy) / (1.0 + dx * dx + dy * dy).sqrt();
                gain *= 1.0 + normals * coverage * (facing.clamp(0.15, 1.75) - 1.0);
                reflection += normals * (facing - 1.0).clamp(0.0, 0.75) * soft[j] * 0.18;
            }
            for channel in &mut p[..3] {
                *channel = *channel * gain + (1.0 - channel.clamp(0.0, 1.0)) * coverage * reflection;
            }
            if channels == 4 {
                if let Some(segment) = &segment {
                    p[3] *= 1.0 - segmentation * (1.0 - segment_coverage(segment, frame, px, py));
                }
                if let Some(key) = key_color.filter(|_| color_mask > 0.0) {
                    let distance = color_distance(&background.px[j], &key);
                    let edge = ((distance - tolerance) / 0.12).clamp(0.0, 1.0);
                    p[3] *= 1.0 - color_mask * (1.0 - coverage * (1.0 - edge * edge * (3.0 - 2.0 * edge)));
                }
            }
        }
        art.write_region(strip, &pixels);
    }
    Ok(())
}
