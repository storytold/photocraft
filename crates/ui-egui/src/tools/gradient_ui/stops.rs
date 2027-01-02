//! The one conversion between the document's gradient (`Fill::Gradient`, `GradientPreset`) and the framework's
//! (`GradientStops`, `GradientFill`).
//!
//! Colour stops are sorted by location on both sides, so a `StopColor::index` is the engine's sorted index. A stop's
//! `tag` is its place in that sorted list plus one (0 for a stop the editor added), which lets `apply` give an
//! unchanged stop its document `Color` back: CMYK and Lab stops stay in their model. A preset stop's tag is 1 for the
//! live foreground colour and 2 for the background.

use craft::behavior::kurbo::Vec2;
use craft::color_ui::ui::gradient::{ColorStop, GradientStops, OpacityStop};
use craft::draw::ui::gradient::{GradientFill, GradientStyle};
use craft::theme::Srgba;
use photocraft_compose::gradient_fill as gf;
use photocraft_doc::{Color, Fill, GradientStyle as DocStyle};
use photocraft_engine::gradient_fill_cmds as cmds;
use photocraft_engine::presets::gradients::{GradientPreset, StopColor};
use serde_json::{Value, json};

/// The tag of a preset stop that follows the foreground colour.
pub(crate) const FOREGROUND: u64 = u64::MAX - 1;
/// The tag of a preset stop that follows the background colour.
pub(crate) const BACKGROUND: u64 = u64::MAX;

/// The `gradient.presets.stop` word of a live stop's tag: `"foreground"` or `"background"`; `None` for another tag.
pub(crate) fn live_word(tag: u64) -> Option<&'static str> {
    match tag {
        FOREGROUND => Some("foreground"),
        BACKGROUND => Some("background"),
        _ => None,
    }
}

/// The tag of the `gradient.presets.stop` word `word`, and whether it is the foreground; `None` for another colour.
pub(crate) fn live_tag(word: &str) -> Option<(u64, bool)> {
    match word {
        "foreground" => Some((FOREGROUND, true)),
        "background" => Some((BACKGROUND, false)),
        _ => None,
    }
}

/// `stops` with each live stop in the colour it follows now, `fg` or `bg`.
pub(crate) fn recolour_live(stops: &GradientStops, fg: [f32; 4], bg: [f32; 4]) -> GradientStops {
    let mut out = stops.clone();
    for s in &mut out.color {
        match s.tag {
            FOREGROUND => s.color = Srgba::rgb(fg[0], fg[1], fg[2]),
            BACKGROUND => s.color = Srgba::rgb(bg[0], bg[1], bg[2]),
            _ => {}
        }
    }
    out
}
/// How close two channels are for a stop to count as unchanged.
const SAME: f32 = 1e-6;

fn style_of(style: DocStyle) -> GradientStyle {
    match style {
        DocStyle::Linear | DocStyle::ShapeBurst => GradientStyle::Linear,
        DocStyle::Radial => GradientStyle::Radial,
        DocStyle::Angle => GradientStyle::Angle,
        DocStyle::Reflected => GradientStyle::Reflected,
        DocStyle::Diamond => GradientStyle::Diamond,
    }
}

fn doc_style(style: GradientStyle) -> DocStyle {
    match style {
        GradientStyle::Radial => DocStyle::Radial,
        GradientStyle::Angle => DocStyle::Angle,
        GradientStyle::Reflected => DocStyle::Reflected,
        GradientStyle::Diamond => DocStyle::Diamond,
        _ => DocStyle::Linear,
    }
}

/// The style the tool options name (`"linear"`, `"radial"`, …); linear for a name it doesn't know.
pub(crate) fn style_named(name: &str) -> GradientStyle {
    match name.to_ascii_lowercase().as_str() {
        "radial" => GradientStyle::Radial,
        "angle" => GradientStyle::Angle,
        "reflected" => GradientStyle::Reflected,
        "diamond" => GradientStyle::Diamond,
        _ => GradientStyle::Linear,
    }
}

/// The name the tool options and the gradient commands give `style`; the inverse of [`style_named`].
pub(crate) fn style_name(style: GradientStyle) -> &'static str {
    cmds::style_name(doc_style(style))
}

fn sorted<T: Copy>(list: &[(f32, T)]) -> Vec<(f32, T)> {
    let mut list = list.to_vec();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    list
}

fn srgba(color: &Color) -> Srgba {
    let [r, g, b] = color.to_rgb();
    Srgba::new(r, g, b, color.alpha)
}

fn is_opaque(opacity: &[(f32, f32)]) -> bool {
    opacity.iter().all(|(_, a)| (a - 1.0).abs() < SAME)
}

/// The framework's stops of the gradient fill `fill`; empty stops for any other fill. A fill that keeps Photoshop's own
/// gradient shows its stops, not the dense ones baked from them (#13557).
pub(crate) fn of_fill(fill: &Fill) -> GradientStops {
    let view = cmds::source_view(fill);
    let Fill::Gradient { stops, opacity_stops, midpoints, .. } = &view else { return GradientStops::default() };
    let color = sorted(stops)
        .iter()
        .enumerate()
        .map(|(i, (t, c))| ColorStop::new(*t, srgba(c)).with_midpoint(midpoints.get(i).copied().unwrap_or(0.5)).with_tag(i as u64 + 1))
        .collect();
    let opacity = sorted(opacity_stops).iter().enumerate().map(|(i, (t, a))| OpacityStop::new(*t, *a).with_tag(i as u64 + 1)).collect();
    GradientStops::with_opacity(color, opacity)
}

/// The framework's stops of the tool gradient `preset`, its foreground and background stops resolved to `fg` and `bg`
/// and tagged so they stay live.
pub(crate) fn of_preset(preset: &GradientPreset, fg: [f32; 4], bg: [f32; 4]) -> GradientStops {
    let color = sorted(&preset.stops)
        .iter()
        .map(|(t, c)| match c {
            StopColor::Foreground => ColorStop::new(*t, Srgba::rgb(fg[0], fg[1], fg[2])).with_tag(FOREGROUND),
            StopColor::Background => ColorStop::new(*t, Srgba::rgb(bg[0], bg[1], bg[2])).with_tag(BACKGROUND),
            StopColor::Rgb(rgb) => ColorStop::new(*t, Srgba::rgb(rgb[0], rgb[1], rgb[2])),
        })
        .collect();
    let opacity = if is_opaque(&preset.opacity) { Vec::new() } else { sorted(&preset.opacity).iter().map(|(t, a)| OpacityStop::new(*t, *a)).collect() };
    GradientStops::with_opacity(color, opacity)
}

/// `stops` with the foreground and background links dropped from every stop whose colour is no longer the colour the
/// link showed (`fg` or `bg`) in 8 bits: a colour picked for a live stop is kept as that colour, while a colour that
/// only went through a conversion keeps the link.
pub(crate) fn unlink_recoloured(stops: &GradientStops, fg: [f32; 4], bg: [f32; 4]) -> GradientStops {
    let mut out = stops.clone();
    for s in &mut out.color {
        let shown = match s.tag {
            FOREGROUND => fg,
            BACKGROUND => bg,
            _ => continue,
        };
        let c = s.color;
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if [c.r, c.g, c.b].map(q) != [shown[0], shown[1], shown[2]].map(q) {
            s.tag = 0;
        }
    }
    out
}

/// `fill` with the stops `stops`: a stop whose sRGB did not change keeps its document colour, a picked colour becomes
/// RGB (the document's mode is applied where the fill is committed). Midpoints are centred when every one is.
/// A fill that is not a gradient is returned as it is. A fill that keeps Photoshop's own gradient has those stops edited
/// and baked again; with them unchanged it keeps its stops exactly (#13557).
pub(crate) fn apply(fill: &Fill, stops: &GradientStops) -> Fill {
    let view = cmds::source_view(fill);
    let Fill::Gradient { stops: old, .. } = &view else { return fill.clone() };
    let old = sorted(old);
    let colors: Vec<(f32, Color)> = stops
        .color
        .iter()
        .map(|s| {
            let kept = usize::try_from(s.tag).ok().and_then(|tag| tag.checked_sub(1)).and_then(|i| old.get(i)).map(|(_, c)| *c).filter(|c| {
                let [r, g, b] = c.to_rgb();
                (r - s.color.r).abs() < SAME && (g - s.color.g).abs() < SAME && (b - s.color.b).abs() < SAME
            });
            (s.location, kept.unwrap_or_else(|| Color::rgba(s.color.r, s.color.g, s.color.b, s.color.a)))
        })
        .collect();
    let mut mids: Vec<f32> = stops.color.iter().take(stops.color.len().saturating_sub(1)).map(|s| s.midpoint).collect();
    if mids.iter().all(|m| (m - 0.5).abs() < SAME) {
        mids.clear();
    }
    let opacity: Vec<(f32, f32)> = stops.opacity.iter().map(|s| (s.location, s.opacity)).collect();
    let mut out = view.clone();
    if let Fill::Gradient { stops, midpoints, opacity_stops, .. } = &mut out {
        *stops = colors;
        *midpoints = mids;
        *opacity_stops = if is_opaque(&opacity) { Vec::new() } else { opacity };
    }
    cmds::rebake(out, &view, fill)
}

/// The framework's value of the gradient fill `fill`; a plain linear fill of no stops for any other fill.
pub(crate) fn fill_value(fill: &Fill) -> GradientFill {
    let mut value = GradientFill::new(of_fill(fill));
    if let Fill::Gradient { angle, scale, style, reverse, offset, dither, align, .. } = fill {
        value.style = style_of(*style);
        value.angle = f64::from(*angle);
        value.scale = f64::from(*scale);
        value.reverse = *reverse;
        value.dither = *dither;
        value.align = *align;
        value.offset = Vec2::new(f64::from(offset.0), f64::from(offset.1));
    }
    value
}

/// `fill` with the framework's value `value`: the stops through [`apply`], the other fields as they are.
pub(crate) fn apply_value(fill: &Fill, value: &GradientFill) -> Fill {
    let mut out = apply(fill, &value.stops);
    if let Fill::Gradient { angle, scale, style, reverse, offset, dither, align, .. } = &mut out {
        *style = doc_style(value.style);
        *angle = value.angle as f32;
        *scale = value.scale as f32;
        *reverse = value.reverse;
        *dither = value.dither;
        *align = value.align;
        *offset = (value.offset.x as f32, value.offset.y as f32);
    }
    out
}

/// The `gradient.fill.set` params of `stops`: `stops`, `transparency` (percent) and `midpoints`.
pub(crate) fn fill_params(stops: &GradientStops) -> Value {
    let color: Vec<Value> = stops.color.iter().map(|s| json!([s.location, [s.color.r, s.color.g, s.color.b, s.color.a]])).collect();
    let transparency: Vec<Value> = stops.opacity.iter().map(|s| json!([s.location, s.opacity * 100.0])).collect();
    let midpoints: Vec<f32> = stops.color.iter().take(stops.color.len().saturating_sub(1)).map(|s| s.midpoint).collect();
    json!({"stops": color, "transparency": transparency, "midpoints": midpoints})
}

/// The `gradient.fill.set` params that turn `before` into `after`: only the fields that differ, so a checkbox leaves the
/// stops (and a CMYK document's stop colours) alone. An empty object when nothing differs.
pub(crate) fn value_params(before: &GradientFill, after: &GradientFill) -> Value {
    let mut p = serde_json::Map::new();
    if before.stops != after.stops
        && let Value::Object(stops) = fill_params(&after.stops)
    {
        p.extend(stops);
    }
    if before.style != after.style {
        p.insert("style".into(), json!(style_name(after.style)));
    }
    if before.angle != after.angle {
        p.insert("angle".into(), json!(after.angle));
    }
    if before.scale != after.scale {
        p.insert("scale".into(), json!(after.scale * 100.0));
    }
    if before.reverse != after.reverse {
        p.insert("reverse".into(), json!(after.reverse));
    }
    if before.dither != after.dither {
        p.insert("dither".into(), json!(after.dither));
    }
    if before.align != after.align {
        p.insert("align".into(), json!(after.align));
    }
    if before.offset != after.offset {
        p.insert("offset".into(), json!([after.offset.x * 100.0, after.offset.y * 100.0]));
    }
    Value::Object(p)
}

/// The `gradient.presets.stop {action: "set"}` params of `stops`: a stop tagged foreground or background stays live.
pub(crate) fn preset_params(stops: &GradientStops, preset: &GradientPreset) -> Value {
    params_keeping(stops, Some(preset))
}

/// The stops params of `stops` for a preset that does not exist yet: only the stops shown, nothing kept from a preset.
pub(crate) fn new_preset_params(stops: &GradientStops) -> Value {
    params_keeping(stops, None)
}

/// The stops params of `stops`, keeping `preset`'s hidden fully opaque opacity stops when the editor shows none.
fn params_keeping(stops: &GradientStops, preset: Option<&GradientPreset>) -> Value {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color: Vec<Value> = stops
        .color
        .iter()
        .map(|s| match s.tag {
            FOREGROUND => json!([s.location, "foreground"]),
            BACKGROUND => json!([s.location, "background"]),
            _ => json!([s.location, format!("#{:02x}{:02x}{:02x}", q(s.color.r), q(s.color.g), q(s.color.b))]),
        })
        .collect();
    // The editor intentionally hides fully opaque opacity stops. Keep those imported stops in
    // the commit payload so a colour-only edit does not discard their midpoint metadata.
    let kept = preset.map(|preset| preset.opacity.as_slice()).filter(|kept| stops.opacity.is_empty() && !kept.is_empty() && is_opaque(kept));
    let transparency: Vec<Value> = if let Some(kept) = kept {
        kept.iter().map(|(location, opacity)| json!([location, opacity * 100.0])).collect()
    } else {
        stops.opacity.iter().map(|s| json!([s.location, s.opacity * 100.0])).collect()
    };
    json!({"action": "set", "stops": color, "transparency": transparency})
}

/// The sampler of a gradient bar or swatch over the compositor's ramp, with the foreground and background tags shown
/// as the live colours `fg` and `bg`.
pub(crate) fn sampler(fg: [f32; 4], bg: [f32; 4]) -> impl Fn(&GradientStops, f32) -> Srgba {
    move |stops: &GradientStops, at: f32| {
        let mut shown = stops.clone();
        for s in &mut shown.color {
            match s.tag {
                FOREGROUND => s.color = Srgba::rgb(fg[0], fg[1], fg[2]),
                BACKGROUND => s.color = Srgba::rgb(bg[0], bg[1], bg[2]),
                _ => {}
            }
        }
        // The ramp reads a fill; the layout fields don't matter for a ramp.
        let base = Fill::gradient(Vec::new(), 90.0, 1.0, DocStyle::Linear, false);
        match gf::Ramp::new(&apply(&base, &shown)) {
            Some(ramp) => {
                let [r, g, b, a] = ramp.sample(at);
                Srgba::new(r, g, b, a)
            }
            None => Srgba::BLACK,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill() -> Fill {
        let stops = vec![(0.5, Color::rgb(1.0, 0.0, 0.0)), (0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::rgb(0.0, 1.0, 0.0))];
        Fill::gradient(stops, 45.0, 2.0, DocStyle::Radial, true)
    }

    /// A layer's stops are tagged by place, which must not read as a preset's live foreground and background (#26182):
    /// the swatch of a red to yellow layer is red to yellow whatever the tool colours are.
    #[test]
    fn a_fill_layers_stops_are_not_shown_as_the_tool_colours() {
        let layer = Fill::gradient(vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, Color::rgb(1.0, 1.0, 0.0))], 0.0, 1.0, DocStyle::Linear, false);
        let shown = sampler([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
        let stops = of_fill(&layer);
        assert_eq!((shown(&stops, 0.0), shown(&stops, 1.0)), (Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 0.0)));
        let preset = of_preset(&GradientPreset::foreground_to_background(), [0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
        let live = sampler([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!((live(&preset, 0.0), live(&preset, 1.0)), (Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(0.0, 0.0, 1.0)), "a preset's tags stay live");
    }

    /// A stop dragged past its neighbour keeps its document colour, and the midpoints follow the stops.
    #[test]
    fn a_moved_stop_keeps_its_colour_and_a_picked_one_becomes_rgb() {
        let before = fill();
        let mut stops = of_fill(&before);
        assert_eq!(stops.color.iter().map(|s| s.tag).collect::<Vec<_>>(), [1, 2, 3], "sorted index plus one");
        stops.color[2].location = 0.25;
        stops.color.sort_by(|a, b| a.location.total_cmp(&b.location));
        stops.color[0].color = Srgba::rgb(0.2, 0.4, 0.6);
        let Fill::Gradient { stops: after, .. } = apply(&before, &stops) else { panic!("a gradient") };
        assert_eq!(after.iter().map(|s| s.0).collect::<Vec<_>>(), [0.0, 0.25, 0.5]);
        assert_eq!(after[0].1, Color::rgb(0.2, 0.4, 0.6));
        assert_eq!(after[1].1, Color::rgb(0.0, 1.0, 0.0));
        assert_eq!(after[2].1, Color::rgb(1.0, 0.0, 0.0));
    }

    /// The value round trip carries dither and offset, and `value_params` names only what changed.
    #[test]
    fn a_value_round_trips_and_its_diff_names_only_the_change() {
        // Sorted, as `apply` writes its stops.
        let mut before = Fill::gradient(vec![(0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::rgb(0.0, 1.0, 0.0))], 45.0, 2.0, DocStyle::Radial, true);
        if let Fill::Gradient { dither, offset, .. } = &mut before {
            *dither = true;
            *offset = (0.1, -0.2);
        }
        let value = fill_value(&before);
        assert!(value.dither && value.style == GradientStyle::Radial);
        assert_eq!(apply_value(&before, &value), before);
        let mut after = value.clone();
        after.reverse = false;
        assert_eq!(value_params(&value, &after), json!({"reverse": false}));
        assert_eq!(value_params(&value, &value), json!({}));
    }

    #[test]
    fn preset_foreground_and_background_stay_live_in_the_params() {
        let preset = GradientPreset::foreground_to_background();
        let stops = of_preset(&preset, [1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(stops.color[0].color, Srgba::rgb(1.0, 0.0, 0.0));
        let p = preset_params(&stops, &preset);
        assert_eq!(p["stops"], json!([[0.0, "foreground"], [1.0, "background"]]));
    }

    #[test]
    fn preset_editor_keeps_hidden_opaque_stops_and_respects_opacity_edits() {
        let mut opaque = GradientPreset::new("Imported", &["#aa0000", "#0000cc"]);
        opaque.opacity = vec![(0.0, 1.0), (0.5, 1.0), (1.0, 1.0)];
        opaque.opacity_midpoints = vec![0.375, 0.625, 0.5];

        let hidden = of_preset(&opaque, [0.0; 4], [1.0; 4]);
        assert!(hidden.opacity.is_empty(), "fully opaque stops are hidden by the editor");
        let color_only = preset_params(&hidden, &opaque);
        assert_eq!(color_only["transparency"], json!([[0.0, 100.0], [0.5, 100.0], [1.0, 100.0]]));

        let mut added = hidden.clone();
        added.opacity = vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(0.5, 0.5), OpacityStop::new(1.0, 1.0)];
        let add_opacity = preset_params(&added, &opaque);
        assert_eq!(add_opacity["transparency"], json!([[0.0, 100.0], [0.5, 50.0], [1.0, 100.0]]));

        let mut visible = opaque.clone();
        visible.opacity[1].1 = 0.5;
        let mut cleared = of_preset(&visible, [0.0; 4], [1.0; 4]);
        assert!(!cleared.opacity.is_empty(), "nonopaque stops are visible");
        cleared.opacity.clear();
        let clear_opacity = preset_params(&cleared, &visible);
        assert_eq!(clear_opacity["transparency"], json!([]), "an explicit clear stays empty");
    }

    /// A colour edit through the Gradient Editor dialog, stored with OK, keeps imported opaque opacity stops
    /// through GRD export. Explicit deletion and ordinary opaque presets stay empty in app state.
    /// The GRD writer encodes opaque ramps with two default 100% endpoint stops.
    #[test]
    fn dialog_color_edit_preserves_imported_opaque_opacity_through_export() {
        use egui_kittest::Harness;
        use photocraft_engine::presets::PresetsExt;

        fn mount(preset: GradientPreset) -> Harness<'static, Box<crate::PhotocraftApp>> {
            let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
            app.session.presets_mut().gradient = preset;
            let ctx = app.ctx().clone();
            let mut harness = Harness::builder()
                .with_size(egui::vec2(1000.0, 900.0))
                .with_context(ctx)
                .build_ui_state(|ui, app: &mut Box<crate::PhotocraftApp>| crate::dialogs::run(app, ui), app);
            harness.run_steps(4);
            harness
        }

        /// Opens the editor, recolours its first colour stop to `hex` and answers OK.
        fn color_edit(h: &mut Harness<'static, Box<crate::PhotocraftApp>>, hex: &str) {
            crate::gradient_ui::editor::open(h.state_mut());
            h.run_steps(4);
            let id = crate::gradient_ui::editor::dialog();
            let ctx = h.ctx.clone();
            let shown = crate::gradient_ui::editor::open_dialog(h.state()).expect("the editor opened").current().stops.clone();
            let stops: Vec<Value> = shown
                .color
                .iter()
                .enumerate()
                .map(|(i, s)| json!([s.location, if i == 0 { hex.to_owned() } else { crate::color_picker_ui::hex([s.color.r, s.color.g, s.color.b]) }]))
                .collect();
            let stops = Value::Array(stops);
            h.state_mut().framework.dialogs.set_json_field(&ctx, id, "stops", stops).unwrap();
            crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
            h.run_steps(4);
        }

        fn exported_gradient(h: &mut Harness<'static, Box<crate::PhotocraftApp>>, name: &str) -> craft_psd::grd::GrdGradient {
            h.state_mut().run("gradient.presets.new", json!({"name": name})).unwrap();
            let result = h.state_mut().run("gradient.presets.exportGrd", json!({"presets": [name]})).unwrap();
            let bytes = photocraft_paint::tile::b64_decode(result["data"].as_str().unwrap()).unwrap();
            craft_psd::grd::parse_with_folders(&bytes).unwrap().gradients[0].clone()
        }

        let mut imported = GradientPreset::new("Imported", &["#ff0000", "#0000ff"]);
        imported.opacity = vec![(0.0, 1.0), (0.5, 1.0), (1.0, 1.0)];
        imported.opacity_midpoints = vec![0.25, 0.75, 0.5];
        let mut h = mount(imported.clone());
        color_edit(&mut h, "#00aa00");

        let current = &h.state().session.presets().gradient;
        assert_ne!(current.stops, imported.stops, "the colour edit changed a preset stop");
        assert_eq!(current.stops[0].1, StopColor::Rgb([0.0, 170.0 / 255.0, 0.0]));
        assert_eq!(current.opacity, imported.opacity, "the editor commit keeps imported opacity stop positions");
        assert_eq!(current.opacity_midpoints, imported.opacity_midpoints, "the editor commit keeps imported opacity midpoints");
        let exported = exported_gradient(&mut h, "Color Edited");
        assert_eq!(exported.stops[0].color, craft_psd::grd::GrdColor::Rgb([0.0, 170.0 / 255.0, 0.0]), "the exported GRD contains the changed colour");
        assert_eq!(exported.opacity, [(0.0, 1.0, 0.25), (0.5, 1.0, 0.75), (1.0, 1.0, 0.5)], "the exported GRD retains positions and non-default midpoints");

        h.state_mut().run(photocraft_engine::presets::gradients::STOP, json!({"action": "delete", "kind": "opacity", "index": 1})).unwrap();
        assert!(h.state().session.presets().gradient.opacity.is_empty(), "explicit deletion clears the hidden imported stops");
        assert!(h.state().session.presets().gradient.opacity_midpoints.is_empty(), "explicit deletion clears their metadata");
        h.run_steps(4);
        color_edit(&mut h, "#0000aa");
        assert!(h.state().session.presets().gradient.opacity.is_empty(), "a later color edit does not restore deleted stops");
        assert_eq!(
            exported_gradient(&mut h, "After Delete").opacity,
            vec![(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)],
            "the GRD writer encodes an opaque ramp with default endpoint stops"
        );

        let ordinary = GradientPreset::new("Ordinary", &["#ff0000", "#0000ff"]);
        let mut h = mount(ordinary);
        color_edit(&mut h, "#00aa00");
        assert!(h.state().session.presets().gradient.opacity.is_empty(), "ordinary opaque presets keep their empty representation");
        assert_eq!(
            exported_gradient(&mut h, "Ordinary Edited").opacity,
            vec![(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)],
            "ordinary opaque presets use the same GRD wire defaults"
        );
    }

    /// A gradient fill as PSD import leaves a Photoshop gradient with Smoothness 100: three stops kept, rendered as
    /// their 97 baked stops (#13557).
    fn photoshop_fill() -> Fill {
        use photocraft_doc::effects::GradientInterpolation;
        let src = GradientInterpolation::new(
            "classic",
            100.0,
            vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (0.5, Color::rgb(0.0, 1.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))],
        );
        let mut f = Fill::gradient(photocraft_io::gradient_bake::bake_interpolation(&src), 90.0, 1.0, DocStyle::Linear, false);
        if let Fill::Gradient { interpolation, .. } = &mut f {
            *interpolation = Some(Box::new(src));
        }
        f
    }

    /// #13557: the Properties editor and the canvas overlay show Photoshop's three stops, not the 97 baked ones, and
    /// a stop moved there moves the kept stop, which `gradient.fill.set` bakes again.
    #[test]
    fn editors_show_and_edit_photoshops_stops_of_a_kept_gradient() {
        let f = photoshop_fill();
        let Fill::Gradient { stops: baked, .. } = &f else { panic!("a gradient") };
        assert!(baked.len() > 90, "{}", baked.len());
        let before = fill_value(&f);
        assert_eq!(before.stops.color.iter().map(|s| s.location).collect::<Vec<_>>(), [0.0, 0.5, 1.0]);
        assert_eq!(of_fill(&f), before.stops, "the overlay shows them too");

        let mut after = before.clone();
        after.stops.color[1].location = 0.7;
        let mut p = value_params(&before, &after);
        assert_eq!(p["stops"].as_array().map(Vec::len), Some(3), "{p}");
        p["layer"] = json!(1);
        let layer = photocraft_doc::Layer::new("Gradient Fill 1", photocraft_doc::LayerContent::Fill(f.clone()));
        let canvas = photocraft_geom::Rect::new(0, 0, 100, 100);
        let edited = cmds::apply_set(&layer, &f, canvas, &p, [0.0; 4], [1.0; 4]).unwrap();
        let Fill::Gradient { stops, interpolation: Some(src), .. } = &edited else { panic!("the gradient is kept: {edited:?}") };
        assert_eq!(src.stops.len(), 3, "{:?}", src.stops);
        assert!((src.stops[1].0 - 0.7).abs() < 1e-6, "{:?}", src.stops);
        assert_eq!(*stops, photocraft_io::gradient_bake::bake_interpolation(src), "baked again");
    }

    /// #13557: the shape editor's `apply_value` keeps a kept gradient exactly when its stops did not change, and
    /// bakes the moved stop again when one did.
    #[test]
    fn apply_keeps_or_bakes_again_a_kept_gradient() {
        let f = photoshop_fill();
        let mut value = fill_value(&f);
        value.angle = 45.0;
        let Fill::Gradient { stops, angle, interpolation, .. } = apply_value(&f, &value) else { panic!("a gradient") };
        let Fill::Gradient { stops: baked, interpolation: kept, .. } = &f else { panic!("a gradient") };
        assert_eq!((&stops, &interpolation, angle), (baked, kept, 45.0));

        value.stops.color[1].location = 0.25;
        let Fill::Gradient { stops, interpolation: Some(src), .. } = apply(&f, &value.stops) else { panic!("the gradient is kept") };
        assert_eq!(src.stops.iter().map(|s| s.0).collect::<Vec<_>>(), [0.0, 0.25, 1.0]);
        assert_eq!(src.stops[1].1, Color::rgb(0.0, 1.0, 0.0), "the moved stop keeps its colour");
        assert_eq!(stops, photocraft_io::gradient_bake::bake_interpolation(&src));
    }

    /// #27126: moving a colour stop in the shape editor leaves a Smooth fade alone, also through a save. A shape stores the
    /// shared ramp; one read from a fill layer with a vector mask has the fill layer's curve.
    #[test]
    fn a_colour_stop_moved_in_a_shape_leaves_its_fade_alone() {
        use photocraft_doc::effects::GradientInterpolation;
        use photocraft_io::{blocks, gradient_bake, vector_map};
        let colours = vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (0.5, Color::rgb(0.0, 1.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))];
        let mut src = GradientInterpolation::new("smooth", 0.0, colours);
        src.opacity_stops = vec![(0.0, 1.0), (1.0, 0.0)];
        let mut made = Fill::gradient(gradient_bake::bake_interpolation(&src), 0.0, 1.0, DocStyle::Linear, false);
        if let Fill::Gradient { opacity_stops, interpolation, .. } = &mut made {
            *opacity_stops = gradient_bake::bake_interpolation_opacity(&src).unwrap();
            *interpolation = Some(Box::new(src));
        }
        let own = vector_map::fill_from_vscg(&vector_map::vscg_bytes(&made)).unwrap();
        let (key, data) = blocks::write_fill(&made);
        let of_a_layer = blocks::parse_fill(&key, &data).unwrap();
        let ramp = |f: &Fill| if let Fill::Gradient { opacity_stops, .. } = f { opacity_stops.clone() } else { panic!("not a gradient: {f:?}") };
        assert_ne!(ramp(&own), ramp(&of_a_layer));
        for fill in [own, of_a_layer] {
            let mut value = fill_value(&fill);
            value.stops.color[1].location = 0.25;
            let edited = apply_value(&fill, &value);
            assert_ne!(edited, fill);
            assert_eq!(ramp(&edited), ramp(&fill));

            let mut s = photocraft_engine::Session::new();
            s.execute("file.new", json!({"width": 64, "height": 32})).unwrap();
            let paint = crate::shape_paint_ui::paint_param(&edited);
            s.execute("shape.create", json!({"kind": "rect", "rect": [4, 4, 56, 24], "fill": paint})).unwrap();
            let psd = photocraft_io::export(&s.active().unwrap().doc, "shape.psd", &Default::default()).unwrap();
            let back = photocraft_io::import("shape.psd", &psd.bytes).unwrap().document;
            let shape = back.layers.iter().find_map(|l| if let photocraft_doc::LayerContent::Shape(sh) = &l.content { sh.fill.as_ref() } else { None });
            let (got, want) = (ramp(shape.expect("the shape comes back")), ramp(&edited));
            let same = |(a, b): (&(f32, f32), &(f32, f32))| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
            assert!(got.len() == want.len() && got.iter().zip(&want).all(same), "{got:?}, was {want:?}");
        }
    }
}
