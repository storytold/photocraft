//! The New Brush dialog (#4490), as in Photoshop: the brush's tip and size on the left, the
//! name and what the preset captures beside it, OK and Cancel below. Every way of making a preset
//! opens it: the picker's [+] and its gear menu, the Brush Settings [+] and the Brushes tab's [+].
//! Nothing is saved until OK.
use craft::draw::ui::brush_presets::tip_thumb_scale;
use craft::ui::contract::Bind;
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::primitives::textures::TextureCache;
use craft::ui::runtime::env::Label;
use egui::{Color32, pos2, vec2};
use photocraft_engine::brush_preset_cmds::{MAX_FOLDER_DEPTH, MAX_NAME};
use photocraft_paint::{BrushPreset, BrushSettings, TipShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::brush_panel::brushes::{BrushKey, last_in_group, loaded_current_key};
use crate::dialogs::params;
use crate::state::Tool;
use crate::theme::Tokens;

use super::define_name::{BRUSH_NAME_MAX_UTF16_UNITS, BRUSH_NAME_TOO_LONG, brush_name_fits, fit_brush_name};

/// The key of the dialog.
pub const KEY: &str = "brushPresets.new";
const PREVIEW: f32 = 96.0;

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The tip name for `brush`: its own tip name. A sampled tip without one (a brush saved before tips
/// kept their names, or an import that names no tip) goes by the first library preset with the same
/// tip, which is the one the tip came with.
fn tip_name<'a>(presets: &'a [BrushPreset], brush: &'a BrushSettings) -> &'a str {
    if !matches!(*brush.tip, TipShape::Round)
        && brush.tip_name.as_deref().is_none_or(|n| n.trim().is_empty())
        && let Some(preset) = presets.iter().find(|p| same_tip(&p.brush, brush))
    {
        return match preset.brush.tip_name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => name,
            None => without_numbers(&preset.name, preset.brush.size),
        };
    }
    brush.tip_display_name()
}

/// Whether two brushes have the same sampled tip. A stored tip may hold only its preview, which other
/// tips can share, so it compares by its key: the hash of its full bitmap.
fn same_tip(a: &BrushSettings, b: &BrushSettings) -> bool {
    match (&*a.tip, &*b.tip) {
        (TipShape::Stored(a), TipShape::Stored(b)) => a == b,
        (TipShape::Sampled(a), TipShape::Sampled(b)) => a == b,
        (TipShape::Sampled(tile), TipShape::Stored(stored)) | (TipShape::Stored(stored), TipShape::Sampled(tile)) => {
            (tile.width, tile.height) == (stored.width, stored.height) && photocraft_engine::preset_store::tip_hash(tile) == stored.key
        }
        _ => false,
    }
}

/// The name the dialog suggests, as the reference does (#19843, #20184): the tip's own name, the
/// brush's size in px and the first free number ("Hard Round 40 1"), so names only
/// repeat when the user types one in use. It comes from the brush's tip and size, whether or not
/// the brush was picked from a preset, so saving again suggests "Hard Round 40 2" (#20457).
pub fn suggested_name(presets: &[BrushPreset], brush: &BrushSettings) -> String {
    let tip = tip_name(presets, brush);
    let size = brush.size.round() as i64;
    first_available_name(presets, (1..=presets.len().saturating_add(1)).map(|n| fit_brush_name(tip, &format!(" {size} {n}"))))
}

/// An overlong Define Brush Preset default can come from the document's name. Keep the dialog's
/// usual free-name suggestion even if cutting the default to its field limit introduces a clash.
pub(super) fn capped_define_name(presets: &[BrushPreset], name: String) -> String {
    if brush_name_fits(&name) {
        return name;
    }
    let candidates = std::iter::once(fit_brush_name(&name, "")).chain((2..=presets.len().saturating_add(2)).map(|n| fit_brush_name(&name, &format!(" {n}"))));
    first_available_name(presets, candidates)
}

fn first_available_name(presets: &[BrushPreset], mut candidates: impl Iterator<Item = String>) -> String {
    candidates.find(|name| !taken(presets.iter().map(|p| p.name.as_str()), name)).unwrap_or_else(|| crate::brush_panel::new_preset_name(presets))
}

/// The tip's name in a preset's name: the name without the "<size> <number>" pairs this dialog
/// appends for a brush of `size` ("Leaf Stamp 40 1" at 40 px is the Leaf Stamp tip) and without the number an import gives an
/// unnamed tip ("Sampled Brush 3"). A name that is only numbers stays whole.
fn without_numbers(preset: &str, size: f32) -> &str {
    const UNNAMED: &str = "Sampled Brush";
    let numeric = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit());
    let own_size = (size.round() as i64).to_string();
    let mut tip = preset.trim();
    loop {
        let mut words = tip.rsplitn(3, ' ');
        let (Some(number), Some(size), Some(rest)) = (words.next(), words.next(), words.next()) else { break };
        let rest = rest.trim_end();
        if !numeric(number) || size != own_size || rest.is_empty() {
            break;
        }
        tip = rest;
    }
    if tip.strip_prefix(UNNAMED).and_then(|n| n.strip_prefix(' ')).is_some_and(numeric) { UNNAMED } else { tip }
}

/// Whether `name` is one of `names`, as presets compare names.
fn taken<'a>(names: impl IntoIterator<Item = &'a str>, name: &str) -> bool {
    names.into_iter().any(|n| n.eq_ignore_ascii_case(name.trim()))
}

/// Whether the dialog offers Include Color with `tool` (#28229). The reference application has it for the Brush, the
/// Pencil and the Mixer Brush and not for the tools listed here. The remaining tools were not measured: they keep it.
fn offers_color(tool: Tool) -> bool {
    !matches!(
        tool,
        Tool::Eraser
            | Tool::CloneStamp
            | Tool::PatternStamp
            | Tool::HistoryBrush
            | Tool::ArtHistoryBrush
            | Tool::Blur
            | Tool::Sharpen
            | Tool::Smudge
            | Tool::Dodge
            | Tool::Burn
            | Tool::Sponge
    )
}

/// Open the dialog for the tool's brush, or for `brush` (the Brush Settings panel's copy, which
/// may be ahead of the tool's by a frame). The preset goes after the current one. Returns the dialog's id.
pub fn open(app: &mut PhotocraftApp, brush: Option<&BrushSettings>) -> DialogId {
    let current = loaded_current_key(&app.session.tools);
    open_at(app, brush, current)
}

/// [`open`] with the row the new preset goes after, or the group it goes into; `None` for the end of the list (#28236).
pub(crate) fn open_at(app: &mut PhotocraftApp, brush: Option<&BrushSettings>, place: Option<BrushKey>) -> DialogId {
    let tools = &app.session.tools;
    let with_color = offers_color(app.ui.tool);
    let shown: BrushSettings = brush.unwrap_or(&tools.brush).clone();
    // Both tip name and size come from the shown brush: the Brush Settings panel's copy can be
    // ahead of the tool's brush by a frame.
    let suggested = suggested_name(&tools.presets, &shown);
    let mut captured = json!({ "place": place });
    if let Some(b) = brush.and_then(|b| serde_json::to_value(b).ok()) {
        captured["brush"] = b;
    }
    params::open_param(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        // Before the first pass opens the values the name is the suggestion.
        let typed = if fields.contains("name") { name(fields).to_string() } else { suggested.trim().to_string() };
        // OK stays clickable without a name: `check` then says that one is needed (#28231).
        let why = if typed.trim().is_empty() { None } else { problem(&typed) };
        let tip = shown.clone();
        // As the reference leaves the boxes (#19843): Capture Brush Size off, Include Tool Settings on.
        let mut rows = vec![
            Param::custom("tip", tl!("Tip"), move |ui, _fields, _cx| tip_row(ui, &tip)),
            Param::new("name", tl!("Name:"), ParamKind::text(suggested.clone())).max_utf16_units(BRUSH_NAME_MAX_UTF16_UNITS),
            Param::new("captureSize", tl!("Capture Brush Size in Preset"), ParamKind::bool(false)),
            Param::new("toolSettings", tl!("Include Tool Settings"), ParamKind::bool(true)),
        ];
        if with_color {
            // Include Color belongs to the tool settings: indented under them, and there only while they are included.
            // Hidden, it keeps its state.
            let color = Param::new("color", tl!("Include Color"), ParamKind::bool(false));
            rows.push(color.under_row("toolSettings").visible_when("toolSettings", true));
        }
        let mut dialog = ParamDialog::command(KEY, tl!("New Brush"), rows).values(Bind::bound(fields)).ok_enabled(why.is_none());
        if let Some(why) = why {
            dialog = dialog.ok_reason(Label::from(why));
        }
        dialog
    })
}

/// The tip as the preset cards draw it, and the size under it.
fn tip_row(ui: &mut egui::Ui, brush: &BrushSettings) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, response) = ui.allocate_exact_size(vec2(PREVIEW, PREVIEW), egui::Sense::hover());
    ui.painter().rect_filled(r, t.radius_sm, t.field);
    let sig = crate::brush_preview::tip_sig(&brush.tip, brush.hardness, brush.angle, brush.roundness, (false, false));
    let colour = t.text;
    let texture = TextureCache::texture(ui.ctx(), ("new-preset-tip", sig, colour), || {
        crate::brush_preview::tip_image(&brush.tip, (brush.hardness, brush.angle, brush.roundness), 64, colour)
    });
    let side = (PREVIEW - 30.0) * tip_thumb_scale(f64::from(brush.size));
    let tr = egui::Rect::from_center_size(pos2(r.center().x, r.top() + 8.0 + (PREVIEW - 30.0) / 2.0), vec2(side, side));
    ui.painter().image(texture, tr, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    ui.painter().text(
        pos2(r.center().x, r.bottom() - 5.0),
        egui::Align2::CENTER_BOTTOM,
        format!("{}", brush.size.round() as i64),
        egui::FontId::proportional(11.0),
        t.text_dim,
    );
    response
}

fn on(f: &DialogFields, key: &str) -> bool {
    f.bool(key).unwrap_or(false)
}

fn name(f: &DialogFields) -> &str {
    f.text("name").unwrap_or("").trim()
}

/// Why OK is refused, if it is. A name in use is fine: OK adds another preset of that name (#28233).
fn problem(typed: &str) -> Option<&'static str> {
    if typed.trim().is_empty() {
        Some(tl!("Enter a name for the brush preset"))
    } else if !brush_name_fits(typed) {
        Some(tl!(BRUSH_NAME_TOO_LONG))
    } else {
        None
    }
}

/// The brush a confirm would save: the supplied brush (the Brush Settings panel's copy) merged onto the tool's brush.
fn pending_brush(app: &PhotocraftApp) -> Result<BrushSettings, String> {
    match params::captured(app, KEY).get("brush").filter(|v| v.is_object()) {
        Some(patch) => photocraft_engine::brush_cmds::merge_brush(&app.session.tools.brush, patch, "brush.presets.save").map_err(|e| e.to_string()),
        None => Ok((*app.session.tools.brush).clone()),
    }
}

/// Refuses an OK that `brush.presets.save` would refuse, so the dialog stays open with the reason and keeps the name,
/// the boxes and the supplied brush for a correction. The form closes only once the preset can be saved.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let typed = name(&result.fields);
    if let Some(why) = problem(typed) {
        if typed.is_empty() {
            super::alerts::show(app, Alert::new(tl!("New Brush"), why));
        }
        return Err(Label::from(why));
    }
    let brush = pending_brush(app).map_err(Label::from)?;
    photocraft_engine::brush_defs::validate_brush(&brush, "brush.presets.save").map_err(|e| Label::from(e.to_string()))
}

/// Whether `brush.presets.save` takes the group and folder path as a place as they are: it trims them, refuses a name
/// longer than [`MAX_NAME`] characters, an empty folder name and a path deeper than [`MAX_FOLDER_DEPTH`]. A name
/// stored with spaces round it or over the limit (the store loads them) would be refused or find another group.
fn group_place_fits(group: &str, folder: &[String]) -> bool {
    group == group.trim()
        && group.chars().count() <= MAX_NAME
        && folder.len() <= MAX_FOLDER_DEPTH
        && folder.iter().all(|f| !f.is_empty() && f == f.trim() && f.chars().count() <= MAX_NAME)
}

/// OK: save the preset with the boxes as chosen. It becomes the current brush, as in Photoshop.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let f = &result.fields;
    if let Some(why) = problem(name(f)) {
        return super::alerts::report(app, Err(why.into()));
    }
    let tool_settings = on(f, "toolSettings");
    let mut p = json!({
        "name": name(f),
        "captureSize": on(f, "captureSize"),
        "toolSettings": tool_settings,
        "color": tool_settings && on(f, "color"),
        "newPreset": true,
    });
    let captured = params::captured(app, KEY);
    if let Some(brush) = captured.get("brush").filter(|v| v.is_object()) {
        p["brush"] = brush.clone();
    }
    match serde_json::from_value(captured["place"].clone()) {
        // The group row names the group as its first preset stores it; the engine puts the new one after the last preset
        // stored under the name it is given, so it gets that of the last preset the row shows. A group or folder emptied
        // while the dialog was open is no place: the new one goes to the end, and does not bring the group back.
        // The command trims the group's name, so a name stored with spaces round it is no place it could find: the new
        // one goes to the end, and does not land in another group of the trimmed name. A group or folder name the
        // command refuses (too long, a path too deep) is no place either: the save would fail and make no preset.
        Ok(Some(BrushKey::Folder { group, folder })) => {
            if let Some(last) = last_in_group(&app.session.tools.presets, &group, &folder)
                && group_place_fits(&last.group, &folder)
            {
                p["group"] = json!(last.group);
                p["folder"] = json!(folder);
            }
        }
        // A preset deleted while the dialog was open is no place: the new one goes to the end. Neither is one whose
        // stored name the command would trim to another preset's, or to none.
        Ok(Some(key)) if key.preset_in(&app.session.tools.presets).is_some() => {
            if let Some((name, nth)) = key.preset_name()
                && !name.is_empty()
                && name == name.trim()
            {
                p["after"] = json!(name);
                p["afterOccurrence"] = json!(nth);
            }
        }
        _ => {}
    }
    let outcome = app.run("brush.presets.save", p);
    if outcome.is_ok() {
        // The new preset is the current one: the Brushes panel shows it, not the row it was made from.
        crate::brush_panel::brushes::reset_selection(app);
    }
    super::alerts::report(app, outcome);
}

#[cfg(test)]
mod tests;
