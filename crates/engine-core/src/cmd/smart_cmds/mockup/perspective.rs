//! Fit a local surface plane in inverse depth and project onto its tangent axes.
//! The fit is centered at the current artwork position, so crossing to another
//! plane changes its placement without changing the editable smart source.

use photocraft_algo::transform::Interp;
use photocraft_algo::transform::{Homography, warp_surface_clipped};

use super::{Rect, Result, Value, amount};
use crate::smart_cmds::Surface;

pub(super) fn warp(art: &Surface, clip: Rect, params: &Value) -> Result<Option<Surface>> {
    let canvas = super::sampling_frame(params, clip);
    let strength = f64::from(amount(params, "__mockupPerspective", 100.0, 100.0));
    let bounds = art.content_bounds();
    if params["__mockupMode"] == "fabric" || strength == 0.0 || bounds.is_empty() || canvas.is_empty() {
        return Ok(None);
    }
    if let Some(result) = calibrated_scene(art, bounds, canvas, clip, params, strength)? {
        return Ok(Some(result));
    }
    if let Some(quad) = calibrated_wall(bounds, params, strength) {
        return project_quad(art, bounds, clip, quad);
    }
    let map = &params["__mockupPlaneDepth"];
    let Some(w) = map["w"].as_u64().filter(|w| (8..=192).contains(w)).map(|w| w as usize) else { return Ok(None) };
    let Some(h) = map["h"].as_u64().filter(|h| (8..=192).contains(h)).map(|h| h as usize) else { return Ok(None) };
    let Some(depth) = map["depth"].as_array().filter(|v| v.len() == w * h) else { return Ok(None) };

    let bw = f64::from(bounds.width());
    let bh = f64::from(bounds.height());
    let (x, y) = (f64::from(bounds.x0) + bw * 0.5, f64::from(bounds.y0) + bh * 0.5);
    let cw = f64::from(canvas.width());
    let ch = f64::from(canvas.height());
    let scale = match (map["referenceDepth"].as_f64(), sample_depth(map, canvas, [x, y])) {
        (Some(reference), Some(current)) => ((0.35 + current) / (0.35 + reference.clamp(0.0, 1.0))).clamp(0.4, 2.0),
        _ => 1.0,
    };
    if let Some(guides) = Guides::read(&map["guides"])
        && let Some(joint) = guides.joint(canvas, bounds, w, h, depth)
    {
        return joint.warp(art, bounds, clip, strength, scale).map(Some);
    }
    let gx = (x - f64::from(canvas.x0)) / cw * w as f64;
    let gy = (y - f64::from(canvas.y0)) / ch * h as f64;
    if gx < 1.0 || gy < 1.0 || gx >= (w - 1) as f64 || gy >= (h - 1) as f64 {
        return Ok(None);
    }
    let u = (gx as usize).clamp(1, w - 2);
    let v = (gy as usize).clamp(1, h - 2);
    let z = |x: usize, y: usize| depth[y * w + x].as_u64().unwrap_or(0).min(255) as f64 / 255.0;
    let mut fit = None;
    for radius in [7, 4, 2] {
        let r = radius.min(u).min(v).min(w - 1 - u).min(h - 1 - v);
        if r < 2 {
            continue;
        }
        let mut sum = [0.0; 4];
        for j in v - r..=v + r {
            for i in u - r..=u + r {
                let (dx, dy) = (i as f64 - u as f64, j as f64 - v as f64);
                let d = z(i, j);
                sum[0] += d;
                sum[1] += d * dx;
                sum[2] += d * dy;
                sum[3] += dx * dx;
            }
        }
        let count = ((2 * r + 1) * (2 * r + 1)) as f64;
        let (mean, sx, sy) = (sum[0] / count, sum[1] / sum[3], sum[2] / sum[3]);
        let mut squared = 0.0;
        for j in v - r..=v + r {
            for i in u - r..=u + r {
                let predicted = mean + sx * (i as f64 - u as f64) + sy * (j as f64 - v as f64);
                squared += (z(i, j) - predicted).powi(2);
            }
        }
        let error = (squared / count).sqrt();
        let change = sx.hypot(sy) * r as f64;
        if change > 0.012 && error < 0.009 + change * 0.15 {
            fit = Some((mean, sx, sy));
            break;
        }
    }
    let Some((mean, sx, sy)) = fit else { return Ok(None) };
    let focal = cw.max(ch) * 0.86;
    let (rx, ry) = ((x - f64::from(canvas.x0) - cw * 0.5) / focal, (y - f64::from(canvas.y0) - ch * 0.5) / focal);
    let a = sx * w as f64 / cw * focal;
    let b = sy * h as f64 / ch * focal;
    let normal = normalized([a, b, 0.28 + mean - a * rx - b * ry]);
    let mut horizontal = if normal[1].abs() < 0.86 {
        normalized([normal[2], 0.0, -normal[0]])
    } else {
        normalized([1.0 - normal[0] * normal[0], -normal[0] * normal[1], -normal[0] * normal[2]])
    };
    if horizontal[0] - rx * horizontal[2] < 0.0 {
        horizontal = horizontal.map(|v| -v);
    }
    let mut vertical = normalized(cross(normal, horizontal));
    if vertical[1] - ry * vertical[2] < 0.0 {
        vertical = vertical.map(|v| -v);
    }
    let tangent = |axis: [f64; 3]| [axis[0] - rx * axis[2], axis[1] - ry * axis[2]];
    let mut along = tangent(horizontal);
    let mut down = tangent(vertical);
    if let Some(guides) = Guides::read(&map["guides"]) {
        let center = [(x - f64::from(canvas.x0)) / cw, (y - f64::from(canvas.y0)) / ch];
        let scale = [guides.w as f64 / cw, guides.h as f64 / ch];
        along = guides.align(center, scale, along);
        down = guides.align(center, scale, down);
    }
    let corners = [[0.0, 0.0], [bw, 0.0], [bw, bh], [0.0, bh]];
    let mut quad = [[0.0; 2]; 4];
    for (out, [px, py]) in quad.iter_mut().zip(corners) {
        let (dx, dy) = ((px - bw * 0.5) * scale / focal, (py - bh * 0.5) * scale / focal);
        let z = 1.0 + horizontal[2] * dx + vertical[2] * dy;
        if z < 0.4 {
            return Ok(None);
        }
        let ux = focal * (along[0] * dx + down[0] * dy) / z;
        let uy = focal * (along[1] * dx + down[1] * dy) / z;
        *out = [x + (px - bw * 0.5) * (1.0 - strength) + ux * strength, y + (py - bh * 0.5) * (1.0 - strength) + uy * strength];
    }
    project_quad(art, bounds, clip, quad)
}

fn project_quad(art: &Surface, bounds: Rect, canvas: Rect, quad: [[f64; 2]; 4]) -> Result<Option<Surface>> {
    if !photocraft_algo::transform::convex_quad_any_winding(&quad) {
        return Ok(None);
    }
    let Some(homography) = Homography::rect_to_quad([f64::from(bounds.x0), f64::from(bounds.y0), f64::from(bounds.x1), f64::from(bounds.y1)], quad) else {
        return Ok(None);
    };
    Ok(Some(
        warp_surface_clipped(art, bounds, &homography, Interp::Bilinear, canvas)
            .map_err(|e| super::other(format!("Could not project the mockup onto the surface: {e}")))?,
    ))
}

pub(super) fn sample_depth(map: &Value, canvas: Rect, point: [f64; 2]) -> Option<f64> {
    let w = map["w"].as_u64().filter(|v| (2..=192).contains(v))? as usize;
    let h = map["h"].as_u64().filter(|v| (2..=192).contains(v))? as usize;
    let values = map["depth"].as_array().filter(|a| a.len() == w * h)?;
    let coordinate =
        |p: f64, start: i32, pixels: u32, cells: usize| ((p - f64::from(start)) * cells as f64 / f64::from(pixels.max(1)) - 0.5).clamp(0.0, (cells - 1) as f64);
    let x = coordinate(point[0], canvas.x0, canvas.width(), w);
    let y = coordinate(point[1], canvas.y0, canvas.height(), h);
    let (a, b) = (x as usize, y as usize);
    let at = |i: usize, j: usize| values[w * j + i].as_u64().unwrap_or(0).min(255) as f64 / 255.0;
    let interpolate = |left: f64, right: f64, t: f64| left + (right - left) * t;
    let row = |j| interpolate(at(a, j), at((a + 1).min(w - 1), j), x.fract());
    Some(interpolate(row(b), row((b + 1).min(h - 1)), y.fract()))
}

fn normalized(v: [f64; 3]) -> [f64; 3] {
    let n = v[0].hypot(v[1]).hypot(v[2]).max(1e-8);
    v.map(|c| c / n)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Cache a bounded luminance image for measuring long, straight features near
/// the artwork. Short alternating texture edges receive little support.
pub(super) fn guide_image(base: &photocraft_compose::Buffer) -> Value {
    let width = base.rect.width() as usize;
    let height = base.rect.height() as usize;
    let step = width.max(height).div_ceil(384);
    let (w, h) = (width.div_ceil(step), height.div_ceil(step));
    let mut sum = vec![0.0; w * h];
    let mut weights = vec![0usize; w * h];
    let mut chroma = vec![0.0; w * h];
    for (i, p) in base.px.iter().enumerate() {
        let cell = (i / width / step) * w + (i % width) / step;
        sum[cell] += super::luminance(p);
        chroma[cell] += p[..3].iter().copied().fold(0.0, f32::max) - p[..3].iter().copied().fold(1.0, f32::min);
        weights[cell] += 1;
    }
    let gray: Vec<_> = sum.iter().zip(weights.iter().copied()).map(|(value, weight)| (255.0 * value / weight as f32).round() as u8).collect();
    let chroma: Vec<_> = chroma.iter().zip(weights).map(|(value, weight)| (255.0 * value / weight as f32).round() as u8).collect();
    serde_json::json!({"w": w, "h": h, "gray": gray, "chroma": chroma})
}

struct Guides<'a> {
    w: usize,
    h: usize,
    gray: &'a [Value],
    chroma: Option<&'a [Value]>,
}

impl<'a> Guides<'a> {
    fn read(value: &'a Value) -> Option<Self> {
        let dimension = |key| value.get(key)?.as_u64().filter(|n| (16..=384).contains(n)).map(|n| n as usize);
        let (w, h) = (dimension("w")?, dimension("h")?);
        let gray = value["gray"].as_array().filter(|g| g.len() == w * h)?;
        let chroma = value["chroma"].as_array().filter(|v| v.len() == w * h).map(Vec::as_slice);
        Some(Self { w, h, gray, chroma })
    }

    fn sample(&self, x: f64, y: f64) -> Option<f64> {
        if x < 0.0 || y < 0.0 || x >= (self.w - 1) as f64 || y >= (self.h - 1) as f64 {
            return None;
        }
        let (i, j) = (x as usize, y as usize);
        let a = y.fract();
        let b = x.fract();
        let at = |i: usize, j: usize| self.gray[j * self.w + i].as_u64().unwrap_or(0) as f64 / 255.0;
        let row = |j| at(i, j) * (1.0 - b) + at(i + 1, j) * b;
        Some(row(j) * (1.0 - a) + row(j + 1) * a)
    }

    /// Prefer a long material boundary with independent support from a
    /// change of slope in the model's inverse-depth map.
    fn joint(&self, canvas: Rect, art: Rect, dw: usize, dh: usize, depth: &[Value]) -> Option<Joint> {
        let color = self.chroma;
        let (sx, sy) = (self.w as f64 / f64::from(canvas.width()), self.h as f64 / f64::from(canvas.height()));
        let center_x = (f64::from(art.x0) + f64::from(art.width()) * 0.5 - f64::from(canvas.x0)) * sx;
        let center_y = (f64::from(art.y0) + f64::from(art.height()) * 0.5 - f64::from(canvas.y0)) * sy;
        let span = (f64::from(art.width()) * sx * 0.62).clamp(22.0, 94.0);
        let half_height = f64::from(art.height()) * sy * 0.5;
        let range = (half_height + 3.0).ceil().min(64.0) as i32;
        let chroma = |x: f64, y: f64| {
            (x >= 0.0 && x < self.w as f64 && y >= 0.0 && y < self.h as f64)
                .then(|| color.and_then(|grid| grid[y as usize * self.w + x as usize].as_u64()).unwrap_or(0) as f64 / 255.0)
        };
        let z = |x: f64, y: f64| {
            let i = (x * dw as f64 / self.w as f64).round() as usize;
            let j = (y * dh as f64 / self.h as f64).round() as usize;
            depth.get(j * dw + i).filter(|_| i < dw && j < dh).and_then(Value::as_u64).unwrap_or(0) as f64 / 255.0
        };
        let mut best = (0.0, 0.0, 0.0);
        for tilt in -14..=14 {
            let slope = f64::from(tilt) * 0.05;
            for delta in -range..=range {
                let seam = center_y + f64::from(delta);
                let mut color_support = 0.0;
                let mut depth_support = 0.0;
                let mut light_support = [0.0; 2];
                let mut light_depth = [0.0; 2];
                let mut light_votes = [0; 2];
                let mut votes = 0;
                for sample in -6..=6 {
                    let dx = f64::from(sample) * span / 6.0;
                    let x = center_x + dx;
                    let y = seam + slope * dx;
                    let Some(wall) = chroma(x, y - 5.0) else { continue };
                    let Some(floor) = chroma(x, y + 5.0) else { continue };
                    // Evaluate a wider neighborhood in the depth map so a
                    // shallow lighting edge on one plane has less influence.
                    let crease = (z(x, y - 9.0) + z(x, y + 9.0) - 2.0 * z(x, y)).abs();
                    if y <= 11.0 || y >= self.h as f64 - 11.0 {
                        continue;
                    }
                    let contrast = wall - floor;
                    if contrast.abs() > 0.09 {
                        let near = chroma(x, y - 1.0).unwrap_or(wall) - chroma(x, y + 1.0).unwrap_or(floor);
                        color_support += (contrast.abs() * 0.55 + (near * contrast.signum()).max(0.0) * 0.45).min(0.5);
                        depth_support += crease.min(0.16);
                        votes += 1;
                    }
                    if let (Some(above), Some(below), Some(near_above), Some(near_below)) =
                        (self.sample(x, y - 5.0), self.sample(x, y + 5.0), self.sample(x, y - 1.0), self.sample(x, y + 1.0))
                    {
                        let step = above - below;
                        let near = (near_above - near_below) * step.signum();
                        if step.abs() > 0.085 && near > 0.015 {
                            let polarity = usize::from(step > 0.0);
                            light_support[polarity] += (step.abs() * 0.55 + near * 0.45).min(0.5);
                            light_depth[polarity] += crease.min(0.16);
                            light_votes[polarity] += 1;
                        }
                    }
                }
                let color_score = if votes >= 9 && depth_support >= 0.045 { color_support * (0.65 + depth_support) } else { 0.0 };
                // A light-dark boundary can be a shadow. Require more depth
                // support here than for a change in material color.
                let light_score = (0..2)
                    .filter(|&i| light_votes[i] >= 9 && light_depth[i] >= 0.095)
                    .map(|i| light_support[i] * (0.5 + light_depth[i]) * 0.82)
                    .fold(0.0, f64::max);
                let score = color_score.max(light_score) / (1.0 + f64::from(delta.abs()) * 0.012);
                if score > best.0 {
                    best = (score, seam, slope);
                }
            }
        }
        let (score, seam, slope) = best;
        (score >= 1.05 && (seam - center_y).abs() <= half_height + 1.0).then(|| Joint {
            x: center_x / sx + f64::from(canvas.x0),
            y: seam / sy + f64::from(canvas.y0),
            slope: slope * sx / sy,
        })
    }

    /// Look for a long, continuous upper edge of the same plane. Require
    /// evidence in every part of the line to reject short mortar seams.
    fn wall_vanishing_x(&self, canvas: Rect, edge: &Joint, gradient: f64) -> Option<f64> {
        let w = self.w as f64;
        let h = self.h as f64;
        let sx = w / f64::from(canvas.width());
        let sy = h / f64::from(canvas.height());
        let anchor_x = (edge.x - f64::from(canvas.x0)) * sx;
        let anchor_y = (edge.y - f64::from(canvas.y0)) * sy;
        let lower_slope = edge.slope * sy / sx;

        let mut best = (0.0, 0.0);
        let y_start = (h * 0.10) as usize;
        let y_end = (anchor_y - h * 0.12).max(0.0) as usize;
        for angle in -70..=70 {
            let slope = f64::from(angle) * 0.01;
            if (slope - lower_slope).abs() < 0.05 {
                continue;
            }
            for center_y in y_start..y_end {
                let center_y = center_y as f64;
                let vanishing = anchor_x + (anchor_y - center_y) / (slope - lower_slope);
                let horizon = anchor_y + lower_slope * (vanishing - anchor_x);
                let in_range = if gradient > 0.0 { (-1.20 * w..0.32 * w).contains(&vanishing) } else { (0.68 * w..2.20 * w).contains(&vanishing) };
                if horizon >= anchor_y - h * 0.06 || horizon < -h * 0.35 {
                    continue;
                }
                if !in_range {
                    continue;
                }
                let mut responses = [0.0; 5];
                let mut counts = [0; 5];
                for index in 0..35 {
                    let x = w * (0.08 + 0.82 * index as f64 / 34.0);
                    let y = center_y + slope * (x - anchor_x);
                    if let (Some(below), Some(above)) = (self.sample(x, y + 2.0), self.sample(x, y - 2.0)) {
                        responses[index / 7] += (below - above).clamp(-0.35, 0.35);
                        counts[index / 7] += 1;
                    }
                }
                if counts.iter().any(|count| *count < 4) {
                    continue;
                }
                let sign = responses[2].signum();
                let score = responses.into_iter().zip(counts).map(|(value, count)| sign * value / f64::from(count)).fold(f64::INFINITY, f64::min);
                if score > best.0 {
                    best = (score, vanishing);
                }
            }
        }
        (best.0 >= 0.055).then(|| best.1 / sx + f64::from(canvas.x0))
    }

    fn align(&self, center: [f64; 2], scale: [f64; 2], tangent: [f64; 2]) -> [f64; 2] {
        let length = tangent[0].hypot(tangent[1]);
        if length < 0.08 {
            return tangent;
        }
        let center = [center[0] * self.w as f64, center[1] * self.h as f64];
        let direction = (tangent[1] * scale[1]).atan2(tangent[0] * scale[0]);
        let span = (self.w.min(self.h) as f64 * 0.075).clamp(10.0, 26.0);
        let mut best = (0.0, direction);
        let mut initial: f64 = 0.0;
        for offset in -10i32..=10 {
            let angle = direction + f64::from(offset) * 2.0_f64.to_radians();
            let (s, c) = angle.sin_cos();
            for normal_offset in (-12i32..=12).step_by(2) {
                let (x, y) = (center[0] - s * f64::from(normal_offset), center[1] + c * f64::from(normal_offset));
                let mut responses = [0.0; 3];
                for step in -9i32..=9 {
                    let t = f64::from(step) * span / 9.0;
                    let (x, y) = (x + c * t, y + s * t);
                    if let (Some(above), Some(below)) = (self.sample(x - s, y + c), self.sample(x + s, y - c)) {
                        responses[((step + 9) / 7) as usize] += (above - below).clamp(-0.2, 0.2);
                    }
                }
                // A line has contrast with consistent polarity along its length.
                // Repeated short diagonals in paving tend to cancel here.
                let continuity = responses.iter().map(|v| v * responses[1].signum()).fold(f64::INFINITY, f64::min).max(0.0);
                let score = continuity / (1.0 + f64::from(offset.abs()) * 0.035 + f64::from(normal_offset.abs()) * 0.018);
                if offset == 0 {
                    initial = initial.max(score);
                }
                if score > best.0 {
                    best = (score, angle);
                }
            }
        }
        if best.0 < 0.14 || best.0 < initial * 1.15 {
            return tangent;
        }
        let angle = direction + (best.1 - direction) * 0.82;
        let [x, y] = [angle.cos() / scale[0], angle.sin() / scale[1]];
        let norm = x.hypot(y);
        [x / norm * length, y / norm * length]
    }
}

/// Two affine projections hinged along one shared image line. Each output
/// pixel chooses exactly one face, and both faces sample the same source
/// coordinates on the edge.
struct Joint {
    x: f64,
    y: f64,
    slope: f64,
}

impl Joint {
    fn warp(&self, art: &Surface, bounds: Rect, canvas: Rect, strength: f64, distance_scale: f64) -> Result<Surface> {
        let slope = self.slope * strength;
        let mut result = Surface::new(art.format());
        let channels = art.channels();
        for (wall, factor) in [(true, 1.18), (false, 0.50)] {
            let width_scale = 1.0 + (distance_scale - 1.0) * strength;
            let scale = (1.0 + (factor - 1.0) * strength) * width_scale;
            let transform = Homography([
                width_scale,
                0.0,
                self.x * (1.0 - width_scale),
                slope * width_scale,
                scale,
                self.y * (1.0 - scale) - slope * width_scale * self.x,
                0.0,
                0.0,
                1.0,
            ]);
            let face = warp_surface_clipped(art, bounds, &transform, Interp::Bilinear, canvas)
                .map_err(|e| super::other(format!("Could not wrap the design across the edge: {e}")))?;
            let Some(rect) = photocraft_algo::transform::warp_output_bounds(bounds, &transform) else { continue };
            let rect = rect.intersect(&canvas);
            for y in (rect.y0..rect.y1).step_by(64) {
                let strip = Rect::new(rect.x0, y, rect.x1, (y + 64).min(rect.y1));
                let data = face.read_region(strip);
                let mut mixed = result.read_region(strip);
                let width = strip.width() as usize;
                for (i, (dst, src)) in mixed.chunks_exact_mut(channels).zip(data.chunks_exact(channels)).enumerate() {
                    let px = f64::from(strip.x0) + (i % width) as f64 + 0.5;
                    let py = f64::from(y) + (i / width) as f64 + 0.5;
                    let above = py < self.y + slope * (px - self.x);
                    if above == wall {
                        dst.copy_from_slice(src);
                    }
                }
                result.write_region(strip, &mixed);
            }
        }
        Ok(result)
    }
}

/// A pair of horizontal wall lines supplies one scene-wide vanishing point.
/// Lines and the optional wall-floor boundary use canvas pixel coordinates.
pub(super) fn calibrate(params: &Value) -> Result<Value> {
    let Some(guides) = params.get("wallGuides") else { return Ok(Value::Null) };
    let invalid = || super::other("Supply two nonparallel wall guides as [x1, y1, x2, y2].");
    let guides = guides.as_array().filter(|v| v.len() == 2).ok_or_else(invalid)?;
    let [a, b] = [line(&guides[0]).ok_or_else(invalid)?, line(&guides[1]).ok_or_else(invalid)?];
    let divisor = a[0] * b[1] - a[1] * b[0];
    if divisor.abs() < 1e-8 {
        return Err(invalid());
    }
    let x = (a[1] * b[2] - a[2] * b[1]) / divisor;
    let y = (a[2] * b[0] - a[0] * b[2]) / divisor;
    let base = params
        .get("wallBase")
        .map(|v| line(v).filter(|l| l[1].abs() > 0.1).ok_or_else(|| super::other("Supply the line between the wall and floor as [x1, y1, x2, y2].")))
        .transpose()?;
    Ok(serde_json::json!({"x":x,"y":y,"base":base}))
}

fn line(v: &Value) -> Option<[f64; 3]> {
    let v = v.as_array().filter(|a| a.len() == 4)?;
    let coord = |i: usize| v[i].as_f64().filter(|v| v.is_finite() && v.abs() < 1e7);
    let (x1, y1, x2, y2) = (coord(0)?, coord(1)?, coord(2)?, coord(3)?);
    let length = (x2 - x1).hypot(y2 - y1);
    (length > 1.0).then(|| [(y1 - y2) / length, (x2 - x1) / length, (x1 * y2 - x2 * y1) / length])
}

fn calibrated_wall(bounds: Rect, params: &Value, strength: f64) -> Option<[[f64; 2]; 4]> {
    let wall = &params["__mockupWall"];
    let (vx, vy) = (wall["x"].as_f64()?, wall["y"].as_f64()?);
    let w = f64::from(bounds.width());
    let h = f64::from(bounds.height());
    let (x, y) = (f64::from(bounds.x0) + w * 0.5, f64::from(bounds.y0) + h * 0.5);
    if let Some(base) = wall["base"].as_array().filter(|v| v.len() == 3) {
        let (a, b, c) = (base[0].as_f64()?, base[1].as_f64()?, base[2].as_f64()?);
        // Straddling the boundary uses the two-face projection.
        if f64::from(bounds.y1) >= (-(a * x + c) / b) {
            return None;
        }
    }
    let distance = x - vx;
    if distance.abs() < 1.0 {
        return None;
    }
    let reference = params["__mockupWallReferenceX"].as_f64().unwrap_or(x);
    let ratio = (distance.abs() / (reference - vx).abs().max(1.0)).clamp(0.35, 2.4);
    let mut quad = [[0.0; 2]; 4];
    for (out, [dx, dy]) in quad.iter_mut().zip([[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]]) {
        let divisor = 1.0 - dx * ratio / distance;
        if divisor < 0.2 {
            return None;
        }
        let px = vx + distance / divisor;
        let py = vy + (y - vy + dy * ratio) / divisor;
        *out = [(x + dx) * (1.0 - strength) + px * strength, (y + dy) * (1.0 - strength) + py * strength];
    }
    Some(quad)
}

/// A confidently detected junction provides the horizon cue for both faces.
pub(super) fn estimate_scene(map: &Value, canvas: Rect) -> Value {
    let candidate = || {
        let guides = Guides::read(&map["guides"])?;
        let w = map["w"].as_u64().filter(|w| (8..=192).contains(w))? as usize;
        let h = map["h"].as_u64().filter(|h| (8..=192).contains(h))? as usize;
        let depth = map["depth"].as_array().filter(|d| d.len() == w * h)?;
        let cw = canvas.width() as i32;
        let ch = canvas.height() as i32;
        let edge = [50, 35, 65].into_iter().find_map(|center| {
            let center = canvas.x0 + (cw * center / 100);
            let region = Rect::new(center - cw / 4, canvas.y0 + ch * 39 / 100, center + cw / 4, canvas.y1 - ch / 30);
            guides.joint(canvas, region, w, h, depth)
        })?;
        let reach = f64::from(cw) * 0.28;
        let left = sample_depth(map, canvas, [edge.x - reach, edge.y - edge.slope * reach])?;
        let right = sample_depth(map, canvas, [edge.x + reach, edge.y + edge.slope * reach])?;
        let gradient = (right - left) / (2.0 * reach);
        if (right - left).abs() < 0.055 {
            return None;
        }
        let depth_x = edge.x - (0.22 + 0.5 * (left + right)) / gradient;
        let x = guides.wall_vanishing_x(canvas, &edge, gradient).unwrap_or(depth_x);
        let y = edge.y + edge.slope * (x - edge.x);
        let base = [edge.slope, -1.0, edge.y - edge.slope * edge.x];
        Some(serde_json::json!({"x":x,"y":y,"base":base}))
    };
    candidate().unwrap_or(Value::Null)
}

/// Both planes use the same projective transform along their common edge.
/// The floor's perpendicular axis converges to the orthogonal vanishing
/// point implied by the camera center and the wall's vanishing point.
fn calibrated_scene(art: &Surface, bounds: Rect, canvas: Rect, clip: Rect, params: &Value, strength: f64) -> Result<Option<Surface>> {
    let wall = &params["__mockupWall"];
    let Some(vx) = wall["x"].as_f64() else { return Ok(None) };
    let Some(base) = wall["base"].as_array().filter(|v| v.len() == 3) else { return Ok(None) };
    let [a, b, c] = [base[0].as_f64().unwrap_or(0.0), base[1].as_f64().unwrap_or(0.0), base[2].as_f64().unwrap_or(0.0)];
    if b.abs() < 0.1 {
        return Ok(None);
    }
    let slope = -a / b;
    let x = f64::from(bounds.x0) + f64::from(bounds.width()) * 0.5;
    let y = -(a * x + c) / b;
    let vx_delta = x - vx;
    let cw = f64::from(canvas.width());
    let ch = f64::from(canvas.height());
    let (cx, cy) = (f64::from(canvas.x0) + cw * 0.5, f64::from(canvas.y0) + ch * 0.5);
    if vx_delta.abs() < 1.0 || (vx - cx).abs() < cw * 0.03 {
        return Ok(None);
    }
    let vy = -(a * vx + c) / b;
    let focal = cw.max(ch) * 0.86;
    let floor_x = cx - (focal * focal + (vy - cy).powi(2)) / (vx - cx);
    let floor_dir = [x - floor_x, y - vy];
    let length = floor_dir[0].hypot(floor_dir[1]);
    if length < 1.0 || floor_dir[1] < 1.0 {
        return Ok(None);
    }
    let ref_x = params["__mockupWallReferenceX"].as_f64().unwrap_or(x);
    let scale = (vx_delta.abs() / (ref_x - vx).abs().max(1.0)).clamp(0.35, 2.4);
    let horizontal = 1.0 + strength * (scale - 1.0);
    let project = |floor: bool| {
        let kx = -horizontal * strength / vx_delta;
        let (ux, uy, ky) = if floor {
            let k = horizontal * strength / length;
            (k * floor_dir[0], (1.0 - strength) * horizontal + k * floor_dir[1], -k)
        } else {
            (0.0, horizontal, 0.0)
        };
        Homography([horizontal + x * kx, ux + x * ky, x, slope * horizontal * strength + y * kx, uy + y * ky, y, kx, ky, 1.0])
            .mul(&Homography([1.0, 0.0, -x, 0.0, 1.0, -y, 0.0, 0.0, 1.0]))
    };
    let edge_y = |px: f64| y + slope * strength * (px - x);
    let top = edge_y(f64::from(bounds.x0)).min(edge_y(f64::from(bounds.x1)));
    let bottom = edge_y(f64::from(bounds.x0)).max(edge_y(f64::from(bounds.x1)));
    let faces = [(false, f64::from(bounds.y0) < bottom), (true, f64::from(bounds.y1) >= top)];
    let mut result = Surface::new(art.format());
    let channels = art.channels();
    for (floor, active) in faces {
        if !active {
            continue;
        }
        let transform = project(floor);
        let Some(rect) = photocraft_algo::transform::warp_output_bounds(bounds, &transform) else { return Ok(None) };
        let rect = rect.intersect(&clip);
        if rect.is_empty() {
            continue;
        }
        let face = warp_surface_clipped(art, bounds, &transform, Interp::Bilinear, clip)
            .map_err(|e| super::other(format!("Could not project the calibrated scene: {e}")))?;
        for row in (rect.y0..rect.y1).step_by(64) {
            let strip = Rect::new(rect.x0, row, rect.x1, (row + 64).min(rect.y1));
            let data = face.read_region(strip);
            let mut mixed = result.read_region(strip);
            let width = strip.width() as usize;
            for (i, (dst, src)) in mixed.chunks_exact_mut(channels).zip(data.chunks_exact(channels)).enumerate() {
                let px = f64::from(strip.x0) + (i % width) as f64 + 0.5;
                let py = f64::from(row) + (i / width) as f64 + 0.5;
                if (py >= edge_y(px)) == floor {
                    dst.copy_from_slice(src);
                }
            }
            result.write_region(strip, &mixed);
        }
    }
    Ok(Some(result))
}
