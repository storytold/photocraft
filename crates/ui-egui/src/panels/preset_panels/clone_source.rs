//! The Clone Source panel: five source slots, the slot's offset, scale, rotation and flips, and the overlay options.
//! Every edit is a `cloneSource.*` engine command. The panel's own menu (#27613) lists the five sources, Reset Transform
//! and the four overlay settings: each row is the command the panel's control runs, with that command's own params.

use craft::behavior::{EditEvent, GestureId, Mixed};
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::{Field, FieldGroup, SliderField};
use craft::ui::layout_components::Row;
use craft::ui::menu::PanelRow;
use craft::ui::pickers::Select;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::{Label, LengthUnits, UnitKind};
use craft::ui::text::{LinkedFields, NumberField};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::run;
use crate::PhotocraftApp;

/// Runs `command`; a value edit of one gesture shares one undo step through the gesture's id.
fn edit(app: &mut PhotocraftApp, command: &str, mut params: Value, gesture: Option<GestureId>) {
    if let Some(id) = gesture {
        params["coalesce"] = json!(format!("clone-source-{}", id.0));
    }
    run(app, command, params);
}

/// What an X or Y field has besides the angle's: a length in document pixels that takes other units (#27599).
struct Offset<'a> {
    /// The field's own accessible name.
    name: &'a str,
    pixels_per_inch: f64,
    /// The active clone slot: each slot remembers its own unit.
    slot: usize,
    /// Whether there is an offset to edit; without one the field reads 0 px whatever unit was typed before.
    editable: bool,
}

/// A number field of `value`: the value an edit landed on with its gesture, `None` when nothing changed. With
/// `offset`, the field sits in a `Field` labelled `label` and keeps the offset's name as its own accessible name, so
/// the label describes it.
fn number(
    ui: &mut egui::Ui,
    label: &str,
    offset: Option<Offset<'_>>,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    unit: UnitKind,
) -> Option<(f64, Option<GestureId>)> {
    let mut shown = Some(value);
    let mut whole = false;
    let out = match offset {
        Some(Offset { name, pixels_per_inch, slot, editable }) => {
            // The field stays in the unit typed last, until a value with another one is typed; X and Y of each slot
            // keep their own.
            let memory = egui::Id::unique(("clone source offset unit", slot, name));
            let unit = if editable { ui.data(|d| d.get_temp(memory)).unwrap_or(unit) } else { unit };
            let lengths = LengthUnits::new(UnitKind::Pixels, unit, pixels_per_inch);
            let out = Field::new(label.to_owned())
                .show(ui, |ui, _| NumberField::length(name.to_owned(), Bind::bound(&mut shown), lengths).keeps_name(true).range(range.clone()).show(ui))
                .inner?;
            let typed = out.typed_unit.unwrap_or(unit);
            if editable && typed != unit {
                ui.data_mut(|d| d.insert_temp(memory, typed));
                ui.ctx().request_repaint();
            }
            // Pixels are whole; whether other units round to a pixel was not measured, so they keep their length.
            whole = typed == UnitKind::Pixels;
            out
        }
        // The angle, with one decimal (#27603).
        None => NumberField::new(label.to_owned(), Bind::bound(&mut shown)).range(range).unit_kind(unit).commit_decimals(1).fixed_decimals(1).show(ui),
    };
    let landed = (*out.events.landed()?)?;
    // A commit that leaves the shown value as it was is no edit, however fractional the value is.
    if (landed - value).abs() <= 1e-9 {
        return None;
    }
    let landed = if whole { landed.round() } else { landed };
    ((landed - value).abs() > 1e-9).then(|| (landed, out.events.last().and_then(EditEvent::id)))
}

/// A toggle button of `value`: the new state when a click changed it.
fn toggle(ui: &mut egui::Ui, label: &str, value: bool) -> Option<bool> {
    let mut on = value;
    let out = ToggleButton::new(label.to_owned(), Bind::bound(&mut on)).show(ui);
    out.events.landed().copied().filter(|&now| now != value)
}

/// The `cloneSource` registry body.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let cs = app.session.presets().clone.clone();
    let slot = cs.active().clone();
    let mut select = None;
    Row::new().show(ui, |ui, _| {
        for i in 0..photocraft_engine::presets::clone_source::SLOTS {
            let mut on = cs.active == i;
            let out = ToggleButton::new(format!("{}", i + 1), Bind::bound(&mut on)).show(ui);
            if out.events.landed() == Some(&true) && cs.active != i {
                select = Some(i);
            }
        }
    });
    if let Some(index) = select {
        run(app, "cloneSource.select", json!({"index": index}));
    }
    // The document the source was set in (the active one for slots set before slots remembered it).
    let source_doc = match slot.document {
        Some(id) => slot.open_document().and_then(|_| app.session.documents().iter().find(|d| d.doc.id == id).map(|st| &**st)),
        None => app.session.active(),
    };
    // Only where the source is: the layer is named when the document has more than one (#27621).
    let source_line = match (slot.source, source_doc) {
        (None, _) => None,
        (Some(_), None) => Some(tl!("Source: document closed").to_string()),
        (Some(_), Some(d)) => Some(match slot.layer.and_then(|l| d.doc.layer(photocraft_doc::LayerId(l))) {
            Some(l) if d.doc.layer_count() == 1 && !l.is_group() => d.doc.name.clone(),
            Some(l) => format!("{} : {}", d.doc.name, l.name),
            None => "Source: set".to_string(),
        }),
    };
    if let Some(line) = source_line {
        Text::new(line).show(ui);
    }

    let mut set: Option<(Value, Option<GestureId>)> = None;
    // X/Y show the pairing at the last hover point (or the last committed one), in document pixels;
    // an edit moves exactly that pairing, before the first stroke or with Aligned off too (#13124).
    let pairing = super::clone_offset_readout(app);
    let off = pairing.unwrap_or([0.0, 0.0]);
    let pixels_per_inch = app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi));
    let offset = |name| Some(Offset { name, pixels_per_inch, slot: cs.active, editable: pairing.is_some() });
    let mut offset_edit = None;
    FieldGroup::new(tl!("Transform")).show(ui, |ui, _| {
        // Also without a source: they read 0 px and an edit stores nothing (#27599).
        if let Some((x, id)) = number(ui, "X", offset("Clone Source X Offset"), off[0], -300_000.0..=300_000.0, UnitKind::Pixels) {
            offset_edit = Some(([x, off[1]], id));
        }
        if let Some((y, id)) = number(ui, "Y", offset("Clone Source Y Offset"), off[1], -300_000.0..=300_000.0, UnitKind::Pixels) {
            offset_edit = Some(([off[0], y], id));
        }
        // The W/H chain: with it on, `cloneSource.set` gives a new W or H to both (#27606).
        let mut size = Mixed::each([Some(slot.scale[0]), Some(slot.scale[1])]);
        // A slot from before the range can hold a ratio that no pair inside it keeps, such as 800:1. A link is shown off
        // for it, and an edit of W or H turns it off: following that ratio, typing would change nothing.
        let [w, h] = slot.scale;
        let keepable = w / h > 0.0 && (w / h).max(h / w) <= 400.0;
        let shown_linked = slot.linked && keepable;
        let mut linked = shown_linked;
        let out = LinkedFields::new(tl!("Size"), Bind::bound(&mut size), Bind::bound(&mut linked)).captions(["W", "H"]).range(1.0..=400.0).decimals(1).show(ui);
        if let Some(new) = out.edit.events.landed() {
            let gesture = out.edit.events.last().and_then(EditEvent::id);
            if let Some(w) = new[0].same().copied().flatten().filter(|w| (w - slot.scale[0]).abs() > 1e-9) {
                set = Some((json!({"width": w}), gesture));
            } else if let Some(h) = new[1].same().copied().flatten().filter(|h| (h - slot.scale[1]).abs() > 1e-9) {
                set = Some((json!({"height": h}), gesture));
            }
            if slot.linked
                && !keepable
                && let Some((params, _)) = &mut set
            {
                params["linked"] = json!(false);
            }
        }
        if let Some(&now) = out.link.landed().filter(|&&now| now != shown_linked) {
            let mut params = json!({"linked": now});
            // Turned on for such a ratio: both values come into the range, so that the link can be kept.
            if now && !keepable {
                params["width"] = json!(w.clamp(1.0, 400.0));
                params["height"] = json!(h.clamp(1.0, 400.0));
            }
            set = Some((params, None));
        }
        if let Some((angle, id)) = number(ui, "A", None, slot.rotation, -360.0..=360.0, UnitKind::Degrees) {
            set = Some((json!({"rotation": angle}), id));
        }
        if let Some(now) = toggle(ui, tl!("Flip Horizontal"), slot.flip_h) {
            set = Some((json!({"flipH": now}), None));
        }
        if let Some(now) = toggle(ui, tl!("Flip Vertical"), slot.flip_v) {
            set = Some((json!({"flipV": now}), None));
        }
    });
    if let Some((offset, gesture)) = offset_edit {
        set = super::clone_offset_edit(app, offset).map(|params| (params, gesture));
    }
    if let Some((params, gesture)) = set {
        edit(app, "cloneSource.set", params, gesture);
    }
    if Button::new(tl!("Reset Transform")).show(ui).response().clicked() {
        run(app, "cloneSource.resetTransform", json!({}));
    }

    // Overlay options.
    let mut o = cs.overlay.clone();
    let before = o.clone();
    let mut opacity = o.opacity as f64;
    let mut gesture = None;
    Checkbox::new(Bind::bound(&mut o.show)).label(tl!("Show Overlay")).show(ui);
    let slider = SliderField::new(tl!("Opacity"), Bind::bound(&mut opacity), 0.0..=100.0).unit_kind(UnitKind::Percent).show(ui);
    if slider.events.landed().is_some() {
        gesture = slider.events.last().and_then(EditEvent::id);
        o.opacity = opacity as f32;
    }
    let modes = [("normal", tl!("Normal")), ("darken", tl!("Darken")), ("lighten", tl!("Lighten")), ("difference", tl!("Difference"))]
        .map(|(value, label)| Entry::new(value.to_string(), label));
    Select::new(tl!("Blend Mode"), Bind::bound(&mut o.blend), &modes).show(ui);
    Checkbox::new(Bind::bound(&mut o.clipped)).label(tl!("Clipped")).show(ui);
    Checkbox::new(Bind::bound(&mut o.auto_hide)).label(tl!("Auto Hide")).show(ui);
    Checkbox::new(Bind::bound(&mut o.invert)).label(tl!("Invert")).show(ui);
    if o != before {
        let params = json!({"show": o.show, "opacity": o.opacity, "clipped": o.clipped, "autoHide": o.auto_hide, "invert": o.invert, "blend": o.blend});
        edit(app, "cloneSource.overlay", params, gesture);
    }
}

const SELECT: &str = "cloneSource.select";
const RESET: &str = "cloneSource.resetTransform";
const OVERLAY: &str = "cloneSource.overlay";
/// The panel's own command of an overlay row: it is no engine command. Its id and params name the setting and stay the
/// same whatever the setting is, so that a row's identity (its shortcut, its place in Edit › Menus) does not change
/// when the setting does; it reads the setting when it runs and runs [`OVERLAY`] with the other value.
const TOGGLE_OVERLAY: &str = "cloneSource.toggleOverlay";

/// Reads one overlay setting.
type OverlayRead = fn(&photocraft_engine::presets::clone_source::CloneOverlay) -> bool;

/// The overlay settings the menu switches: the key `cloneSource.overlay` takes, and the setting it reads.
const OVERLAY_KEYS: [(&str, OverlayRead); 4] = [("show", |o| o.show), ("clipped", |o| o.clipped), ("autoHide", |o| o.auto_hide), ("invert", |o| o.invert)];

fn source_command(index: usize) -> CommandRef {
    CommandRef::with_params(SELECT, json!({ "index": index }))
}

fn reset_command() -> CommandRef {
    CommandRef::with_params(RESET, json!({}))
}

/// The row that switches the overlay setting `key`: the same command whatever the setting is now.
fn overlay_command(key: &str) -> CommandRef {
    CommandRef::with_params(TOGGLE_OVERLAY, json!({ "setting": key }))
}

/// The menu's own rows in the reference order, then the dock adds Close and Close Tab Group. Lock Frame is left out
/// until the panel has that setting.
pub(crate) fn menu_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let label = |text: &str, command| PanelRow::Labelled(Label::from(text.to_owned()), command);
    let switch = |text: &str, at: usize| label(text, overlay_command(OVERLAY_KEYS[at].0));
    vec![
        label(tl!("Source 1"), source_command(0)),
        label(tl!("Source 2"), source_command(1)),
        label(tl!("Source 3"), source_command(2)),
        label(tl!("Source 4"), source_command(3)),
        label(tl!("Source 5"), source_command(4)),
        PanelRow::Separator,
        label(tl!("Reset Transform"), reset_command()),
        PanelRow::Separator,
        switch(tl!("Show Overlay"), 0),
        switch(tl!("Clip to Brush Tip"), 1),
        switch(tl!("Auto Hide Overlay"), 2),
        switch(tl!("Invert Overlay"), 3),
    ]
}

/// What the menu's entries show, read from the clone sources: the current one, whether its transform is changed, the
/// switches.
#[derive(craft::ui::contract::MemoProps)]
struct MenuFacts {
    active: usize,
    resets: bool,
    overlay: [bool; 4],
}

fn menu_facts(app: &PhotocraftApp) -> MenuFacts {
    let clone = &app.session.presets().clone;
    let slot = clone.active();
    // The command rewrites W, H, the angle and the flips to their defaults, so any difference counts, however small
    // (`is_identity` allows 1e-9 and takes 360 degrees for none).
    let resets = slot.scale != [100.0, 100.0] || slot.rotation != 0.0 || slot.flip_h || slot.flip_v;
    MenuFacts { active: clone.active, resets, overlay: OVERLAY_KEYS.map(|(_, read)| read(&clone.overlay)) }
}

/// Whether each entry can run and is checked now: the same with no document open.
fn menu_states(facts: &MenuFacts) -> Vec<(CommandRef, CommandState)> {
    let mut out: Vec<_> = (0..photocraft_engine::presets::clone_source::SLOTS)
        .map(|i| (source_command(i), CommandState::new().enabled(true).checked(facts.active == i)))
        .collect();
    out.push((reset_command(), CommandState::new().enabled(facts.resets)));
    out.extend(OVERLAY_KEYS.iter().zip(facts.overlay).map(|((key, _), on)| (overlay_command(key), CommandState::new().enabled(true).checked(on))));
    out
}

/// [`menu_states`], derived from what it reads.
pub(crate) fn menu_source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = menu_facts(app);
    crate::app::framework::derived_states(app, name, &facts, || menu_states(&facts))
}

/// Runs the row `command` when it is an overlay row of this menu, and reports whether it is. The other rows are engine
/// commands the framework runs as they are. An unknown `setting` goes to the status line.
pub(crate) fn menu_run(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    if command.id != TOGGLE_OVERLAY {
        return false;
    }
    let overlay = &app.session.presets().clone.overlay;
    let setting = command.params.get("setting").and_then(Value::as_str);
    match OVERLAY_KEYS.iter().find(|(key, _)| Some(*key) == setting) {
        Some((key, read)) => {
            let now = !read(overlay);
            run(app, OVERLAY, json!({ *key: now }));
        }
        None => {
            app.ui.status = tl!("The parameter `setting` is missing or none of show, clipped, autoHide, invert.").to_owned();
            app.ui.status_error = true;
        }
    }
    true
}
