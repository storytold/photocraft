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
            r##"{"width":1..300000=1920,"height":1..300000=1080 (pixel counts are rounded),"mode":"bitmap|rgb|gray|grayscale|cmyk|lab"="rgb","depth":8|16|32=8 (bitmap: 1, its only depth),"background":"white|black|backgroundColor|transparent|#rrggbb"="white" (bitmap: not transparent),"backgroundColor":[r,g,b]? (0..1; defaults to toolbox colour),"resolution":1..30000=72 (ppi),"name":str,"artboard":bool=false (one artboard over the canvas, its background the chosen one, holding an empty Layer 1; no Background layer),"profile":"working"|"none"|built-in id|path to an .icc file="working" (the colour profile it is tagged with; it must suit the mode; none is Don't Color Manage, an untagged document),"unit":"px|in|cm|mm|pt|pica"? (display unit of the Recent card only; default: the newest card's, else px),"resolutionUnit":"in|cm"? (display unit of the Recent card's resolution only; default: the newest card's, else in),"paper":[width,height]? (inches: the page the pixels were rounded from, shown exactly on the Recent card only)}"##,
            always,
            |s, p| {
                use crate::document_preset_cmds::{MAX_DIMENSION, MAX_RESOLUTION, background_color, color_mode, sample_type};
                crate::document_preset_cmds::validate_new_params(s, p)?;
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
                // Resolve the tag before building the Background so its fill can use the same profile.
                let spec = p.get("profile").and_then(Value::as_str).unwrap_or("working");
                let profile = match spec {
                    "working" | "none" => None,
                    // Before the new document is tagged, "document" resolves to the mode's built-in default.
                    "document" => Some(crate::color_cmds::working_profile(mode)),
                    _ => {
                        s.color().await_working(Some(spec), mode);
                        let prof = s.color().resolve(spec, None, Some(mode))?;
                        if prof.color_space != crate::color_cmds::mode_space(mode) {
                            return Err(EngineError::BadParams {
                                cmd: "file.new".into(),
                                msg: format!("profile `{}` is {:?}; the document is {:?}", prof.description, prof.color_space, mode),
                            });
                        }
                        Some(prof)
                    }
                };
                let mut doc = if p.get("artboard").and_then(Value::as_bool).unwrap_or(false) {
                    crate::artboard_cmds::new_artboard_document(name, Size::new(w, h), mode, depth, background)
                } else if let Some(mut c) = background {
                    // Only managed 8-bit gray backgrounds use the profile conversion (#28328).
                    // Black and white (at any alpha) already have their final levels and need no working files.
                    if mode == ColorMode::Grayscale && depth == SampleType::U8 && spec != "none" && !matches!(c.to_rgb(), [0.0, 0.0, 0.0] | [1.0, 1.0, 1.0]) {
                        let rgb = crate::color_cmds::export_working_profile(s, ColorMode::Rgb)?;
                        let gray = match &profile {
                            Some(profile) => profile.clone(),
                            None => crate::color_cmds::export_working_profile(s, mode)?,
                        };
                        let [r, g, b] = c.to_rgb();
                        let [r, g, b, a] = crate::color_cmds::swatch_to_gray_in_session(s, &rgb, &gray, [r, g, b, c.alpha])
                            .ok_or_else(|| EngineError::Other("Cannot convert the background colour to the gray profile".into()))?;
                        c = Color::rgba(r, g, b, a);
                    }
                    Document::with_background(name, Size::new(w, h), mode, depth, c)
                } else {
                    let mut d = Document::new(name, Size::new(w, h), mode, depth);
                    d.layers.push(Layer::raster("Layer 1", d.pixel_format()));
                    d
                };
                doc.resolution_dpi = res;
                doc.global_light = crate::prefs::normalize_global_light(s.prefs().global_light);
                if let Some(profile) = profile {
                    doc.icc_profile = Some(profile.to_bytes());
                }
                doc.metadata.xmp = Some(crate::file_cmds::starting_xmp(&doc).into());
                doc.content_credentials = crate::file_cmds::new_document_credentials(s);
                let recent = crate::document_preset_cmds::recent_settings(s, p, w, h)?;
                let i = s.add_document(doc, None);
                crate::document_preset_cmds::push_recent(s, recent);
                // A new document's first History state is "New"; opened files keep "Open" (#14029).
                if let Some(st) = s.active_mut() {
                    st.history.set_current_label("New");
                }
                Ok(json!({ "document": i }))
            }
        ),
    ]
}
