//! Keep object-relative Blur Gallery points on the same content through layer transforms.

use photocraft_algo::transform::Homography;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};

fn has_entry<T: serde::de::DeserializeOwned>(value: Option<&Value>) -> bool {
    value.and_then(Value::as_array).is_some_and(|list| list.iter().any(|item| serde_json::from_value::<T>(item.clone()).is_ok()))
}

fn normalize_entry<T: serde::de::DeserializeOwned + serde::Serialize>(value: &mut Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<T>(value.clone()) else { return false };
    if value.is_array() {
        let Ok(object) = serde_json::to_value(parsed) else { return false };
        *value = object;
    }
    true
}

fn uses_object_pins(layer: &Layer) -> bool {
    matches!(&layer.content, LayerContent::Smart(sm) if sm.smart_filters.iter().any(|f|
        super::is_blur_gallery(&f.command)
            && f.params.get(super::PIN_SPACE).and_then(Value::as_str) == Some(super::PIN_SPACE_OBJECT)))
}

fn descendants(layer: &Layer, ids: &mut Vec<LayerId>) {
    if uses_object_pins(layer) && !ids.contains(&layer.id) {
        ids.push(layer.id);
    }
    if let LayerContent::Group(group) = &layer.content {
        for child in &group.children {
            descendants(child, ids);
        }
    }
}

/// Capture unfiltered bounds before any layer changes. Filtered caches can extend past these bounds.
pub(crate) fn capture_blur_frames(doc: &Document, roots: &[LayerId]) -> Vec<(LayerId, Rect)> {
    let mut ids = Vec::new();
    for id in roots {
        if let Some(layer) = doc.layer(*id) {
            descendants(layer, &mut ids);
        }
    }
    ids.into_iter().filter_map(|id| super::object_bounds(doc, id).map(|bounds| (id, bounds))).collect()
}

fn point(h: &Homography, from: Rect, to: Rect, x: f64, y: f64) -> Option<[f64; 2]> {
    let px = f64::from(from.x0) + x * f64::from(from.width());
    let py = f64::from(from.y0) + y * f64::from(from.height());
    let w = h.w(px, py);
    if !w.is_finite() || w.abs() < 1e-12 {
        return None;
    }
    let (x, y) = h.apply(px, py);
    let mapped = [(x - f64::from(to.x0)) / f64::from(to.width()), (y - f64::from(to.y0)) / f64::from(to.height())];
    mapped.iter().all(|v| v.is_finite() && v.abs() <= f64::from(f32::MAX)).then_some(mapped)
}

fn pair(map: &mut Map<String, Value>, x_key: &str, y_key: &str, default: [f64; 2], h: &Homography, from: Rect, to: Rect) {
    let x = map.get(x_key).and_then(Value::as_f64).unwrap_or(default[0]);
    let y = map.get(y_key).and_then(Value::as_f64).unwrap_or(default[1]);
    if let Some([x, y]) = point(h, from, to, x, y) {
        map.insert(x_key.into(), json!(x));
        map.insert(y_key.into(), json!(y));
    }
}

fn params(command: &str, value: &mut Value, h: &Homography, from: Rect, to: Rect) {
    let Some(map) = value.as_object_mut() else { return };
    if command == "filter.blurGallery.tiltShift" {
        pair(map, "centerX", "centerY", [0.5, 0.5], h, from, to);
    } else if command == "filter.blurGallery.pathBlur" {
        if has_entry::<photocraft_algo::BlurPath>(map.get("paths")) {
            let Some(paths) = map.get_mut("paths").and_then(Value::as_array_mut) else { return };
            for path in paths {
                if !normalize_entry::<photocraft_algo::BlurPath>(path) {
                    continue;
                }
                let Some(path) = path.as_object_mut() else { continue };
                let points = path.entry("points").or_insert_with(|| json!([[0.2, 0.5], [0.8, 0.5]]));
                if let Some(points) = points.as_array_mut() {
                    for p in points {
                        let Some(values) = p.as_array() else { continue };
                        let Some((x, y)) = values.first().and_then(Value::as_f64).zip(values.get(1).and_then(Value::as_f64)) else { continue };
                        if let Some(mapped) = point(h, from, to, x, y) {
                            *p = json!(mapped);
                        }
                    }
                }
            }
        } else {
            pair(map, "startX", "startY", [0.2, 0.5], h, from, to);
            pair(map, "endX", "endY", [0.8, 0.5], h, from, to);
        }
    } else if match command {
        "filter.blurGallery.fieldBlur" => has_entry::<photocraft_algo::FieldPin>(map.get("pins")),
        "filter.blurGallery.irisBlur" => has_entry::<photocraft_algo::IrisPin>(map.get("pins")),
        "filter.blurGallery.spinBlur" => has_entry::<photocraft_algo::SpinPin>(map.get("pins")),
        _ => false,
    } {
        let Some(pins) = map.get_mut("pins").and_then(Value::as_array_mut) else { return };
        for pin in pins {
            let valid = match command {
                "filter.blurGallery.fieldBlur" => normalize_entry::<photocraft_algo::FieldPin>(pin),
                "filter.blurGallery.irisBlur" => normalize_entry::<photocraft_algo::IrisPin>(pin),
                "filter.blurGallery.spinBlur" => normalize_entry::<photocraft_algo::SpinPin>(pin),
                _ => false,
            };
            if !valid {
                continue;
            }
            if let Some(pin) = pin.as_object_mut() {
                pair(pin, "x", "y", [0.5, 0.5], h, from, to);
            }
        }
    } else {
        pair(map, "centerX", "centerY", [0.5, 0.5], h, from, to);
    }
}

/// Move only explicitly object-relative filters; records without a space remain canvas-relative.
pub(crate) fn transform_blur_frames(doc: &mut Document, frames: &[(LayerId, Rect)], h: &Homography) {
    for &(id, old_bounds) in frames {
        let Some(new_bounds) = super::object_bounds(doc, id) else { continue };
        let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|layer| &mut layer.content) else { continue };
        for filter in &mut sm.smart_filters {
            if super::is_blur_gallery(&filter.command) && filter.params.get(super::PIN_SPACE).and_then(Value::as_str) == Some(super::PIN_SPACE_OBJECT) {
                params(&filter.command, &mut filter.params, h, old_bounds, new_bounds);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pin_lists_remap_the_renderer_fallback() {
        let h = Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.005, 0.0, 1.0]);
        let from = Rect::new(0, 0, 100, 100);
        let to = Rect::new(0, 0, 67, 100);
        let mut field = json!({"pins": []});
        params("filter.blurGallery.fieldBlur", &mut field, &h, from, to);
        assert!((field["centerX"].as_f64().unwrap() - 40.0 / 67.0).abs() < 1e-9);
        assert!((field["centerY"].as_f64().unwrap() - 0.4).abs() < 1e-9);
        let mut path = json!({"paths": ["invalid"]});
        params("filter.blurGallery.pathBlur", &mut path, &h, from, to);
        assert!((path["startX"].as_f64().unwrap() - (20.0 / 1.1) / 67.0).abs() < 1e-9);
        assert!((path["endX"].as_f64().unwrap() - (80.0 / 1.4) / 67.0).abs() < 1e-9);
    }

    #[test]
    fn a_pin_at_the_projective_horizon_does_not_become_nonfinite() {
        let h = Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.01, 0.0, -0.5]);
        let mut p = json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 3.0}]});
        let before = p.clone();
        params("filter.blurGallery.fieldBlur", &mut p, &h, Rect::new(0, 0, 100, 100), Rect::new(0, 0, 100, 100));
        assert_eq!(p, before);
    }

    #[test]
    fn sequence_form_pins_and_paths_follow_a_flip() {
        let h = Homography([-1.0, 0.0, 100.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let bounds = Rect::new(0, 0, 100, 100);
        for command in ["filter.blurGallery.fieldBlur", "filter.blurGallery.irisBlur", "filter.blurGallery.spinBlur"] {
            let mut p = json!({"pins": [[0.25, 0.5]]});
            params(command, &mut p, &h, bounds, bounds);
            let x = match command {
                "filter.blurGallery.fieldBlur" => serde_json::from_value::<photocraft_algo::FieldPin>(p["pins"][0].clone()).unwrap().x,
                "filter.blurGallery.irisBlur" => serde_json::from_value::<photocraft_algo::IrisPin>(p["pins"][0].clone()).unwrap().x,
                _ => serde_json::from_value::<photocraft_algo::SpinPin>(p["pins"][0].clone()).unwrap().x,
            };
            assert!((x - 0.75).abs() < 1e-6, "{command}: {p}");
        }
        let mut p = json!({"paths": [[[[0.25, 0.5], [0.75, 0.5]], 20.0, 0.0]]});
        params("filter.blurGallery.pathBlur", &mut p, &h, bounds, bounds);
        let path: photocraft_algo::BlurPath = serde_json::from_value(p["paths"][0].clone()).unwrap();
        assert!((path.points[0][0] - 0.75).abs() < 1e-6);
        assert!((path.points[1][0] - 0.25).abs() < 1e-6);
    }
}
