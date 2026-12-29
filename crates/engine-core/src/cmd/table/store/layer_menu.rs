use crate::cmd::{Color, ColorMode, CommandSpec, Fill, Layer, LayerContent, Value, color_param, json, layer_panel_option, mask_new_layer};
use crate::{EngineError, Session};
use photocraft_doc::{BlendMode, LabelColor};

/// As Solid Color, and unlike the Gradient tool, available in Multichannel (#27115).
fn gradient_fill_enabled(s: &Session) -> std::result::Result<(), String> {
    match s.active().ok_or("no document open")?.doc.mode {
        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
        _ => Ok(()),
    }
}

/// The New Layer step's values for the new fill layer (#26908), named and read as
/// `layer.newAdjustmentLayer.*` reads them. Without them the layer is as before: the numbered
/// name, Normal, 100 %, no colour tag, not clipped.
struct LayerProps {
    name: Option<String>,
    color: LabelColor,
    mode: BlendMode,
    opacity: f32,
    clip: bool,
}

impl LayerProps {
    fn read(p: &Value) -> crate::Result<Self> {
        let bad = |msg: String| EngineError::BadParams { cmd: "layer.newFillLayer.gradient".into(), msg };
        let given = |key: &str| p.get(key).filter(|v| !v.is_null());
        let name = match given("name") {
            None => None,
            Some(v) => Some(v.as_str().ok_or_else(|| bad("`name` must be a string".into()))?.to_string()),
        };
        let color = match given("layerColor") {
            None => LabelColor::None,
            Some(v) => v.as_str().and_then(LabelColor::from_id).ok_or_else(|| bad(format!("`layerColor` must be a layer color id, not {v}")))?,
        };
        let mode = match given("mode") {
            None => BlendMode::Normal,
            Some(v) => {
                let m = v.as_str().ok_or_else(|| bad("`mode` must be a blend mode name".into()))?;
                crate::commands::parse_blend(m).filter(|b| *b != BlendMode::PassThrough).ok_or_else(|| bad(format!("unknown layer blend mode `{m}`")))?
            }
        };
        let opacity = match given("opacity") {
            None => 1.0,
            Some(v) => v.as_f64().filter(|o| o.is_finite() && (0.0..=1.0).contains(o)).ok_or_else(|| bad("`opacity` must be a number in 0..1".into()))? as f32,
        };
        let clip = match given("clipToPrevious") {
            None => false,
            Some(v) => v.as_bool().ok_or_else(|| bad("`clipToPrevious` must be true or false".into()))?,
        };
        Ok(Self { name, color, mode, opacity, clip })
    }
}

/// Layer menu: the gradient fill layer.
pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "layer.newFillLayer.gradient",
        "Gradient…",
        ["Layer", "New Fill Layer"],
        None,
        r##"{"from":"#rrggbb"=foreground,"to":"#rrggbb"? (none, with no `stops` or `transparency` either: Foreground to Transparent),"angle":deg=90,"style":"linear|radial|angle|reflected|diamond","reverse":bool,"path":"work"|saved path name|{…path}? (the active path: becomes the vector mask; else the selection is the layer mask),"stops"?,"transparency"?,"midpoints"?,"scale"?,"offset"?,"dither"?,"align"?,"method"?,"smoothness"?,"name":str?=Gradient Fill + number,"layerColor":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":blend mode name="normal" (not Pass Through),"opacity":0..1=1,"clipToPrevious":bool=false (stops … smoothness as gradient.fill.set; name … clipToPrevious are the New Layer step's layer properties; stops replace from/to; with neither a method nor a smoothness the method is smooth, or classic when colours differ in alpha, lie outside 0..1 or change over less than 1/96 of the ramp)}"##,
        gradient_fill_enabled,
        |s, p| {
            gradient_fill_enabled(s).map_err(|why| EngineError::Disabled("layer.newFillLayer.gradient".into(), why))?;
            let a = color_param("layer.newFillLayer.gradient", p, "from", s.tools.foreground)?;
            // Without a `to` or `stops`, Photoshop's default Foreground to Transparent (#8708): the
            // `from` colour at both ends, fading out through the transparency stops.
            let to_transparent =
                p.get("to").is_none_or(Value::is_null) && p.get("stops").is_none_or(Value::is_null) && p.get("transparency").is_none_or(Value::is_null);
            let b = if to_transparent { a } else { color_param("layer.newFillLayer.gradient", p, "to", s.tools.background)? };
            let angle = crate::gradient_fill_cmds::angle_param("layer.newFillLayer.gradient", p, 90.0)?;
            let style = crate::layer_style::gradient_style(p.get("style").and_then(Value::as_str).unwrap_or("linear"));
            let reverse = p.get("reverse").and_then(Value::as_bool).unwrap_or(false);
            let default_mask = layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            let props = LayerProps::read(p)?;
            // The rest of a recorded Gradient Fill (a loaded action's Make) and its interpolation
            // (`method`, `smoothness`): applied as `gradient.fill.set` would, in the same step.
            let rest: serde_json::Map<String, Value> = ["stops", "transparency", "midpoints", "scale", "offset", "dither", "align", "method", "smoothness"]
                .iter()
                .filter_map(|k| p.get(*k).filter(|v| !v.is_null()).map(|v| ((*k).to_string(), v.clone())))
                .collect();
            let (fg, bg) = (s.tools.foreground, s.tools.background);
            let tones = crate::gradient_fill_cmds::DocTones::of(s);
            let id = s.edit("New Gradient Fill Layer", |doc, active| {
                let mut fill =
                    Fill::gradient(vec![(0.0, Color::rgba(a[0], a[1], a[2], a[3])), (1.0, Color::rgba(b[0], b[1], b[2], b[3]))], angle, 1.0, style, reverse);
                if to_transparent && let Fill::Gradient { opacity_stops, .. } = &mut fill {
                    *opacity_stops = vec![(0.0, 1.0), (1.0, 0.0)];
                }
                if !rest.is_empty() {
                    let l = Layer::new(String::new(), LayerContent::Fill(fill.clone()));
                    fill = crate::gradient_fill_cmds::apply_set(&l, &fill, doc.bounds(), &Value::Object(rest.clone()), fg, bg)?;
                }
                // A gradient with Smoothness or a method keeps its own stops, converted and baked again; without
                // either it gets the Smooth method, as one drawn with the Gradient tool does (#27124), unless
                // Smooth can't hold its colours.
                let fill = tones.fill(fill);
                let chosen = rest.contains_key("method") || rest.contains_key("smoothness");
                let fill = if chosen || !crate::gradient_fill_cmds::smooth_keeps_colours(&fill) {
                    crate::gradient_fill_cmds::fill_in_mode(fill, None, doc)
                } else {
                    crate::gradient_fill_cmds::default_method_in_mode(fill, doc)
                };
                let name = props.name.clone().unwrap_or_else(|| doc.next_numbered_layer_name("Gradient Fill"));
                let mut l = Layer::new(name, LayerContent::Fill(fill));
                l.opacity = props.opacity;
                l.blend = props.mode;
                l.label = props.color;
                mask_new_layer(doc, &mut l, p, "layer.newFillLayer.gradient", default_mask)?;
                let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::Auto);
                if props.clip {
                    crate::clip_group::settle(doc, &[id], &Default::default(), true);
                }
                *active = Some(id);
                Ok(id)
            })?;
            Ok(json!({ "layer": id.0 }))
        }
    )]
}

#[cfg(test)]
#[path = "../../gradient_fill_enabled_modes_tests.rs"]
mod gradient_fill_enabled_modes_tests;
