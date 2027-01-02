//! Channels panel › Channel Options… (double-click an alpha or spot channel's thumbnail, or the
//! Quick Mask row): name, Color Indicates Masked Areas / Selected Areas / Spot Color, the overlay
//! or ink colour, and opacity (solidity for spot channels). OK runs the engine's
//! `channel.options`, which agents can also call directly with params (#3761).
//!
//! On the layer mask (double-click its Channels row, or Mask Options… on its Layers thumbnail)
//! it is Photoshop's Layer Mask Display Options: just the rubylith's colour and opacity.
//!
//! The Channels panel's New Channel… is the same dialog for a channel still to be made (name,
//! Masked / Selected Areas, colour, opacity); OK runs `channel.new` (#11451).
//!
//! Alt on the panel's Save selection as channel button opens New Channel too; its OK runs
//! `select.saveSelection` with the options (#29065).
//!
//! New Spot Channel… asks for Name and Ink Characteristics (Color, Solidity); OK runs
//! `channel.newSpot` (from the selection, as Photoshop does) and remembers the ink.
//!
//! The channel a dialog edits (an alpha/spot channel index, `"quickMask"` or `"mask"`) is captured
//! at open, not a row.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::UnitKind;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_doc::ColorIndicates;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

pub const COMMAND: &str = "channel.options";
pub const NEW_CHANNEL: &str = "channel.new";
pub const NEW_SPOT: &str = "channel.newSpot";
const SAVE_SELECTION: &str = "select.saveSelection";
/// The most characters the Name field takes (#31188); `channel.new` / `channel.options` params are not limited by it.
const NAME_MAX_CHARS: usize = 255;

/// Which of the five dialogs a key and captured channel name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Channel,
    QuickMask,
    LayerMask,
    New,
    Spot,
}

fn kind_of(key: &str, channel: &Value) -> Kind {
    match key {
        NEW_CHANNEL => Kind::New,
        NEW_SPOT => Kind::Spot,
        _ => match channel.as_str() {
            Some("mask") => Kind::LayerMask,
            Some("quickMask") => Kind::QuickMask,
            _ => Kind::Channel,
        },
    }
}

/// Whether `key` is one of these dialogs'.
pub fn owns(key: &str) -> bool {
    matches!(key, COMMAND | NEW_CHANNEL | NEW_SPOT)
}

fn hex(rgb: [f32; 3]) -> String {
    crate::color_picker_ui::hex(rgb)
}

fn open_fields(name: Option<String>, indicates: Option<&str>, color: [f32; 3], percent: f64, percent_key: &str) -> DialogFields {
    let mut f = DialogFields::new();
    if let Some(n) = name {
        f.set("name", FieldValue::Text(n));
    }
    if let Some(i) = indicates {
        f.set("indicates", FieldValue::Text(i.to_string()));
    }
    f.set("color", FieldValue::Color(color));
    f.set(percent_key, FieldValue::Number(percent));
    f
}

/// The open values for `channel` (an alpha/spot channel index, `"quickMask"`, or `"mask"` for
/// Layer Mask Display Options), or `None` when there's no document or no such channel.
pub fn fields(app: &PhotocraftApp, channel: &Value) -> Option<DialogFields> {
    let st = app.session.active()?;
    let doc = &st.doc;
    let kind = |i: ColorIndicates| if i == ColorIndicates::SelectedAreas { "selected" } else { "masked" };
    if channel.as_str() == Some("mask") {
        let o = st.mask_overlay;
        return Some(open_fields(None, None, o.color.to_rgb(), f64::from((o.opacity.clamp(0.0, 1.0) * 100.0).round()), "opacity"));
    }
    let (name, indicates, color, percent) = if channel.as_str() == Some("quickMask") {
        // The mask that is on has its own: an undo takes back its options, not the session's (#27469).
        let o = app.session.quick_mask_options;
        let live = doc.quick_mask.as_ref().map(|q| (None, kind(q.indicates), q.color, q.opacity));
        live.unwrap_or((None, kind(o.indicates), o.color, o.opacity))
    } else {
        let ch = doc.channels.get(usize::try_from(channel.as_u64()?).ok()?)?;
        match ch.spot {
            Some((ink, solidity)) => (Some(ch.name.clone()), "spot", ink, solidity),
            None => (Some(ch.name.clone()), kind(ch.indicates), ch.color, ch.opacity),
        }
    };
    Some(open_fields(name, Some(indicates), color.to_rgb(), f64::from((percent.clamp(0.0, 1.0) * 100.0).round()), "opacity"))
}

/// The New Channel values: Channel Options' for a channel still to be made (the next "Alpha N"
/// name, Masked Areas, red at 50%; the framework opens the values confirmed last over them), or `None` without a
/// document. OK runs `channel.new`, or `select.saveSelection` when [`open_save_selection`] opened the dialog.
pub fn new_channel_fields(app: &PhotocraftApp) -> Option<DialogFields> {
    let doc = &app.session.active()?.doc;
    let name = photocraft_engine::channel_cmds::next_alpha_name(doc, "Alpha");
    Some(open_fields(Some(name), Some("masked"), [1.0, 0.0, 0.0], 50.0, "opacity"))
}

/// The New Spot Channel values: the next "Spot Color N" name, red and 0% solidity (the framework
/// opens the last remembered ink over them), or `None` without a document.
pub fn new_spot_fields(app: &PhotocraftApp) -> Option<DialogFields> {
    let doc = &app.session.active()?.doc;
    let name = photocraft_engine::channel_cmds::next_alpha_name(doc, "Spot Color");
    Some(open_fields(Some(name), None, [1.0, 0.0, 0.0], 0.0, "solidity"))
}

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::Channel => tl!("Channel Options"),
        Kind::QuickMask => tl!("Quick Mask Options"),
        Kind::LayerMask => tl!("Layer Mask Display Options"),
        Kind::New => tl!("New Channel"),
        Kind::Spot => tl!("New Spot Channel"),
    }
}

/// The rows of a dialog of `kind`; `spot` is whether Color Indicates is Spot Color, which turns
/// Opacity into Solidity.
fn rows(kind: Kind, spot: bool) -> Vec<Param> {
    let grouped = matches!(kind, Kind::Channel | Kind::New);
    let mut rows = Vec::new();
    if matches!(kind, Kind::Channel | Kind::New | Kind::Spot) {
        let name = Param::new("name", tl!("Name:"), ParamKind::text(""));
        // New Spot Channel's length was not measured (#31188), so it keeps taking any length.
        rows.push(if kind == Kind::Spot { name } else { name.max_chars(NAME_MAX_CHARS) });
    }
    if !matches!(kind, Kind::LayerMask | Kind::Spot) {
        let mut options = vec![("masked".to_string(), tl!("Masked Areas").into()), ("selected".to_string(), tl!("Selected Areas").into())];
        // Quick Mask can't be a spot channel; New Spot Channel… makes spot channels.
        if kind == Kind::Channel {
            options.push(("spot".to_string(), tl!("Spot Color").into()));
        }
        let mut indicates = Param::new("indicates", tl!("Color Indicates:"), ParamKind::radio(options, Some("masked".to_string())));
        if grouped {
            // Group choices under Color Indicates without repeating the heading over the radios (#31190).
            rows.push(Param::section(tl!("Color Indicates")));
            indicates = indicates.stacked_options();
        }
        rows.push(indicates);
    }
    if grouped {
        rows.push(Param::section(tl!("Color")));
    }
    let ink = kind == Kind::Spot;
    let mut color = Param::new("color", tl!("Color:"), ParamKind::color(Some([1.0, 0.0, 0.0])));
    // New Spot keeps its ink and New Channel its overlay colour (#27561); the others show the channel they edit.
    if !matches!(kind, Kind::New | Kind::Spot) {
        color = color.not_remembered();
    }
    if grouped {
        // The Color section names the swatch visually; hide_caption keeps its accessible name (#31190).
        color = color.hide_caption();
    }
    rows.push(color);
    let solid = ink || spot;
    let (key, label) = if ink {
        ("solidity", tl!("Solidity:"))
    } else if spot {
        ("opacity", tl!("Solidity:"))
    } else {
        ("opacity", tl!("Opacity:"))
    };
    let percent = ParamKind::number(Some(0.0), Some(100.0), if solid { 0.0 } else { 50.0 }, 1.0, 0);
    // The % stays beside the field; the range alert names its bounds without it (#32064).
    rows.push(Param::new(key, label, percent).unit(UnitKind::Percent).alert_without_unit());
    rows
}

fn build(key: &'static str, channel: Value) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |f: &mut DialogFields| {
        let kind = kind_of(key, &channel);
        // Bound to the opening values: on its own the form draws the rows' defaults, and OK sends those (#27469).
        ParamDialog::new(key, title(kind), rows(kind, f.text("indicates") == Some("spot"))).values(Bind::bound(f))
    }
}

fn open_with(app: &mut PhotocraftApp, key: &'static str, fields: DialogFields, channel: Value) -> DialogId {
    if matches!(kind_of(key, &channel), Kind::Channel | Kind::QuickMask | Kind::LayerMask) {
        let opening = params(&fields, &channel);
        let captured = json!({ "channel": channel, "opening": opening });
        return params::open_param_unsaved(app, key, fields, captured, build(key, channel));
    }
    let captured = json!({ "channel": channel });
    params::open_param(app, key, fields, captured, build(key, channel))
}

/// Opens New Channel for the current selection: OK runs `select.saveSelection` with the dialog's
/// options, and is refused while another document is active. Refuses where `select.saveSelection`
/// or `channel.new` does.
pub fn open_save_selection(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    if let Some(why) = app.session.disabled_reason(SAVE_SELECTION).or_else(|| app.session.disabled_reason(NEW_CHANNEL)) {
        return Err(why);
    }
    let f = new_channel_fields(app).ok_or("no document open")?;
    let document = app.session.active().map(|st| st.doc.id.0);
    let captured = json!({ "channel": null, "command": SAVE_SELECTION, "frameDocument": document });
    Ok(params::open_param(app, NEW_CHANNEL, f, captured, build(NEW_CHANNEL, Value::Null)))
}

/// The command an open New Channel dialog's OK runs, with its params, when [`open_save_selection`]
/// opened it: `select.saveSelection`, so automation is judged for what runs and not for
/// `channel.new`. `None` for a plain New Channel or any other dialog.
pub fn save_selection_command(app: &PhotocraftApp, key: &str, fields: &Value) -> Option<(String, Value)> {
    if key != NEW_CHANNEL || params::captured(app, key).get("command").and_then(Value::as_str) != Some(SAVE_SELECTION) {
        return None;
    }
    let fields = serde_json::from_value::<DialogFields>(fields.clone()).ok()?;
    Some((SAVE_SELECTION.to_owned(), params(&fields, &Value::Null)))
}

/// Opens Channel Options on `channel`, or `None` if it doesn't exist.
pub fn open(app: &mut PhotocraftApp, channel: &Value) -> Option<DialogId> {
    let f = fields(app, channel)?;
    Some(open_with(app, COMMAND, f, channel.clone()))
}

/// Opens New Channel when the engine can create a channel in the active document.
pub fn open_new_channel(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    if let Some(why) = app.session.disabled_reason(NEW_CHANNEL) {
        return Err(why);
    }
    let f = new_channel_fields(app).ok_or("no document open")?;
    Ok(open_with(app, NEW_CHANNEL, f, Value::Null))
}

/// Opens New Spot Channel when the engine can create a spot channel in the active document.
pub fn open_new_spot(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    if let Some(why) = app.session.disabled_reason(NEW_SPOT) {
        return Err(why);
    }
    let f = new_spot_fields(app).ok_or("no document open")?;
    Ok(open_with(app, NEW_SPOT, f, Value::Null))
}

/// The `channel.options` / `channel.new` params for the dialog's values: spot channels take
/// `solidity`, the others `opacity`. `channel` is the captured channel, `null` for a new one.
pub fn params(f: &DialogFields, channel: &Value) -> Value {
    let spot = f.text("indicates") == Some("spot");
    let mut p = Map::new();
    if !channel.is_null() {
        p.insert("channel".into(), channel.clone());
    }
    // A new channel with an "Alpha N" name takes the automatic one, whatever the number (#31187).
    let automatic = |name: &str| channel.is_null() && name.strip_prefix("Alpha ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if let Some(name) = f.text("name").filter(|name| !automatic(name)) {
        p.insert("name".into(), json!(name));
    }
    if let Some(v) = f.text("indicates") {
        p.insert("indicates".into(), json!(v));
    }
    if let Some(c) = f.color("color") {
        p.insert("color".into(), json!(hex(c)));
    }
    if let Some(v) = f.number("opacity") {
        p.insert(if spot { "solidity" } else { "opacity" }.into(), json!(v));
    }
    Value::Object(p)
}

/// The `channel.newSpot` params for the dialog's values.
pub fn new_spot_params(f: &DialogFields) -> Value {
    let mut p = Map::new();
    if let Some(v) = f.text("name") {
        p.insert("name".into(), json!(v));
    }
    if let Some(c) = f.color("color") {
        p.insert("color".into(), json!(hex(c)));
    }
    if let Some(v) = f.number("solidity") {
        p.insert("solidity".into(), json!(v));
    }
    Value::Object(p)
}

/// Where the framework loads New Channel's remembered values from when it opens.
fn new_channel_memory() -> SaveKey {
    SaveKey::named(params::memory_scope(NEW_CHANNEL))
}

/// Keeps the confirmed Color Indicates, colour and opacity for the next new channel (#27561).
fn remember_for_new_channel(ctx: &egui::Context, confirmed: &DialogFields) {
    let kept = ["indicates", "color", "opacity"].into_iter().filter_map(|key| Some((key, confirmed.get(key)?.clone())));
    set_saved_value(ctx, &new_channel_memory(), Some(DialogFields::from_pairs(kept)));
}

/// The `channel.new` params of a plain click on Create new channel: the settings confirmed last in New Channel or in
/// an alpha channel's options, none before the first (#27561).
pub(crate) fn last_new_channel_params(ctx: &egui::Context) -> Value {
    saved_value::<Option<DialogFields>>(ctx, &new_channel_memory()).map_or_else(|| json!({}), |kept| params(&kept, &Value::Null))
}

/// OK: runs the dialog's command; New Spot Channel remembers its ink once the channel is made, New Channel and an
/// alpha channel's options what the next new channel gets.
pub fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    let channel = captured.get("channel").cloned().unwrap_or(Value::Null);
    let outcome = if result.key == NEW_SPOT {
        let made = app.run(NEW_SPOT, new_spot_params(&result.fields));
        if made.is_ok() {
            result.remember(ctx);
        }
        made
    } else {
        let mut command = params(&result.fields, &channel);
        if let Some(opening) = captured.get("opening").and_then(Value::as_object)
            && let Some(values) = command.as_object_mut()
        {
            // Only send edited values so accepting the rounded display preserves the preference and the channel. A spot
            // channel turned into an alpha channel, or back, takes every value shown but the name: the two keep them apart (#27469).
            let spot = json!("spot");
            let turned = (opening.get("indicates") == Some(&spot)) != (values.get("indicates") == Some(&spot));
            values.retain(|key, value| (turned && key != "name") || key == "channel" || opening.get(key) != Some(value));
            if values.len() == 1 && channel == "mask" {
                return;
            }
        }
        let done = app.run(captured.get("command").and_then(Value::as_str).unwrap_or(&result.key), command);
        let alpha = channel.is_u64() && result.fields.text("indicates") != Some("spot");
        if done.is_ok() && (result.key == NEW_CHANNEL || alpha) {
            remember_for_new_channel(ctx, &result.fields);
        }
        done
    };
    if let Err(e) = outcome {
        crate::dialogs::alerts::report_error(app, e);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "layer_mask_display_options_open_values_tests.rs"]
mod layer_mask_display_options_open_values_tests;

#[cfg(test)]
#[path = "channel_options_open_values_tests.rs"]
mod channel_options_open_values_tests;

#[cfg(test)]
#[path = "spot_channel_picker_title_tests.rs"]
mod spot_channel_picker_title_tests;

#[cfg(test)]
#[path = "channel_name_length_tests.rs"]
mod channel_name_length_tests;

#[cfg(test)]
mod grouping_tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    use super::*;

    type H = Harness<'static, Box<PhotocraftApp>>;

    fn harness(open_dialog: impl FnOnce(&mut PhotocraftApp)) -> H {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
        open_dialog(&mut app);
        let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    crate::dialogs::run(app, ui);
                }
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);
        h
    }

    fn count_by_role_and_name(h: &H, role: Role, expected: &str) -> usize {
        h.query_all_by_role(role).filter(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == expected)).count()
    }

    /// #31190: New Channel and Channel Options group Color Indicates and Color, hide the swatch's
    /// duplicate caption while keeping its accessible name, and show `%` after Opacity and Solidity.
    #[test]
    fn new_channel_and_channel_options_group_color_indicates_and_color_with_percent() {
        for (name, opener, has_spot) in [
            (
                "New Channel",
                Box::new(|app: &mut PhotocraftApp| {
                    open_new_channel(app).unwrap();
                }) as Box<dyn FnOnce(&mut PhotocraftApp)>,
                false,
            ),
            (
                "Channel Options",
                Box::new(|app: &mut PhotocraftApp| {
                    open(app, &json!(0)).unwrap();
                }),
                true,
            ),
        ] {
            let mut h = harness(opener);

            // Both section headings appear once — no duplicated radio title or visible swatch caption.
            assert_eq!(count_by_role_and_name(&h, Role::Heading, "Color Indicates"), 1, "{name}: one Color Indicates heading");
            assert_eq!(count_by_role_and_name(&h, Role::Heading, "Color"), 1, "{name}: one Color heading");
            assert_eq!(count_by_role_and_name(&h, Role::Label, "Color"), 0, "{name}: no visible Color: side caption");

            // The color swatch keeps its accessible name even with its visible caption hidden.
            let swatch = h.get_by_role_and_label(Role::ColorWell, "Color");
            assert!(swatch.accesskit_node().label().is_some_and(|l| l.starts_with("Color")), "{name}: swatch accessible name");

            // Opacity shows its percent sign, and OK / Cancel remain present.
            let opacity = h.get_by_role(Role::SpinButton);
            let node = opacity.accesskit_node();
            assert_eq!(node.label().as_deref().map(|l| l.trim_end_matches(':')), Some("Opacity"), "{name}");
            assert!(node.value().is_some_and(|v| v.contains('%')), "{name}: Opacity shows %: {:?}", node.value());
            let _ = h.get_by_role_and_label(Role::Button, "OK");
            let _ = h.get_by_role_and_label(Role::Button, "Cancel");

            if has_spot {
                // Switching to Spot Color renames Opacity to Solidity, still with `%`.
                h.get_by_role_and_label(Role::RadioButton, "Spot Color").click();
                h.run_steps(4);
                let solidity = h.get_by_role(Role::SpinButton);
                let node = solidity.accesskit_node();
                assert_eq!(node.label().as_deref().map(|l| l.trim_end_matches(':')), Some("Solidity"), "{name}");
                assert!(node.value().is_some_and(|v| v.contains('%')), "{name}: Solidity shows %: {:?}", node.value());
            } else {
                assert!(h.query_by_role_and_label(Role::RadioButton, "Spot Color").is_none(), "{name}: no Spot Color option");
            }
        }
    }

    /// #31190: Quick Mask Options, Layer Mask Display Options, and New Spot Channel stay ungrouped.
    #[test]
    fn quick_mask_layer_mask_and_new_spot_stay_ungrouped() {
        let keys = |kind: Kind| rows(kind, false).into_iter().map(|p| p.key).collect::<Vec<_>>();
        assert_eq!(keys(Kind::New), ["name", "section:Color Indicates", "indicates", "section:Color", "color", "opacity"]);
        assert_eq!(keys(Kind::Channel), ["name", "section:Color Indicates", "indicates", "section:Color", "color", "opacity"]);
        assert_eq!(keys(Kind::QuickMask), ["indicates", "color", "opacity"]);
        assert_eq!(keys(Kind::LayerMask), ["color", "opacity"]);
        assert_eq!(keys(Kind::Spot), ["name", "color", "solidity"]);

        for kind in [Kind::QuickMask, Kind::LayerMask, Kind::Spot] {
            assert!(!rows(kind, false).iter().any(|p| matches!(p.kind, ParamKind::Section)), "{kind:?} has no sections");
        }
    }
}
