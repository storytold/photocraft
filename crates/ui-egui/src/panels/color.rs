//! The Color panel on the framework: `ColorPanel` over the tool colours, its edits run as
//! `tools.setColors` (one history step per gesture) and recolour what is selected (`apply_color`).

use craft::behavior::EditEvent;
use craft::cms::convert::CmykConverter;
use craft::color_ui::ui::{
    ColorPanel, ColorPanelAction, ColorPanelCommand, ColorPanelMenu, ColorPanelMode, ColorPanelState, ColorPanelWords, PairWell, PanelTarget, PickedColor, Well,
};
use craft::theme::{ModelValues, Srgba};
use craft::ui::contract::{Bind, MemoKey, MemoProps, MemoView, Outbox};
use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use photocraft_engine::color_cmds::{colours_gray_profile, embedded_profile};

use super::PhotocraftApp;
use super::toolbar::{chip_gray, draw_grey_level, gray_level, gray_space, grey_equivalent_in, working_gray_is_dot_gain_20};
use crate::color_picker_ui::{PickTarget, converter, inks_of, remember_converter, same_inks};

/// A gray profile and the gamma from a level to its value, as `toolbar::gray_space` gives it.
type GraySpace = (std::sync::Arc<craft::cms::Profile>, f64);

/// The Color tab: the panel in the view its panel menu picked (#6000).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let colors = [srgba(app.session.tools.foreground), srgba(app.session.tools.background)];
    let inks = std::array::from_fn(|role| app.session.tools.picked_role_cmyk(role));
    let alpha = k_slider_view(app);
    let gray_doc = gray_document(app);
    let state = app.ui.color_panel.shown_in(alpha, gray_doc);
    if !alpha {
        announce_gray_view(ui.ctx(), gray_doc);
    }
    let converter = panel_converter(app, state);
    let (wells, k) = gray_view(app);
    let mut sent = Vec::new();
    let props = ColorProps {
        colors,
        inks,
        dynamic: app.session.prefs().interface.dynamic_color_sliders,
        state,
        cmyk_profile: converter.profile().content_hash(),
        converter,
        wells,
        k,
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("color-panel", props, color_view).show(ui);
    for event in sent {
        match event {
            ColorEvent::State(state) => app.ui.color_panel.take_in(state, alpha, gray_doc),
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

/// Says through the live region when the active document starts or stops drawing the panel in grey (a Grayscale document
/// without a mask target): the view and the wells change with the active document, away from the panel's focus
/// (#27642). Said while the panel is drawn, which is when the view exists; a pick in the panel menu does not change it.
fn announce_gray_view(ctx: &egui::Context, gray: bool) {
    // A measuring run drops the announcement, so only a run that can say it records the change.
    if craft::ui::runtime::measure::active(ctx) {
        return;
    }
    let key = egui::Id::unique("color-panel-gray-view");
    let before = ctx.data_mut(|data| data.get_temp::<bool>(key).unwrap_or(false));
    if before == gray {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(key, gray));
    let message = if gray { tl!("The Color panel shows this Grayscale document in greys.") } else { tl!("The Color panel shows colours again.") };
    craft::ui::contract::announce(ctx, message.to_string(), craft::ui::contract::Politeness::Polite);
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
    /// The foreground and background as the wells draw them in a Grayscale document: their greys (#27642).
    wells: Option<[Srgba; 2]>,
    /// The K of the foreground and background through the gray profile that counts (#27648); `None` reads the
    /// panel's own weighted sum.
    k: [Option<f32>; 2],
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
    let mut active = if before.background { Well::Secondary } else { Well::Primary };
    let mut panel = ColorPanel::new(Bind::bound(&mut props.state), props.colors).dynamic_tracks(props.dynamic).cmyk(&props.converter);
    // The K row reads the gray profile's K, also for a colour that keeps CMYK inks; the other views keep the inks.
    if let Some(k) = props.k[role].filter(|_| before.mode == ColorPanelMode::GrayscaleSlider) {
        panel = panel.edited(Some(PickedColor::in_model(props.colors[role], ModelValues::new("gray", &[k]))));
    } else if let Some(inks) = props.inks[role] {
        panel = panel.edited(Some(PickedColor::in_model(props.colors[role], crate::color_picker_ui::inks_model(inks))));
    }
    if let Some([fg, bg]) = props.wells {
        // The wells draw the greys; the cubes, the wheel and the rows keep editing the stored colours (#27642).
        let words = craft::ui::runtime::env::Env::of(ui).words::<ColorPanelWords>();
        let wells = [PairWell::new(words.foreground.clone(), fg), PairWell::new(words.background.clone(), bg)];
        panel = panel.wells(wells, Bind::bound(&mut active));
    }
    let out = panel.show(ui);
    if props.wells.is_some() {
        props.state.background = active == Well::Secondary;
    }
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
    let c = gray_typed(app, picked).unwrap_or(picked.color);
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
/// and the panel's settings in that view, which its panel menu and the control channel change without running it. The
/// greys of the wells and the K follow the Grayscale document's gray and the Gray working space (#27642, #27648).
pub(crate) fn panel_key(app: &PhotocraftApp) -> u128 {
    let inks: [Option<[f32; 4]>; 2] = std::array::from_fn(|role| app.session.tools.picked_role_cmyk(role));
    let state = app.ui.color_panel.shown_in(k_slider_view(app), gray_document(app));
    let cmyk_profile = panel_converter(app, state).profile().content_hash();
    let (wells, k) = gray_view(app);
    let wells = wells.map(|w| w.map(|c| [c.r, c.g, c.b, c.a]));
    MemoKey::of(&(state, inks, cmyk_profile, wells, k))
}

/// Whether a Grayscale document is active (every bit depth) and no unmeasured view target is edited: the panel shows its
/// slider views as Grayscale Slider and draws its wells in grey (#27642). The K slider view (an alpha channel, Quick
/// Mask in RGB) wins, as today, and so does an unmeasured view target (a mask, a spot channel). Quick Mask in other
/// modes and depths keeps the panel it has without it (`color_quick_mask_tests`).
pub(crate) fn gray_document(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale) && !unmeasured_view_target(app)
}

/// The gray space the wells draw their greys in, in a Grayscale document outside the K slider view: the gray its colours
/// are in (its own gray profile, or for a document widened to 32 bits the one it had before), or the Gray working space
/// when it has none (#27642).
fn well_space(app: &PhotocraftApp) -> Option<GraySpace> {
    if k_slider_view(app) || !gray_document(app) {
        return None;
    }
    let doc = &app.session.active()?.doc;
    Some(colours_gray_profile(doc).map_or_else(|| chip_gray(&app.session), gray_space))
}

/// The gray space the K row reads through (#27648): an 8 or 16-bit Grayscale document's own profile; with no document,
/// and in a CMYK or Lab document while the Gray working space is Dot Gain 20 %, that working space. `None` keeps the
/// panel's weighted sum where #27648 measured nothing: an RGB document, an untagged or 32-bit Grayscale document, CMYK
/// and Lab with another working gray, the other modes, a mask or Quick Mask target, and the K slider view.
fn k_space(app: &PhotocraftApp) -> Option<GraySpace> {
    if k_slider_view(app) || unmeasured_target(app) {
        return None;
    }
    let Some(st) = app.session.active() else { return Some(chip_gray(&app.session)) };
    match st.doc.mode {
        ColorMode::Grayscale if st.doc.depth != SampleType::F32 => embedded_profile(&st.doc).map(gray_space),
        ColorMode::Cmyk | ColorMode::Lab => working_gray_is_dot_gain_20(&app.session).then(|| chip_gray(&app.session)),
        _ => None,
    }
}

/// Whether what a colour paints is a target #27642 and #27648 did not measure: the Quick Mask row, or an unmeasured view
/// target. The K keeps the panel's weighted sum there.
fn unmeasured_target(app: &PhotocraftApp) -> bool {
    quick_mask_row_active(app) || unmeasured_view_target(app)
}

/// A layer mask or a filter mask the Layers panel or the channel view names (not an adjustment layer's mask that is
/// only selected, nor every colour channel being off), or a spot channel: the panel keeps today's view and wells. The
/// Quick Mask row is left out: the panel keeps the view it has without Quick Mask (`color_quick_mask_tests`).
fn unmeasured_view_target(app: &PhotocraftApp) -> bool {
    spot_channel_target(app) || app.layer_mask_targeted_explicitly() || app.filter_mask_targeted() || layer_mask_channel_target(app)
}

/// The channel view targets the layer mask, whether or not Quick Mask is on beside it.
fn layer_mask_channel_target(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::LayerMask)
}

/// A spot channel is the editing target.
fn spot_channel_target(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| {
        matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(i) if st.doc.channels.get(i).is_some_and(|c| c.spot.is_some()))
    })
}

/// Quick Mask is on and its row, not the composite, is what paints.
fn quick_mask_row_active(app: &PhotocraftApp) -> bool {
    app.session.tools.quick_mask_on
        && app.session.active().is_some_and(|st| {
            st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite && st.channel_view.quick_mask_takes_composite(&st.doc)
        })
}

/// The wells' greys and the K of the foreground and background, as [`well_space`] and [`k_space`] give them.
fn gray_view(app: &PhotocraftApp) -> (Option<[Srgba; 2]>, [Option<f32>; 2]) {
    let colors = [app.session.tools.foreground, app.session.tools.background];
    let wells = well_space(app).map(|space| colors.map(|c| srgba(grey_equivalent_in(&space, c).unwrap_or(c))));
    let k = k_space(app).map_or([None, None], |space| colors.map(|c| gray_level(&space, c).map(|level| ((1.0 - level) * 100.0) as f32)));
    (wells, k)
}

/// A K typed or dragged in the K row, as a colour through [`k_space`]: the whole 8-bit level of that K in the gray
/// profile (K 50 is 149,149,149 in Dot Gain 20 %, 129,129,129 in Gray Gamma 2.2), so the row reads the same K back
/// (#27648). `None` for another model, or where the panel's own conversion counts.
fn gray_typed(app: &PhotocraftApp, picked: &PickedColor) -> Option<Srgba> {
    let values = picked.model.as_ref().filter(|values| values.model == "gray")?;
    let k = values.values.first().copied().filter(|k| k.is_finite())?;
    let space = k_space(app)?;
    let level = ((1.0 - f64::from(k.clamp(0.0, 100.0)) / 100.0) * 255.0).round_ties_even();
    draw_grey_level(&space, level, picked.color.a).map(srgba)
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
pub(crate) fn k_slider_view(app: &PhotocraftApp) -> bool {
    alpha_target(app) || quick_mask_target(app)
}

fn quick_mask_target(app: &PhotocraftApp) -> bool {
    quick_mask_row_active(app) && app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb && st.doc.depth == SampleType::U8)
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
