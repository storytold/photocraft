use crate::cmd::{Color, ColorMode, CommandSpec, Document, EngineError, Layer, SampleType, Size, Value, always, json, parse_hex};
use crate::color_cmds::ColorExt;

/// File menu: New (new documents take their presets from the document preset store).
pub fn specs() -> Vec<CommandSpec> {
    vec![
        // File
        cmd!(
            "file.new",
            "New…",
            ["File"],
            Some("Cmd+N"),
            r##"{"width":1..300000=1920,"height":1..300000=1080 (pixel counts are rounded),"mode":"bitmap|rgb|gray|grayscale|cmyk|lab"="rgb","depth":8|16|32=8 (bitmap: 1, its only depth),"background":"white|black|backgroundColor|transparent|#rrggbb"="white" (bitmap: not transparent),"backgroundColor":[r,g,b]? (0..1; defaults to toolbox colour),"resolution":1..30000=72 (ppi),"name":str,"artboard":bool=false (one artboard over the canvas, its background the chosen one, holding an empty Layer 1; no Background layer),"profile":"working"|"none"|built-in id|path to an .icc file="working" (the colour profile it is tagged with; it must suit the mode; working leaves lab and bitmap untagged; none is Don't Color Manage, an untagged document)}"##,
            always,
            |s, p| {
                use crate::document_preset_cmds::{MAX_DIMENSION, MAX_RESOLUTION, background_color, color_mode, sample_type};
                crate::document_preset_cmds::check_new(s, p)?;
                // A size given as a float (`512.0`, as JSON from a UI field) is still that size (#254).
                let px = |k: &str, d: u32| match p.get(k) {
                    Some(v) => v
                        .as_u64()
                        .map(|n| n.clamp(1, MAX_DIMENSION as u64) as u32)
                        .or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.round().clamp(1.0, MAX_DIMENSION as f64) as u32))
                        .unwrap_or(d),
                    None => d,
                };
                let (w, h) = (px("width", 1920), px("height", 1080));
                let mode = color_mode(p.get("mode").and_then(Value::as_str).unwrap_or("rgb")).unwrap_or(ColorMode::Rgb);
                let spec = p.get("profile").and_then(Value::as_str).unwrap_or("working");
                // A 1-bit Bitmap document is stored as 8-bit gray, like a converted Bitmap image.
                let depth = sample_type(p.get("depth").and_then(Value::as_u64).unwrap_or(8)).filter(|_| mode != ColorMode::Bitmap).unwrap_or(SampleType::U8);
                let name = p.get("name").and_then(Value::as_str).unwrap_or("Untitled").to_string();
                let res = p.get("resolution").and_then(Value::as_f64).unwrap_or(72.0).clamp(1.0, MAX_RESOLUTION) as f32;
                // The background colour; `None` for Transparent.
                let background = match p.get("background").and_then(Value::as_str).unwrap_or("white") {
                    "backgroundColor" => {
                        let bgc = background_color(p, s.tools.background, "file.new")?;
                        Some(Color::rgba(bgc[0], bgc[1], bgc[2], 1.0))
                    }
                    "transparent" => None,
                    "black" => Some(Color::BLACK),
                    other => {
                        let c = parse_hex(other).unwrap_or([1.0; 4]);
                        Some(Color::rgba(c[0], c[1], c[2], c[3]))
                    }
                };
                // Capture the selected working space when the document opens (#8832), so a document without a
                // profile is an untagged one (#27810). It is resolved and checked before the document is built:
                // a CMYK background is separated through the profile the document will carry.
                let profile = if spec != "none" && (spec != "working" || crate::document_preset_cmds::captures_working(mode)) {
                    let probe = Document::new("", Size::new(1, 1), mode, SampleType::U8);
                    s.color().await_working(Some(spec), mode);
                    let prof = s.color().resolve(spec, Some(&probe), None)?;
                    if prof.color_space != crate::color_cmds::mode_space(mode) {
                        return Err(EngineError::BadParams {
                            cmd: "file.new".into(),
                            msg: format!("profile `{}` is {:?}; the document is {:?}", prof.description, prof.color_space, mode),
                        });
                    }
                    Some(prof.to_bytes())
                } else {
                    None
                };
                let artboard = p.get("artboard").and_then(Value::as_bool).unwrap_or(false);
                let make = move || {
                    if artboard {
                        crate::artboard_cmds::new_artboard_document(name, Size::new(w, h), mode, depth, background)
                    } else if let Some(c) = background {
                        Document::with_background(name, Size::new(w, h), mode, depth, c)
                    } else {
                        let mut d = Document::new(name, Size::new(w, h), mode, depth);
                        d.layers.push(Layer::raster("Layer 1", d.pixel_format()));
                        d
                    }
                };
                let mut doc = if mode == ColorMode::Cmyk {
                    let space = photocraft_color::convert::CmykSpace::for_profile(profile.as_ref());
                    photocraft_color::convert::with_cmyk_space(space.as_ref(), make)
                } else {
                    make()
                };
                doc.icc_profile = profile;
                doc.resolution_dpi = res;
                doc.global_light = crate::prefs::normalize_global_light(s.prefs().global_light);
                doc.metadata.xmp = Some(crate::file_cmds::starting_xmp(&doc).into());
                doc.content_credentials = crate::file_cmds::new_document_credentials(s);
                let i = s.add_document(doc, None);
                // A new document's first History state is "New"; opened files keep "Open" (#14029).
                if let Some(st) = s.active_mut() {
                    st.history.set_current_label("New");
                }
                Ok(json!({ "document": i }))
            }
        ),
    ]
}
