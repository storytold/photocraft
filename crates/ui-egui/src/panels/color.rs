//! The Color panel on the framework: `ColorPanel` over the tool colours, its edits run as
//! `tools.setColors` (one history step per gesture) and recolour what is selected (`apply_color`).

use craft::behavior::EditEvent;
use craft::cms::convert::CmykConverter;
use craft::color_ui::ui::{ColorPanel, ColorPanelAction, ColorPanelCommand, ColorPanelMenu, ColorPanelState, PanelTarget, PickedColor};
use craft::theme::Srgba;
use craft::ui::contract::{Bind, MemoKey, MemoProps, MemoView, Outbox};
use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use super::PhotocraftApp;
use crate::color_picker_ui::{PickTarget, converter, inks_of, remember_converter, same_inks};

/// The Color tab: the panel in the view its panel menu picked (#6000).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let colors = [srgba(app.session.tools.foreground), srgba(app.session.tools.background)];
    let inks = std::array::from_fn(|role| app.session.tools.picked_role_cmyk(role));
    let alpha = k_slider_view(app);
    let state = app.ui.color_panel.shown(alpha);
    let converter = panel_converter(app, state);
    let mut sent = Vec::new();
    let props = ColorProps {
        colors,
        inks,
        dynamic: app.session.prefs().interface.dynamic_color_sliders,
        state,
        cmyk_profile: converter.profile().content_hash(),
        converter,
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("color-panel", props, color_view).show(ui);
    for event in sent {
        match event {
            ColorEvent::State(state) => app.ui.color_panel.take(state, alpha),
            ColorEvent::Edit(target, event) => set_color(app, target, &event),
            ColorEvent::PickColor(target) => {
                crate::color_picker_ui::open(app, target_name(target));
            }
            ColorEvent::AddToSwatches(target) => {
                let color = colors[usize::from(target == PanelTarget::Background)];
                if let Err(e) = app.run("swatches.add", json!({"color": color.to_hex()})) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
            }
        }
    }
}

/// Every input of the Color tab's view: the tool colours, the slider option and the panel's settings.
#[derive(MemoProps)]
struct ColorProps<'a> {
    colors: [Srgba; 2],
    inks: [Option<[f32; 4]>; 2],
    dynamic: bool,
    state: ColorPanelState,
    cmyk_profile: u64,
    #[memo_props(covered_by = "cmyk_profile", reason = "the ICC profile determines the converter's transforms")]
    converter: CmykConverter,
    out: Outbox<'a, ColorEvent>,
}

/// What a run of the Color tab's view reports.
enum ColorEvent {
    /// The panel's settings changed.
    State(ColorPanelState),
    /// A colour edit.
    Edit(PanelTarget, EditEvent<PickedColor>),
    /// The Color Picker was asked for.
    PickColor(PanelTarget),
    /// Add to Swatches was chosen.
    AddToSwatches(PanelTarget),
}

/// The Color tab's view.
fn color_view(props: &mut ColorProps<'_>, ui: &mut egui::Ui) {
    let before = props.state;
    let role = usize::from(before.background);
    let mut panel = ColorPanel::new(Bind::bound(&mut props.state), props.colors).dynamic_tracks(props.dynamic).cmyk(&props.converter);
    if let Some(inks) = props.inks[role] {
        panel = panel.edited(Some(PickedColor::in_model(props.colors[role], crate::color_picker_ui::inks_model(inks))));
    }
    let out = panel.show(ui);
    if props.state != before {
        props.out.send(ColorEvent::State(props.state));
    }
    for (target, event) in out.edits {
        props.out.send(ColorEvent::Edit(target, event));
    }
    if let Some(target) = out.pick_color.and_then(|request| PanelTarget::from_key(&request.key)) {
        props.out.send(ColorEvent::PickColor(target));
    }
    if let Some(target) = out.add_to_swatches {
        props.out.send(ColorEvent::AddToSwatches(target));
    }
}

/// One edit of a colour: `tools.setColors` under the gesture's coalesce key, so a drag or a
/// typed value is one history step; a new foreground recolours what is selected. A colour equal
/// to the current one runs nothing, so it leaves no empty history step.
fn set_color(app: &mut PhotocraftApp, target: PanelTarget, event: &EditEvent<PickedColor>) {
    let Some(picked) = event.landed() else { return };
    let c = picked.color;
    let now = match target {
        PanelTarget::Background => app.session.tools.background,
        _ => app.session.tools.foreground,
    };
    // The inks typed in the panel stay the colour's inks, as in the Color Picker, so a CMYK document is filled with them.
    let inks = inks_of(picked);
    let role = usize::from(target == PanelTarget::Background);
    let same_inks_as_now = match (inks, app.session.tools.picked_role_cmyk(role)) {
        (Some(new), Some(old)) => same_inks(new, old),
        (None, _) => true,
        (Some(_), None) => false,
    };
    if [c.r, c.g, c.b, c.a] == now && same_inks_as_now {
        return;
    }
    // The inks were edited through the profile the panel showed them in.
    let entered_through = inks.map(|_| panel_converter_of(app, target));
    let key = crate::history_keys::coalesce("color-panel", event);
    let mut params = json!({});
    if let Some(key) = &key {
        params["coalesce"] = json!(key);
    }
    params[target_name(target)] = json!([c.r, c.g, c.b, c.a]);
    if let Some(inks) = inks {
        params[format!("{}Cmyk", target_name(target))] = json!(inks);
    }
    if let Err(e) = app.run("tools.setColors", params) {
        app.ui.status = e;
        app.ui.status_error = true;
        return;
    }
    if let (Some(converter), Some(inks)) = (entered_through, inks) {
        let [r, g, b, _] = if target == PanelTarget::Background { app.session.tools.background } else { app.session.tools.foreground };
        remember_converter(app, [r, g, b], inks, converter);
    }
    if target == PanelTarget::Foreground {
        crate::apply_color::foreground_changed(app, key);
    }
}

/// What the Color tab shows of the app besides the preferences and the colours: whether an alpha channel is targeted
/// and the panel's settings in that view, which its panel menu and the control channel change without running it.
pub(crate) fn panel_key(app: &PhotocraftApp) -> u128 {
    let inks: [Option<[f32; 4]>; 2] = std::array::from_fn(|role| app.session.tools.picked_role_cmyk(role));
    let state = app.ui.color_panel.shown(k_slider_view(app));
    let cmyk_profile = panel_converter(app, state).profile().content_hash();
    MemoKey::of(&(state, inks, cmyk_profile))
}

fn panel_converter(app: &PhotocraftApp, state: ColorPanelState) -> CmykConverter {
    let target = if state.background { PickTarget::Background } else { PickTarget::Foreground };
    converter(app, &target)
}

/// The converter the panel shows the inks of `target` through.
fn panel_converter_of(app: &PhotocraftApp, target: PanelTarget) -> CmykConverter {
    let target = if target == PanelTarget::Background { PickTarget::Background } else { PickTarget::Foreground };
    converter(app, &target)
}

/// Whether an alpha channel is the editing target: the panel then shows one K slider (#17645). A spot channel and a
/// layer mask were not measured and keep the stored view (Quick Mask: see `k_slider_view`).
pub(crate) fn alpha_target(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| {
        matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(i)
            if st.doc.channels.get(i).is_some_and(|c| c.spot.is_none()))
    })
}

/// Whether the panel shows one K slider: an alpha channel is targeted (#17645), or Quick Mask is on in an RGB 8-bit
/// document with the Quick Mask row active (#31904). The K slider view is not stored (`ColorPanelState::shown`/`take`).
/// A layer mask, a spot channel, a picked colour channel and the other modes were not measured and keep the stored view.
fn k_slider_view(app: &PhotocraftApp) -> bool {
    alpha_target(app) || quick_mask_target(app)
}

fn quick_mask_target(app: &PhotocraftApp) -> bool {
    app.session.tools.quick_mask_on
        && app.session.active().is_some_and(|st| {
            st.doc.mode == ColorMode::Rgb
                && st.doc.depth == SampleType::U8
                && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite
                && st.channel_view.quick_mask_takes_composite(&st.doc)
        })
}

fn target_name(target: PanelTarget) -> &'static str {
    match target {
        PanelTarget::Background => "background",
        _ => "foreground",
    }
}

/// A tool colour (sRGB-encoded RGBA) as the framework's colour.
pub(crate) fn srgba(c: [f32; 4]) -> Srgba {
    Srgba::new(c[0], c[1], c[2], c[3])
}

/// Runs a Color panel menu command on the panel state; Copy Color as HTML and Copy Color's Hex
/// Code return the clipboard text of the edited colour.
pub(crate) fn run_menu_command(app: &mut PhotocraftApp, command: ColorPanelCommand) -> Option<String> {
    let tools = &app.session.tools;
    let edited = srgba(if app.ui.color_panel.panel.background { tools.background } else { tools.foreground });
    // Photoshop's layout has no Invert, Complement or Create New Swatch rows, and a mode is set on the state itself:
    // only the copy commands leave the host something to do.
    match ColorPanelMenu::run_command(&mut app.ui.color_panel.panel, command, edited)? {
        ColorPanelAction::Copy(text) => Some(text),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../color_panel_channel_target_tests.rs"]
mod color_panel_channel_target_tests;

#[cfg(test)]
#[path = "color_quick_mask_tests.rs"]
mod color_quick_mask_tests;
