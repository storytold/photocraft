//! Filter › Sharpen › Smart Sharpen: the dialog's settings menu and its Shadows / Highlights section.
//!
//! The gear button in the top row opens a menu with two check items, Use Legacy and More Accurate (#32024). More
//! Accurate is greyed until Use Legacy is on. Use Legacy greys Reduce Noise and empties its field: the older variant of
//! the filter has none. Both settings are values of the dialog like its rows, kept in two rows that are never shown, so they are remembered as a check box is; the
//! control channel sets them through the gear's row.
//!
//! Below Remove and its Angle (#32018, in `filter_dialog`) sits the Shadows / Highlights section (#32022): a
//! disclosure, closed at first, over a Shadows half and a Highlights half with the same three whole-number settings.
//! Whether it is open is kept between openings, whether the dialog closed with OK or Cancel. The rows it hides keep
//! their values, and OK sends all six.
//!
//! It stays the command's schema dialog (`filter_dialog::open`): only its rows differ.

use craft::behavior::IconId;
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::controls::disclosure::Disclosure;
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::memory::{self, SaveKey};
use serde_json::{Map, Value, json};

pub(crate) const COMMAND: &str = "filter.sharpen.smartSharpen";

pub(crate) const USE_LEGACY: &str = "useLegacy";
pub(crate) const MORE_ACCURATE: &str = "moreAccurate";
const REDUCE_NOISE: &str = "reduceNoise";

/// The dialog-only field of the gear button's row; `filter_dialog::params_of` drops `__` keys from the command.
pub(crate) const SETTINGS: &str = "__smartSharpenSettings";

/// The dialog-only field of the section's disclosure: whether the Shadows / Highlights rows are shown.
pub(crate) const TONES_OPEN: &str = "__smartSharpenTones";

/// Where the section's open state is kept between openings.
const TONES_OPEN_MEMORY: SaveKey = SaveKey::new("photocraft.smartSharpen.tonesOpen");

/// The six rows of the section, the Shadows half first: the command's param and the row's label.
pub(crate) const TONES: [(&str, &str); 6] = [
    ("shadowFade", "Fade Amount"),
    ("shadowWidth", "Tonal Width"),
    ("shadowRadius", "Radius"),
    ("highlightFade", "Fade Amount"),
    ("highlightWidth", "Tonal Width"),
    ("highlightRadius", "Radius"),
];

/// The settings menu's entries, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    UseLegacy,
    MoreAccurate,
}

/// The menu's rows as `fields` have them: the entry, its label, whether it is checked and whether it can be picked.
/// More Accurate is a setting of the older variant, greyed until Use Legacy is on.
pub(crate) fn menu_rows(fields: &DialogFields) -> [(Setting, &'static str, bool, bool); 2] {
    let legacy = fields.bool(USE_LEGACY).unwrap_or(false);
    let accurate = fields.bool(MORE_ACCURATE).unwrap_or(false);
    [(Setting::UseLegacy, "Use Legacy", legacy, true), (Setting::MoreAccurate, "More Accurate", legacy && accurate, legacy)]
}

/// Flips `setting` in `fields`, as a pick of its menu row does. A greyed More Accurate stays as it is, and turning Use
/// Legacy off turns More Accurate off with it.
pub(crate) fn pick(fields: &mut DialogFields, setting: Setting) {
    let legacy = fields.bool(USE_LEGACY).unwrap_or(false);
    match setting {
        Setting::UseLegacy => {
            fields.set(USE_LEGACY, !legacy);
            if legacy {
                fields.set(MORE_ACCURATE, false);
            }
        }
        Setting::MoreAccurate if legacy => {
            let accurate = fields.bool(MORE_ACCURATE).unwrap_or(false);
            fields.set(MORE_ACCURATE, !accurate);
        }
        Setting::MoreAccurate => {}
    }
}

/// The dialog's rows, made from the schema's `spec` rows: the gear button's row first, Reduce Noise greyed and blank
/// under Use Legacy, and the Shadows / Highlights rows under their disclosure with the reference's labels, units and
/// whole numbers. A schema row this layout does not know is kept where it was.
pub(crate) fn rows(spec: Vec<Param>) -> Vec<Param> {
    let mut out = vec![settings_row()];
    let mut tones = Vec::new();
    let mut hidden = Vec::new();
    for p in spec {
        match p.key.as_str() {
            REDUCE_NOISE => out.push(p.enabled_when(USE_LEGACY, false).blank_when_disabled()),
            USE_LEGACY | MORE_ACCURATE => hidden.push(p.shown(false)),
            key if TONES.iter().any(|(tone, _)| *tone == key) => tones.push(p),
            _ => out.push(p),
        }
    }
    if !tones.is_empty() {
        out.push(tones_row());
        for (at, (key, label)) in TONES.into_iter().enumerate() {
            if at % 3 == 0 {
                let (id, half) = if at == 0 { ("__smartSharpenShadows", tl!("Shadows")) } else { ("__smartSharpenHighlights", tl!("Highlights")) };
                out.push(Param::content_line(id, half.to_string()).visible_when(TONES_OPEN, true));
            }
            if let Some(found) = tones.iter().position(|p| p.key == key) {
                let mut p = tones.remove(found);
                p.label = Label::from(tl!(label).to_string());
                let unit = if key.ends_with("Radius") { UnitKind::Pixels } else { UnitKind::Percent };
                out.push(p.unit(unit).decimals(0).visible_when(TONES_OPEN, true));
            }
        }
    }
    out.extend(hidden);
    out
}

/// The values the dialog opens with besides the command's defaults: the section as it was last left.
pub(crate) fn open_values(ctx: &egui::Context, fields: &mut DialogFields) {
    fields.set(TONES_OPEN, memory::saved_value::<bool>(ctx, &TONES_OPEN_MEMORY));
}

/// What a stored Smart Sharpen (a smart filter, a filter layer or a recorded step) renders with for the settings it
/// does not carry: the newer variant and no fades, whatever the dialog used last. `None` for another command.
pub(crate) fn stored_defaults(command: &str, recorded: &Map<String, Value>) -> Option<Vec<(&'static str, Value)>> {
    if super::filter_of(command) != COMMAND {
        return None;
    }
    let all = [
        (USE_LEGACY, json!(false)),
        (MORE_ACCURATE, json!(false)),
        ("shadowFade", json!(0)),
        ("shadowWidth", json!(50)),
        ("shadowRadius", json!(1)),
        ("highlightFade", json!(0)),
        ("highlightWidth", json!(50)),
        ("highlightRadius", json!(1)),
    ];
    Some(all.into_iter().filter(|(key, _)| !recorded.contains_key(*key)).collect())
}

/// Whether stored `values` hold a fade, so their editor opens with the section shown.
pub(crate) fn carries_fades(values: &Map<String, Value>) -> bool {
    ["shadowFade", "highlightFade"].iter().any(|key| values.get(*key).and_then(Value::as_f64).is_some_and(|fade| fade > 0.0))
}

/// Lays the menu's two settings and the six fades of stored `values` into `form`, past the rules that refuse them one
/// by one (a closed section's rows, a greyed More Accurate), and shows the section when they fade. A value a field
/// cannot hold is left out.
pub(crate) fn lay_stored(form: &mut HostedParamDialog, values: &Map<String, Value>) {
    let legacy = values.get(USE_LEGACY).and_then(Value::as_bool);
    if let Some(legacy) = legacy {
        form.set_field(USE_LEGACY, FieldValue::Bool(legacy));
    }
    if let Some(accurate) = values.get(MORE_ACCURATE).and_then(Value::as_bool) {
        form.set_field(MORE_ACCURATE, FieldValue::Bool(accurate && legacy.unwrap_or(false)));
    }
    for (key, _) in TONES {
        let least = if key.ends_with("Radius") { 1.0 } else { 0.0 };
        if let Some(value) = values.get(key).and_then(Value::as_f64).filter(|value| (least..=100.0).contains(value)) {
            form.set_field(key, FieldValue::Number(value.round()));
        }
    }
    if carries_fades(values) {
        form.set_field(TONES_OPEN, FieldValue::Bool(true));
    }
}

/// The command's params as the dialog sends them: the older variant has no Reduce Noise, so none is sent with it.
pub(crate) fn sent(command: &str, map: &mut Map<String, Value>) {
    if super::filter_of(command) == COMMAND && map.get(USE_LEGACY).and_then(Value::as_bool) == Some(true) {
        map.remove(REDUCE_NOISE);
    }
}

/// The gear button and its menu.
fn settings_row() -> Param {
    Param::custom(SETTINGS, Label::Empty, |ui, fields, _| {
        let name = Label::from(tl!("Smart Sharpen settings").to_string());
        let entries: Vec<Entry<Setting>> = menu_rows(fields)
            .into_iter()
            .map(|(setting, text, checked, enabled)| Entry::new(setting, Label::from(tl!(text).to_string())).checked(checked).enabled(enabled))
            .collect();
        let mut picked = None;
        let mut button = None;
        Row::new().show(ui, |ui, _| {
            let shown = IconButton::new(IconId::new("settings"))
                .label(name.clone())
                .tooltip(name.clone())
                .popup(PopupKind::Menu)
                .popup_mark(PopupMark::Menu)
                .show(ui)
                .response;
            picked = Menu::new(name.clone()).opened_by(&shown, Trigger::Click).pick(ui, &entries).picked;
            button = Some(shown);
        });
        if let Some(setting) = picked {
            pick(fields, setting);
        }
        button.unwrap_or_else(|| ui.response())
    })
    .companions([USE_LEGACY, MORE_ACCURATE])
    .on_set(set_setting)
    .full_width()
}

/// The menu's set-time rule, for automation: each setting takes `true` or `false`, a greyed More Accurate cannot be
/// turned on, and Use Legacy off takes More Accurate with it, as a pick does.
fn set_setting(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if key == SETTINGS {
        return Err(format!("field `{key}` is the menu's button: set `{USE_LEGACY}` or `{MORE_ACCURATE}`"));
    }
    let on = value.as_bool().ok_or_else(|| format!("field `{key}` takes true or false, got {value}"))?;
    let legacy = fields.bool(USE_LEGACY).unwrap_or(false);
    if key == MORE_ACCURATE {
        if on && !legacy {
            return Err(format!("`{MORE_ACCURATE}` takes no input now: it is greyed until `{USE_LEGACY}` is on"));
        }
        fields.set(MORE_ACCURATE, on);
    } else {
        fields.set(USE_LEGACY, on);
        if !on {
            fields.set(MORE_ACCURATE, false);
        }
    }
    Ok(())
}

/// The section's disclosure and title. The state it shows is kept as it is drawn, however it came to show it (a click
/// or a value set by automation), so the next opening shows the same form whether this one ends with OK or Cancel.
fn tones_row() -> Param {
    Param::custom(TONES_OPEN, Label::Empty, |ui, fields, _| {
        let mut open = fields.bool(TONES_OPEN).unwrap_or(false);
        let title = tl!("Shadows / Highlights").to_string();
        let mut response = None;
        Row::new().show(ui, |ui, _| {
            let glyph = Disclosure::new(Bind::given(open)).label(title.clone()).id_salt("open").show(ui);
            Text::new(title.clone()).show(ui);
            if let Some(now) = glyph.events.value().copied().filter(|now| *now != open) {
                fields.set(TONES_OPEN, now);
                open = now;
            }
            response = Some(glyph.response);
        });
        if memory::saved_value::<bool>(ui.ctx(), &TONES_OPEN_MEMORY) != open {
            memory::set_saved_value(ui.ctx(), &TONES_OPEN_MEMORY, open);
        }
        response.unwrap_or_else(|| ui.response())
    })
    .opens_with(FieldValue::Bool(false))
    .on_set(set_tones_open)
    .full_width()
}

/// The disclosure's set-time rule: `true` or `false`, kept as the typed value the rows' `visible_when` compares with.
fn set_tones_open(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let open = value.as_bool().ok_or_else(|| format!("field `{key}` takes true or false, got {value}"))?;
    fields.set(TONES_OPEN, open);
    Ok(())
}
