//! The Clone Source panel: five source slots, the slot's offset, scale, rotation and flips, and the overlay options.
//! Every edit is a `cloneSource.*` engine command.

use craft::behavior::{EditEvent, GestureId, Mixed};
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::{Field, FieldGroup, SliderField};
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Env, LengthUnits, UnitKind, WordSet as _, WordsOverride, with_env};
use craft::ui::text::{LinkMode, LinkedFields, LinkedWords, NumberField};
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
        // Equal mode matches `cloneSource.set` (typing into either linked field sets both to that value), while
        // keeping the existing "Maintain aspect ratio" tooltip/accessible name and letting `cloneSource.set` handle
        // link toggles via `edit_target`.
        let mut words = (*Env::of(ui).words::<LinkedWords>()).clone();
        words.same_values = words.keep_ratio.clone();
        let out = with_env(
            ui,
            |o| o.words = Some(WordsOverride::Overlay(words.rows())),
            |ui| {
                LinkedFields::new(tl!("Size"), Bind::bound(&mut size), Bind::bound(&mut linked))
                    .mode(LinkMode::Equal)
                    .captions(["W", "H"])
                    .range(1.0..=400.0)
                    .decimals(1)
                    .edit_target((cs.active, shown_linked))
                    .show(ui)
            },
        );
        if let Some((event, new)) = out.edit.events.iter().rev().find_map(|e| Some((e, e.landed()?))) {
            let gesture = out.edit.events.last().and_then(EditEvent::id);
            let new_w = new[0].same().copied().flatten();
            let new_h = new[1].same().copied().flatten();
            let w_changed = new_w.is_some_and(|v| (v - w).abs() > 1e-9);
            let h_changed = new_h.is_some_and(|v| (v - h).abs() > 1e-9);
            if matches!(event, EditEvent::Cancel { .. })
                && shown_linked
                && (w_changed || h_changed)
                && let (Some(new_w), Some(new_h)) = (new_w, new_h)
            {
                // Cancelling a linked edit (Escape) restores the gesture's starting pair as given rather than
                // letting `cloneSource.set` copy one axis to the other (#35533).
                set = Some((json!({"width": new_w, "height": new_h}), gesture));
            } else if w_changed && let Some(new_w) = new_w {
                set = Some((json!({"width": new_w}), gesture));
            } else if h_changed && let Some(new_h) = new_h {
                set = Some((json!({"height": new_h}), gesture));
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
