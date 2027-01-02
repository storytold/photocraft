use photocraft_color::{ColorMode, SampleType};

use crate::cmd::{CommandSpec, NEW_LAYER_PATH, Value, adjust_mode, destructive_adjust, doc_mode, has_doc, is_mask_target, new_adjustment};

/// The adjustment layers and the Image › Adjustments commands, generated from one table.
pub fn specs() -> Vec<CommandSpec> {
    let mut v = Vec::new();
    // Adjustment layers + destructive adjustments, generated from one list.
    // Levels/Curves channel keys follow the document: red/green/blue (RGB), gray (Grayscale),
    // cyan/magenta/yellow/black (CMYK), lightness/a/b (Lab); see `adjust_params`.
    const ADJ: &[(&str, &str, &str)] = &[
        (
            "light",
            "Light…",
            r##"{"exposure":-5..5=0,"contrast":-100..100=0,"highlights":-100..100=0,"shadows":-100..100=0,"whites":-100..100=0,"blacks":-100..100=0} (exposure in stops; all but exposure, blacks and a negative whites follow the image below the layer; 8 and 16-bit RGB: in 32-bit RGB, Grayscale, CMYK and Lab a Brightness/Contrast layer with this contrast is made; an adjustment layer only, no Image > Adjustments command)"##,
        ),
        ("brightnessContrast", "Brightness/Contrast…", r##"{"brightness":-150..150=0,"contrast":-50..100=0,"legacy":bool=false}"##),
        (
            "grain",
            "Grain…",
            r##"{"amount":0..100=0,"size":0..100=25,"roughness":0..100=50,"seed":i32?} (monochrome film grain fixed to the document pixel grid, black and white untouched; amount = strength, size = canvas-relative clump size (0 = per-pixel grain), roughness = mix with finer grain)"##,
        ),
        (
            "levels",
            "Levels…",
            r##"{"inBlack":0..253=0,"gamma":0.01..9.99=1,"inWhite":2..255=255,"outBlack":0..255=0,"outWhite":0..255=255,"red":json,"green":json,"blue":json,"gray":json,"cyan":json,"magenta":json,"yellow":json,"black":json,"lightness":json,"a":json,"b":json,"eyedropper":json} (top level = composite; per channel {"inBlack","gamma","inWhite","outBlack","outWhite"} under red/green/blue, gray, cyan/magenta/yellow/black or lightness/a/b; eyedropper = the dialog's Set Black/Neutral Gray/White Point picker {"point":"black|gray|white","at":[x,y],"size":1..101=1,"zoom":f64? (the view zoom the averaged box follows, as in document.sampleColor)} or {"point",…,"color":[r,g,b] 0..1}: black/white set each channel's input black/white to the sample, gray each channel's gamma so the sample turns neutral at its luma; colour composites: RGB, CMYK (the cyan, magenta and yellow rows from the sampled inks; the black ink row stays, and a target without the cyan, magenta and yellow inks is refused), Grayscale (no gray) and Lab (no gray; the Lightness row from the stored Lightness, the a and b rows stay, and a target without Lightness is refused); Image adjustments targeting a mask, alpha or Quick Mask sample that gray plane in any document mode, applied over the given levels)"##,
        ),
        (
            "curves",
            "Curves…",
            r##"{"points":json,"red":json,"green":json,"blue":json,"gray":json,"cyan":json,"magenta":json,"yellow":json,"black":json,"lightness":json,"a":json,"b":json,"pencil":bool=false,"smooth":0..10=0,"eyedropper":json} (curves as [[in,out],…] in 0..255, 2..16 points, fractions truncated: points = composite; red/green/blue, gray, cyan/magenta/yellow/black or lightness/a/b per channel; pencil = drawn curves (Draw to modify the curve): each curve is 256 output levels in 0..255 (point curves given are drawn in, and turning pencil off fits points to the drawing); smooth = Smooth passes over the drawn curves; eyedropper = the dialog's Set Black/Neutral Gray/White Point picker {"point":"black|gray|white","at":[x,y],"size":1..101=1} or {"point",…,"color":[r,g,b] 0..1}, colour composites: RGB and Grayscale (no gray); Image adjustments targeting a mask, alpha or Quick Mask sample that gray plane in any document mode, applied over the given curves)"##,
        ),
        ("exposure", "Exposure…", r##"{"exposure":-20..20=0,"offset":-0.5..0.5=0,"gamma":0.01..9.99=1}"##),
        (
            "vibrance",
            "Vibrance…",
            r##"{"vibrance":-100..100=0,"saturation":-100..100=0,"temperature":-100..100=0,"tint":-100..100=0,"useLegacy":bool=false} (useLegacy: the older Vibrance and Saturation method; adjustment layers only, Image > Adjustments always uses it)"##,
        ),
        (
            "hueSaturation",
            "Hue/Saturation…",
            r##"{"hue":-180..180|0..360=0,"saturation":-100..100=0,"lightness":-100..100=0,"colorize":bool=false,"reds":json,"yellows":json,"greens":json,"cyans":json,"blues":json,"magentas":json,"masterValues":json,"colorizeValues":json} (hue shift -180..180; colorize uses absolute hue 0..360 and saturation 0..100; per range {"hue","saturation","lightness","range":[4 hue degrees]}; hue/saturation/lightness are the active set, masterValues and colorizeValues each {"hue","saturation","lightness"} keep both sets, and switching colorize shows the other set)"##,
        ),
        (
            "colorBalance",
            "Color Balance…",
            r##"{"shadows":json,"midtones":json,"highlights":json,"preserveLuminosity":bool=true} (each tone [cyan-red, magenta-green, yellow-blue] in -100..100; new layers default Preserve Luminosity to the last session choice, except when an Action or batch plays back, where it is checked)"##,
        ),
        (
            "blackWhite",
            "Black & White…",
            r##"{"reds":-200..300=40,"yellows":-200..300=60,"greens":-200..300=40,"cyans":-200..300=60,"blues":-200..300=20,"magentas":-200..300=80,"tint":bool=false,"tintColor":"#rrggbb"}"##,
        ),
        (
            "photoFilter",
            "Photo Filter…",
            r##"{"filter":"warming85|warmingLBA|warming81|cooling80|coolingLBB|cooling82|red|orange|yellow|green|cyan|blue|violet|magenta|sepia|deepRed|deepBlue|deepEmerald|deepYellow|underwater","color":"#rrggbb","density":0..100=25,"preserveLuminosity":bool=true}"##,
        ),
        (
            "channelMixer",
            "Channel Mixer…",
            r##"{"red":json,"green":json,"blue":json,"cyan":json,"magenta":json,"yellow":json,"black":json,"gray":json,"monochrome":bool=false} (per output channel [red %, green %, blue %, constant %] in -200..200; CMYK documents (or cyan/magenta/yellow/black keys): per ink output [cyan %, magenta %, yellow %, black %, constant %]; gray = the monochrome mix; monochrome is unsupported for CMYK outputs)"##,
        ),
        ("invert", "Invert", "{}"),
        ("posterize", "Posterize…", r##"{"levels":2..255=4}"##),
        ("threshold", "Threshold…", r##"{"level":1..255=128}"##),
        (
            "gradientMap",
            "Gradient Map…",
            r##"{"stops":json?,"source":{"stops":json,"midpoints":json?,"smoothness":0..1=0,"method":"classic|perceptual|linear|smooth"="classic"}?,"reverse":bool=false,"dither":bool=false} (1..64 stops [[location 0..1, "#rrggbb"], …]; one stop maps to a uniform color; unknown source methods use Classic; source:null keeps plain stops. Image > Adjustments uses the current foreground and background, Classic, Smoothness 100 when neither stops nor source is given.)"##,
        ),
        (
            "selectiveColor",
            "Selective Color…",
            r##"{"method":"relative|absolute"?="relative","relative":bool? (false = absolute; method wins when both are set),"colors":"reds|yellows|greens|cyans|blues|magentas|whites|neutrals|blacks"?="reds","cyan":-100..100?=0,"magenta":-100..100?=0,"yellow":-100..100?=0,"black":-100..100?=0,"reds":json?,"yellows":json?,"greens":json?,"cyans":json?,"blues":json?,"magentas":json?,"whites":json?,"neutrals":json?,"blacks":json?} (per-range [c,m,y,k] arrays)"##,
        ),
        (
            "colorLookup",
            "Color Lookup…",
            r##"{"lut":"none|warm|cool|tealOrange|bleachBypass|fadedFilm|dayForNight|monoContrast|crossProcess"="none","file":text,"dataOrder":"rgb|bgr"="rgb","tableOrder":"rgb|bgr"="bgr","interpolation":"trilinear|tetrahedral"="tetrahedral","dither":bool=true,"data":text,"dataEncoding":"text|base64"="text","fileName":text,"lutFormat":"auto|cube|3dl|look"="auto"} (file: LUT path; data: file text or encoded bytes; lutFormat overrides format detection, auto detects it; dataOrder/tableOrder: how a 3D .cube's lines and nodes are ordered, ignored for other files)"##,
        ),
        (
            "clarityDehaze",
            "Clarity and dehaze…",
            r##"{"clarity":-100..100=0,"dehaze":-100..100=0} (clarity: midtone local contrast, negative softens; dehaze: removes haze, negative adds it; an adjustment layer only, no Image > Adjustments command)"##,
        ),
    ];
    /// Kinds that exist only as an adjustment layer: Light (#6543), Clarity and Dehaze (#22746) reads the pixels
    /// around each pixel, which the tile-by-tile destructive path does not give it, and Filter › Noise
    /// adds grain to pixels.
    const LAYER_ONLY: &[&str] = &["light", "clarityDehaze", "grain"];
    /// Composed layer options (`path`, `opacity`, `name`, `mode`, `clipToPrevious`, `layerColor`) belong immediately
    /// after the adjustment's input object. Notes after that object (`(stops …)`) must not come first:
    /// the schema reader would treat the options as prose and reject `opacity` as unknown (#15255).
    fn with_new_layer_options(params: &'static str) -> &'static str {
        let composed = format!(
            r#" + {{{NEW_LAYER_PATH},"opacity":0..1=1,"name":str?=the adjustment's name + number,"mode":blend mode name="normal" (not Pass Through),"clipToPrevious":bool=false,"layerColor":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none"}}"#
        );
        Box::leak(insert_composed_params(params, &composed).into_boxed_str())
    }

    /// Place `composed` after the documented input objects and before any trailing notes.
    fn insert_composed_params(doc: &str, composed: &str) -> String {
        match crate::param_schema::Params::parse(doc) {
            Some(schema) if doc.ends_with(&schema.notes) => {
                format!("{}{}{}", &doc[..doc.len() - schema.notes.len()], composed, schema.notes)
            }
            _ => format!("{doc}{composed}"),
        }
    }

    for &(kind, label, params) in ADJ {
        let layer_id: &'static str = Box::leak(format!("layer.newAdjustmentLayer.{kind}").into_boxed_str());
        let image_id: &'static str = Box::leak(format!("image.adjustments.{kind}").into_boxed_str());
        v.push(CommandSpec {
            id: layer_id,
            label,
            menu: &["Layer", "New Adjustment Layer"],
            shortcut: None,
            params: with_new_layer_options(params),
            enabled: match kind {
                // These kinds are refused in Bitmap, Indexed Color and Multichannel (#28272). Duotone keeps today's
                // behaviour (not measured).
                "light" | "brightnessContrast" | "levels" | "curves" | "clarityDehaze" | "grain" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                "photoFilter" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Black & White is made in RGB only (#25553, #26584): greyed and refused in CMYK, Grayscale, Lab, Indexed
                // Color, Bitmap and Multichannel. Duotone keeps today's behaviour (not measured).
                "blackWhite" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Cmyk => Err("not available in CMYK mode".into()),
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Lab => Err("not available in Lab mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Color Balance needs colour channels: greyed in Grayscale, refused in Indexed, Bitmap and Multichannel (#25598).
                "colorBalance" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Vibrance is made in 8- and 16-bit RGB only (#26728): greyed and refused in 32-bit RGB, Grayscale, CMYK,
                // Lab, Indexed Color, Bitmap and Multichannel. Duotone keeps today's behaviour (not measured).
                "vibrance" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Rgb if s.active().is_some_and(|d| d.doc.depth == photocraft_color::SampleType::F32) => {
                            Err("not available in 32-bit documents".into())
                        }
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Cmyk => Err("not available in CMYK mode".into()),
                        ColorMode::Lab => Err("not available in Lab mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Channel Mixer is greyed and refused in Grayscale and Lab (#25590), Indexed Color, Bitmap and Multichannel (#28272).
                "channelMixer" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Lab => Err("not available in Lab mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Hue/Saturation is refused in Grayscale, Bitmap, Indexed and Multichannel (#25661). 32-bit Grayscale
                // keeps today's behaviour (not measured), as Image > Adjustments > Hue/Saturation does.
                "hueSaturation" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale if s.active().is_some_and(|d| d.doc.depth != photocraft_color::SampleType::F32) => {
                            Err("not available in Grayscale mode".into())
                        }
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                "selectiveColor" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Lab => Err("not available in Lab mode".into()),
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                "invert" => invert_layer_enabled,
                "threshold" => threshold_layer_enabled,
                // Posterize is refused in 32-bit Grayscale (#28271).
                "posterize" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale if s.active().is_some_and(|d| d.doc.depth == photocraft_color::SampleType::F32) => {
                            Err("not available in 32-bit Grayscale documents".into())
                        }
                        _ => Ok(()),
                    }
                },
                // Exposure is greyed and refused in CMYK, Lab, Bitmap and Indexed Color (#25639), and Multichannel (#28272).
                "exposure" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Cmyk => Err("not available in CMYK mode".into()),
                        ColorMode::Lab => Err("not available in Lab mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        _ => Ok(()),
                    }
                },
                // Color Lookup is greyed and refused in Grayscale, Indexed, Multichannel and Bitmap (#25615).
                "colorLookup" => |s| {
                    has_doc(s)?;
                    match doc_mode(s) {
                        ColorMode::Grayscale => Err("not available in Grayscale mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        _ => Ok(()),
                    }
                },
                "gradientMap" => |s| {
                    has_doc(s)?;
                    let depth = s.active().map(|d| d.doc.depth);
                    match doc_mode(s) {
                        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
                        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
                        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
                        ColorMode::Rgb if depth == Some(SampleType::F32) => Err("not available in 32-bit RGB documents".into()),
                        ColorMode::Grayscale if depth == Some(SampleType::F32) => Err("not available in 32-bit Grayscale documents".into()),
                        _ => Ok(()),
                    }
                },
                _ => has_doc,
            },
            run: |s, p| {
                let kind = p.get("__kind").and_then(Value::as_str).unwrap_or("invert").to_string();
                if kind == "invert" {
                    invert_layer_enabled(s).map_err(|why| crate::EngineError::Disabled("layer.newAdjustmentLayer.invert".into(), why))?;
                }
                let mut gradient_params = p.clone();
                if kind == "gradientMap"
                    && doc_mode(s) == photocraft_color::ColorMode::Rgb
                    && s.active().is_some_and(|st| st.doc.depth == photocraft_doc::SampleType::U8)
                    && !s.tools.mask_targeted
                {
                    crate::adjust_params::supply_gradient_map_source(&mut gradient_params, || {
                        crate::adjust_params::gradient_map_default_source(crate::adjust_params::gradient_map_swatches(&s.tools))
                    });
                }
                let p = &gradient_params;
                let filled;
                let p = if kind == "colorLookup" {
                    filled = lookup_defaults(p);
                    &filled
                } else {
                    p
                };
                let eyedropped = if matches!(kind.as_str(), "levels" | "curves") { crate::adjust_params::eyedropper_from_params(s, &kind, p)? } else { None };
                let mut adj = match eyedropped {
                    Some(adj) => adj,
                    None => {
                        if kind == "curves" {
                            crate::adjust_params::check_lab_curves_composite("layer.newAdjustmentLayer.curves", p, doc_mode(s))?;
                        }
                        crate::adjust_params::from_command_params(&kind, p, None, doc_mode(s))?
                    }
                };
                if let photocraft_doc::Adjustment::PhotoFilter { preserve_luminosity, .. } = &mut adj
                    && p.get("preserveLuminosity").is_none_or(Value::is_null)
                    && let Some(last) = s.edit_state.photo_filter_preserve_luminosity
                {
                    *preserve_luminosity = last;
                }
                let mut warnings = crate::adjust_params::warnings(&kind, p);
                let label = adj.layer_label().to_string();
                if let Some(st) = s.active() {
                    warnings.extend(crate::adjust_params::fit_light(&mut adj, st.doc.mode, st.doc.depth));
                }
                let result = new_adjustment(s, adj, &label, p, &format!("layer.newAdjustmentLayer.{kind}"))?;
                Ok(crate::adjust_params::with_warnings(result, warnings))
            },
            journal: true,
        });
        // Image › Adjustments has no destructive command for these.
        if LAYER_ONLY.contains(&kind) {
            continue;
        }
        let params: &'static str = if kind == "colorLookup" {
            Box::leak(insert_composed_params(params, r#" + {"tetrahedral":bool? (legacy override for interpolation)}"#).into_boxed_str())
        } else {
            params
        };
        v.push(CommandSpec {
            id: image_id,
            label,
            menu: &["Image", "Adjustments"],
            shortcut: match kind {
                "levels" => Some("Cmd+L"),
                "curves" => Some("Cmd+M"),
                "hueSaturation" => Some("Cmd+U"),
                "colorBalance" => Some("Cmd+B"),
                "invert" => Some("Cmd+I"),
                "blackWhite" => Some("Cmd+Alt+Shift+B"),
                _ => None,
            },
            params,
            // Brightness/Contrast also refuses a hidden pixel layer (#14359); Channel Mixer refuses
            // some modes, a hidden or fill layer and a layer mask (#14406); Color Lookup some
            // modes, a hidden pixel layer and a layer mask (#14429); Hue/Saturation some modes,
            // a hidden layer and a layer mask (#14749); Posterize a 32-bit document and a hidden
            // pixel layer (#25893).
            // Black & White also checks its resolved pixel target's mode and visibility (#14401).
            enabled: match kind {
                "blackWhite" => crate::adjust_cmds::black_white_enabled,
                "brightnessContrast" => crate::adjust_cmds::brightness_contrast_enabled,
                "channelMixer" => crate::adjust_cmds::channel_mixer_target_enabled,
                "exposure" => crate::adjust_cmds::exposure_enabled,
                "photoFilter" => crate::adjust_cmds::photo_filter_enabled,
                "posterize" => crate::adjust_cmds::posterize_enabled,
                "colorLookup" => crate::adjust_cmds::color_lookup_enabled,
                "hueSaturation" => crate::adjust_cmds::hue_saturation_target_enabled,
                // Selective Color works only in RGB and CMYK, on a visible pixel layer or a smart object (#26545).
                "selectiveColor" => crate::adjust_cmds::selective_color_enabled,
                "vibrance" => crate::adjust_cmds::vibrance_enabled,
                // Threshold is refused in 32-bit documents and on a hidden pixel layer (#26665).
                "threshold" => crate::adjust_cmds::threshold_enabled,
                _ => crate::adjust_cmds::has_adjustable,
            },
            run: |s, p| {
                let kind = p.get("__kind").and_then(Value::as_str).unwrap_or("invert").to_string();
                match kind.as_str() {
                    "blackWhite" => crate::adjust_cmds::black_white_refusal(s, p)?,
                    "brightnessContrast" => crate::adjust_cmds::brightness_contrast_empty_refusal(s, p)?,
                    "photoFilter" => crate::adjust_cmds::photo_filter_empty_refusal(s, p)?,
                    _ => {}
                }
                if kind == "posterize" {
                    crate::adjust_cmds::posterize_empty_refusal(s, p)?;
                }
                if kind == "channelMixer" {
                    crate::adjust_cmds::channel_mixer_refusal(s, p)?;
                }
                match kind.as_str() {
                    "hueSaturation" => crate::adjust_cmds::hue_saturation_refusal(s, p)?,
                    "selectiveColor" => crate::adjust_cmds::selective_color_refusal(s, p)?,
                    "threshold" => crate::adjust_cmds::threshold_refusal(s, p)?,
                    "vibrance" => crate::adjust_cmds::vibrance_empty_refusal(s, p)?,
                    _ => {}
                }
                let filled;
                let p = if kind == "colorLookup" {
                    filled = lookup_defaults(p);
                    &filled
                } else {
                    p
                };
                if matches!(kind.as_str(), "levels" | "curves") {
                    crate::channel_cmds::resolve_tone_target(s, false, p)?;
                }
                let eyedropped = if matches!(kind.as_str(), "levels" | "curves") { crate::adjust_params::destructive_eyedropper(s, &kind, p)? } else { None };
                // A smart filter re-runs its params, so it records what an eyedropper resolved
                // to, not the sample (#3127). The pick is a point curve read without smoothing,
                // so the recording drops `smooth` and `pencil` as the picker itself does.
                let recorded = eyedropped.as_ref().map(|adj| {
                    let mut q = p.clone();
                    if let (Value::Object(q), Value::Object(resolved)) = (&mut q, crate::adjust_params::to_params(adj)) {
                        q.remove("eyedropper");
                        q.remove("smooth");
                        q.remove("pencil");
                        q.extend(resolved);
                    }
                    q
                });
                let picked = eyedropped.is_some();
                let adj = match eyedropped {
                    Some(adj) => adj,
                    None => {
                        // A gray plane target keeps the neutral tone space even over params
                        // carrying RGB, Lab or CMYK records (#5335).
                        let tone = if is_mask_target(p) || crate::channel_cmds::is_channel_target(p) {
                            if matches!(kind.as_str(), "levels" | "curves") { crate::adjust_params::gray_tone_params(p) } else { p.clone() }
                        } else {
                            p.clone()
                        };
                        check_image_curves_lab(s, &kind, &tone, p)?;
                        crate::adjust_params::from_command_params(&kind, &tone, None, adjust_mode(s, p))?
                    }
                };
                // A smart filter replays its params with the rules for adjustments a file carries,
                // so it records the Levels or Curves the command read (whole levels, at most 16
                // points), not the raw params: otherwise the replay keeps points the command merged.
                // The curves it read are already smoothed, so `smooth` is not stored again.
                let recorded = recorded.or_else(|| {
                    matches!(kind.as_str(), "levels" | "curves").then(|| {
                        let mut q = p.clone();
                        if let (Value::Object(q), Value::Object(read)) = (&mut q, crate::adjust_params::to_params(&adj)) {
                            q.remove("smooth");
                            q.extend(read);
                        }
                        q
                    })
                });
                let adj = if matches!(kind.as_str(), "levels" | "curves")
                    && let Some(colors) = crate::color_channels::target(s, p)?
                {
                    if picked && doc_mode(s) == ColorMode::Lab {
                        // A Lab colour set reads its rows from named records (#25748): name the Lightness
                        // row the pick set, and keep the given combined record.
                        let tone = crate::adjust_params::lab_set_pick_params(s, &kind, p, &adj, colors)?;
                        let adj = crate::adjust_params::from_command_params(&kind, &tone, None, adjust_mode(s, p))?;
                        crate::color_channels::tone_adjustment(&kind, &tone, adj, doc_mode(s), colors)?
                    } else {
                        if picked && doc_mode(s) == ColorMode::Cmyk {
                            // The CMYK points write the cyan, magenta and yellow rows only (#25748).
                            crate::adjust_params::check_cmyk_pick_target(colors)?;
                        }
                        crate::color_channels::tone_adjustment(&kind, p, adj, doc_mode(s), colors)?
                    }
                } else {
                    adj
                };
                // Only an explicit, successful Color Balance operation changes the shared choice. Dialogs
                // send this checkbox even when all tones are neutral.
                let color_balance_choice = if kind == "colorBalance" { p.get("preserveLuminosity").and_then(Value::as_bool) } else { None };
                // A neutral Color Balance on a pixel layer leaves History and Redo alone.
                // Action playback and isolated targets keep their ordinary edit path.
                if matches!(&adj, photocraft_doc::Adjustment::ColorBalance { shadows, midtones, highlights, .. }
                    if [shadows, midtones, highlights].into_iter().flatten().all(|v| *v == 0.0))
                    && !crate::actions_cmds::history_policy_in_use(s)
                    && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
                    && crate::color_channels::target(s, p)?.is_none()
                {
                    let id = crate::cmd::layer_param(s, p)?;
                    let doc = &s.active().ok_or(crate::EngineError::NoDocument)?.doc;
                    crate::cmd::check_pixels_unlocked(doc, id)?;
                    if matches!(doc.layer(id).map(|layer| &layer.content), Some(photocraft_doc::LayerContent::Raster(_))) {
                        if let Some(choice) = color_balance_choice {
                            s.edit_state.color_balance_preserve_luminosity = Some(choice);
                        }
                        return Ok(Value::Null);
                    }
                }
                let adj = crate::adjust_params::image_adjustment(adj);
                // Color Lookup's refusals (#14429) come after params parsing, so a wrong-typed
                // param still reports BadParams first, and before any write - the smart filter
                // path included.
                if kind == "colorLookup" {
                    crate::adjust_cmds::color_lookup_refusal(s, p)?;
                }
                let warnings = crate::adjust_params::warnings(&kind, p);
                // A smart object records the adjustment as a smart filter (Photoshop), which
                // re-runs from the source instead of baking into a copy of the pixels.
                // The filter takes the layer name ("Color and vibrance"), while pixels keep "Vibrance".
                let label = adj.label().to_string();
                if crate::adjust_cmds::adjust_as_smart_filter(s, &kind, adj.layer_label(), recorded.as_ref().unwrap_or(p))? {
                    if let Some(choice) = color_balance_choice {
                        s.edit_state.color_balance_preserve_luminosity = Some(choice);
                    }
                    Ok(crate::adjust_params::with_warnings(Value::Null, warnings))
                } else {
                    // The destructive edit saves the choice when it lands.
                    destructive_adjust(s, &label, adj, p, warnings, color_balance_choice)
                }
            },
            journal: true,
        });
    }
    // RAW Develop as an adjustment layer (#1755): the RAW Develop Filter's settings, kept with the layer. It has no
    // Image › Adjustments twin; the destructive form is `filter.cameraRaw`.
    const RAW_DEVELOP: &str = r##"{"temperature":-100..100=0,"tint":-100..100=0,"exposure":-5..5=0,"contrast":-100..100=0,"highlights":-100..100=0,"shadows":-100..100=0,"whites":-100..100=0,"blacks":-100..100=0,"texture":-100..100=0,"clarity":-100..100=0,"dehaze":-100..100=0,"vibrance":-100..100=0,"saturation":-100..100=0,"curveHighlights":-100..100=0,"curveLights":-100..100=0,"curveDarks":-100..100=0,"curveShadows":-100..100=0,"curveSplits":[25,50,75],"pointCurve":[[in,out]],"pointCurveRed":[[in,out]],"pointCurveGreen":[[in,out]],"pointCurveBlue":[[in,out]],"hslHue":[8] -100..100,"hslSat":[8] -100..100,"hslLum":[8] -100..100,"gradeShadows":{"hue":deg,"sat":0..100,"lum":-100..100},"gradeMidtones":{},"gradeHighlights":{},"gradeGlobal":{},"gradeBlending":0..100=50,"gradeBalance":-100..100=0,"shadowTint":-100..100=0,"calibrationHue":[red,green,blue] -100..100,"calibrationSat":[red,green,blue] -100..100,"sharpenAmount":0..150=0,"sharpenRadius":0.5..3=1,"sharpenDetail":0..100=25,"sharpenMasking":0..100=0,"noiseLuminance":0..100=0,"noiseLuminanceDetail":0..100=50,"noiseColor":0..100=0,"noiseColorDetail":0..100=50,"grainAmount":0..100=0,"grainSize":0..100=25,"grainRoughness":0..100=50,"vignetteAmount":-100..100=0,"vignetteMidpoint":0..100=50,"vignetteRoundness":-100..100=0,"vignetteFeather":0..100=50,"vignetteHighlights":0..100=0,"vignetteStyle":"highlightPriority|colorPriority|paintOverlay"} (the RAW Develop Filter's settings; Dehaze, Shadows, Highlights, Whites, Blacks, Texture, Clarity, Sharpening and Noise Reduction are kept but not applied yet, and the result warns)"##;
    v.push(CommandSpec {
        id: "layer.newAdjustmentLayer.rawDevelop",
        label: "RAW Develop…",
        // In no menu until the RAW Develop window can edit the layer.
        menu: &[],
        shortcut: None,
        params: with_new_layer_options(RAW_DEVELOP),
        enabled: crate::lens_cmds::raw_mode,
        run: |s, p| {
            let adj = crate::adjust_params::from_command_params("rawDevelop", p, None, doc_mode(s))?;
            let warnings = crate::adjust_params::warnings("rawDevelop", p);
            let label = adj.layer_label().to_string();
            let result = new_adjustment(s, adj, &label, p, "layer.newAdjustmentLayer.rawDevelop")?;
            Ok(crate::adjust_params::with_warnings(result, warnings))
        },
        journal: true,
    });
    v
}

fn check_image_curves_lab(s: &crate::Session, kind: &str, tone: &Value, p: &Value) -> crate::Result<()> {
    if kind == "curves" && crate::color_channels::target(s, p)?.is_none() {
        crate::adjust_params::check_lab_curves_composite("image.adjustments.curves", tone, adjust_mode(s, p))?;
    }
    Ok(())
}

/// `p` with Color Lookup's defaults: tetrahedral interpolation and dither on, as the reference application applies
/// Image › Adjustments › Color Lookup (#14419) and makes a new Color Lookup layer (#18364). A call that gives
/// `interpolation` (or the `tetrahedral` flag) or `dither` keeps its value; a null counts as not given, as in
/// `lookup_from_params`. The defaults go into the params rather than into `lookup_from_params`, so `layer.setAdjustment`
/// edits and Color Lookup layers read from PSD files keep the interpolation and dither they hold, and a smart filter
/// records the values it ran with.
fn lookup_defaults(p: &Value) -> Value {
    let mut p = p.clone();
    if let Value::Object(map) = &mut p {
        let given = |map: &serde_json::Map<String, Value>, key: &str| map.get(key).is_some_and(|v| !v.is_null());
        if !given(map, "interpolation") && !given(map, "tetrahedral") {
            map.insert("interpolation".into(), Value::from("tetrahedral"));
        }
        if !given(map, "dither") {
            map.insert("dither".into(), Value::Bool(true));
        }
    }
    p
}

/// Invert layers are unavailable in 32-bit RGB and Grayscale (#28271) and in single-channel indexed, bitmap and multichannel documents.
fn invert_layer_enabled(s: &crate::Session) -> std::result::Result<(), String> {
    use photocraft_color::{ColorMode, SampleType};
    let doc = &s.active().ok_or("no document open")?.doc;
    if matches!(doc.mode, ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel)
        || (matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && doc.depth == SampleType::F32)
    {
        return Err("The command \"Make\" is not currently available.".into());
    }
    Ok(())
}

/// The Threshold layer is refused in 32-bit RGB and Grayscale (#28271), Bitmap, Indexed Color and Multichannel documents,
/// with the reference application's messages (#26656).
fn threshold_layer_enabled(s: &crate::Session) -> std::result::Result<(), String> {
    use photocraft_color::{ColorMode, SampleType};
    let doc = &s.active().ok_or("no document open")?.doc;
    if matches!(doc.mode, ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel) {
        return Err("The command \"Make\" is not currently available.".into());
    }
    if matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && doc.depth == SampleType::F32 {
        return Err("Could not complete the command because that content type is not supported for this color mode.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../threshold_layer_mode_refusal_tests.rs"]
mod threshold_layer_mode_refusal_tests;

#[cfg(test)]
#[path = "../../brightness_contrast_layer_bitmap_tests.rs"]
mod brightness_contrast_layer_bitmap_tests;

#[cfg(test)]
#[path = "../../curves_layer_bitmap_tests.rs"]
mod curves_layer_bitmap_tests;

#[cfg(test)]
#[path = "../../color_balance_layer_modes_tests.rs"]
mod color_balance_layer_modes_tests;

#[cfg(test)]
#[path = "../../channel_mixer_layer_modes_tests.rs"]
mod channel_mixer_layer_modes_tests;

#[cfg(test)]
#[path = "../../exposure_layer_mode_refusal_tests.rs"]
mod exposure_layer_mode_refusal_tests;

#[cfg(test)]
#[path = "../../color_lookup_layer_enabled_modes_tests.rs"]
mod color_lookup_layer_enabled_modes_tests;

#[cfg(test)]
#[path = "gradient_map_layer_modes_tests.rs"]
mod gradient_map_layer_modes_tests;

#[cfg(test)]
#[path = "../../black_white_layer_modes_tests.rs"]
mod black_white_layer_modes_tests;

#[cfg(test)]
#[path = "../../levels_layer_bitmap_tests.rs"]
mod levels_layer_bitmap_tests;

#[cfg(test)]
#[path = "../../vibrance_layer_mode_greying_tests.rs"]
mod vibrance_layer_mode_greying_tests;

#[cfg(test)]
#[path = "../../invert_layer_mode_refusal_tests.rs"]
mod invert_layer_mode_refusal_tests;

#[cfg(test)]
#[path = "../../adjustment_layers_no_layer_modes_tests.rs"]
mod adjustment_layers_no_layer_modes_tests;

#[cfg(test)]
#[path = "../../adjustment_layers_gray32_tests.rs"]
mod adjustment_layers_gray32_tests;

#[cfg(test)]
#[path = "../../adjust_cmds/vibrance_smart_filter_name_tests.rs"]
mod vibrance_smart_filter_name_tests;

#[cfg(test)]
#[path = "../../selective_color_layer_enabled_modes_tests.rs"]
mod selective_color_layer_enabled_modes_tests;
