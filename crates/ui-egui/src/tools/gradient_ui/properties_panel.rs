//! The Gradient section of Properties and of the Gradient Editor panel for a gradient fill layer: the framework's
//! stop editor and fill rows over the layer's fill.
//!
//! The selected stop is shared with the live canvas overlay ([`super::live_overlay::shared_selection`]): a click in
//! either place selects the same stop in both.

use std::sync::Arc;

use craft::behavior::{EditEvent, EditEvents, Mixed};
use craft::color_ui::ui::gradient::GradientEditor;
use craft::draw::ui::gradient::{GradientFill, GradientFillWords, GradientStyle};
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::runtime::env::{Env, UnitKind, with_env};
use craft::ui::sections::Section;
use craft::ui::text::NumberField;
use craft::ui::value_drag::AngleDial;
use photocraft_doc::Layer;
use serde_json::json;

use super::live_overlay::{held_selection, removed_stop, set_shared_selection};
use super::{cmds, edit_stop_color, edited_fill, fill_of, stops};
use crate::PhotocraftApp;

/// The range of the Angle rows, in degrees.
const ANGLE_RANGE: std::ops::RangeInclusive<f64> = -180.0..=180.0;
/// The range of the Scale field, in percent (Photoshop's).
const SCALE_RANGE: std::ops::RangeInclusive<f64> = 10.0..=150.0;

#[cfg(test)]
thread_local! {
    static TEST_GESTURE_TRACE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_GESTURE_PHASE: std::cell::RefCell<&'static str> = const { std::cell::RefCell::new("unlabeled") };
    static TEST_GESTURE_SCENARIO: std::cell::RefCell<&'static str> = const { std::cell::RefCell::new("unspecified") };
    static TEST_GESTURE_TRACE_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn clear_test_gesture_trace() {
    TEST_GESTURE_TRACE.with(|trace| trace.borrow_mut().clear());
    TEST_GESTURE_TRACE_ENABLED.with(|enabled| enabled.set(true));
}

#[cfg(test)]
pub(super) fn set_test_gesture_phase(phase: &'static str) {
    TEST_GESTURE_PHASE.with(|current| *current.borrow_mut() = phase);
}

#[cfg(test)]
pub(super) fn set_test_gesture_scenario(scenario: &'static str) {
    TEST_GESTURE_SCENARIO.with(|current| *current.borrow_mut() = scenario);
}

#[cfg(test)]
pub(super) fn take_test_gesture_trace() -> Vec<String> {
    TEST_GESTURE_TRACE_ENABLED.with(|enabled| enabled.set(false));
    TEST_GESTURE_TRACE.with(|trace| std::mem::take(&mut *trace.borrow_mut()))
}

#[cfg(test)]
fn record_test_gesture_frame(frame: String) {
    if TEST_GESTURE_TRACE_ENABLED.with(std::cell::Cell::get) {
        TEST_GESTURE_SCENARIO.with(|scenario| {
            TEST_GESTURE_PHASE.with(|phase| {
                TEST_GESTURE_TRACE.with(|trace| trace.borrow_mut().push(format!("scenario={} phase={} {frame}", *scenario.borrow(), *phase.borrow())));
            });
        });
    }
}

/// `events` of one field as events of the whole fill: each carried value is `base` with the field set by `set`.
fn lift<T>(events: EditEvents<T>, base: &GradientFill, set: impl Fn(&mut GradientFill, T)) -> EditEvents<GradientFill> {
    events.map(|field| {
        let mut fill = base.clone();
        set(&mut fill, field);
        fill
    })
}

/// Adds `lifted` to the pass's `events`.
fn absorb(events: &mut EditEvents<GradientFill>, lifted: EditEvents<GradientFill>) {
    for event in lifted.iter() {
        events.push(event.clone());
    }
}

fn panel_echo<'a>(
    echo: &'a Option<(photocraft_doc::DocId, photocraft_doc::LayerId, GradientFill, GradientFill)>,
    document: photocraft_doc::DocId,
    layer: photocraft_doc::LayerId,
    committed: &GradientFill,
    params: &serde_json::Value,
) -> Option<&'a GradientFill> {
    let (echo_document, echo_layer, before, echoed) = echo.as_ref()?;
    (*echo_document == document && *echo_layer == layer && before == committed && stops::value_params(committed, echoed) == *params).then_some(echoed)
}

/// The Gradient section for `layer`. An edit is one `gradient.fill.set` on commit, and only for the fields it changed. A
/// drag in progress previews through `LiveGradient::panel` and is dropped on cancel. The editor reads no input in a second
/// pass of a frame, so the events kept from the pass that did are applied once.
pub(super) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(fill) = fill_of(layer) else { return };
    let Some(state) = app.session.active() else { return };
    let (document, revision) = (state.doc.id, state.revision);
    let committed = stops::fill_value(fill);
    let preview = app.gradient.panel_in_document(document).filter(|(id, _)| *id == layer.id);
    let value = match &preview {
        Some((_, params)) => {
            // Reuse the editor's exact Update echo while this preview is current. The document command parameters
            // cannot preserve ColorStop tags, so reconstructing an Alt-copy or tear-off preview renumbers them and
            // the editor interprets its own echo as an external host change on the next pass.
            panel_echo(&app.gradient.panel_value, document, layer.id, &committed, params)
                .cloned()
                .or_else(|| {
                    let shown = app.session.active().and_then(|st| edited_fill(app, layer, st.doc.bounds(), cmds::SET, params));
                    shown.map(|f| stops::fill_value(&f))
                })
                .unwrap_or_else(|| committed.clone())
        }
        None => committed.clone(),
    };
    #[cfg(test)]
    let input_preview_stops = preview.as_ref().and_then(|(_, params)| params.get("stops")).and_then(serde_json::Value::as_array).map(Vec::len);

    // The editor applies a sampled colour to the stop shared with the canvas overlay.
    let owner = ("gradient-fill", layer.id.0);
    let sampled = crate::screen_picker::take(app, owner);
    let mut events: Vec<EditEvent<GradientFill>> = Vec::new();
    let mut requested = None;
    let mut pick = None;
    #[cfg(test)]
    let mut stop_editor_events = Vec::new();
    #[cfg(test)]
    let mut stop_editor_pass = 0;
    let mut selection = held_selection(ui.ctx(), document, layer.id, &value.stops, revision);
    #[cfg(test)]
    let selection_before = selection;
    let properties_salt = egui::Id::unique(("gradient-properties", document, layer.id.0));
    with_env(
        ui,
        |set| set.id_salt = Some(properties_salt),
        |ui| {
            // The body can run twice in a pass; only the run that read the input has events, and they are kept.
            let _ = Section::new(tl!("Gradient").to_string()).show(ui, |ui, _| {
                let now = value.clone();
                let mut pass = EditEvents::<GradientFill>::new();
                let mut editor = GradientEditor::new(tl!("Gradient").to_string(), Bind::given(now.stops.clone())).shared_selection(Bind::bound(&mut selection));
                if let Some(color) = sampled {
                    editor = editor.sampled(color);
                }
                let stops_out = editor.show(ui);
                #[cfg(test)]
                {
                    if TEST_GESTURE_TRACE_ENABLED.with(std::cell::Cell::get) {
                        stop_editor_pass += 1;
                        let pass_events: Vec<String> = stops_out
                            .edit
                            .events
                            .iter()
                            .map(|event| match event {
                                EditEvent::Begin { .. } => "Begin".to_owned(),
                                EditEvent::Set { after, .. } => format!("Set(stops={})", after.color.len()),
                                EditEvent::Update { value, .. } => format!("Update(stops={})", value.color.len()),
                                EditEvent::Commit { after, .. } => format!("Commit(stops={})", after.color.len()),
                                EditEvent::Cancel { reason, .. } => format!("Cancel({reason:?})"),
                                _ => "Other".to_owned(),
                            })
                            .collect();
                        if !pass_events.is_empty() {
                            stop_editor_events.push(format!("section_pass_{stop_editor_pass}:{pass_events:?}"));
                        }
                    }
                }
                absorb(&mut pass, lift(stops_out.edit.events, &now, |fill, stops| fill.stops = stops));
                if stops_out.color_requested.is_some() {
                    requested = stops_out.color_requested;
                }
                if stops_out.screen_pick.is_some() {
                    pick = stops_out.screen_pick;
                }

                let words = Env::of(ui).words::<GradientFillWords>();
                Text::new(words.options.clone()).show(ui);
                Row::new().show(ui, |ui, _| {
                    Text::new(words.style.clone()).show(ui);
                    let entries: Vec<Entry<GradientStyle>> =
                        GradientStyle::ALL.iter().map(|style| Entry::new(*style, style.label(&words)).icon(style.icon())).collect();
                    let style_pick = Segmented::new(words.style.clone(), Bind::given(now.style), &entries).show(ui);
                    absorb(&mut pass, lift(style_pick.events, &now, |fill, style| fill.style = style));
                });
                Row::new().show(ui, |ui, _| {
                    Text::new(words.angle.clone()).show(ui);
                    let dial = AngleDial::new(Bind::given(now.angle)).label(words.angle.clone()).range(ANGLE_RANGE).show(ui);
                    absorb(&mut pass, lift(dial.events, &now, |fill, angle| fill.angle = angle));
                    let field = NumberField::new(words.angle.clone(), Bind::given(Some(now.angle))).unit_kind(UnitKind::Degrees).range(ANGLE_RANGE).show(ui);
                    absorb(&mut pass, lift(field.edit.events.filter_map(|angle| angle), &now, |fill, angle| fill.angle = angle));
                });
                Row::new().show(ui, |ui, _| {
                    Text::new(words.scale.clone()).show(ui);
                    let field = NumberField::new(words.scale.clone(), Bind::given(Some(now.scale * 100.0))).range(SCALE_RANGE).unit("%").show(ui);
                    absorb(&mut pass, lift(field.edit.events.filter_map(|percent| percent), &now, |fill, percent| fill.scale = percent / 100.0));
                });
                Row::new().show(ui, |ui, _| {
                    let reverse = Checkbox::new(Bind::given(now.reverse)).label(words.reverse.clone()).show(ui);
                    absorb(&mut pass, lift(reverse.events, &now, |fill, on| fill.reverse = on));
                    let dither = Checkbox::new(Bind::given(now.dither)).label(words.dither.clone()).show(ui);
                    absorb(&mut pass, lift(dither.events, &now, |fill, on| fill.dither = on));
                });
                let align = Checkbox::new(Bind::given(now.align)).label(words.align.clone()).show(ui);
                absorb(&mut pass, lift(align.events, &now, |fill, on| fill.align = on));
                let reset = Button::new(words.reset_alignment.clone()).enabled(now.offset != craft::behavior::kurbo::Vec2::ZERO).show(ui);
                if clicked(&reset) {
                    let mut centred = now.clone();
                    centred.offset = craft::behavior::kurbo::Vec2::ZERO;
                    pass.push(EditEvent::set(Mixed::Same(now.clone()), centred, Arc::from(words.reset_alignment.as_str()), None));
                }
                if pass.iter().next().is_some() {
                    events = pass.iter().cloned().collect();
                }
            });
        },
    );
    // Update carries a proposed preview; advance from the value this panel displayed so each drag frame compares its
    // incoming preview to the one the user just saw. Set and Commit carry their own gesture baseline below.
    let mut previous = value.stops.clone();
    let mut removed = false;
    for event in &events {
        match event {
            EditEvent::Set { before, after, .. } | EditEvent::Commit { before, after, .. } => {
                if let Some(before) = before.same() {
                    removed |= removed_stop(&before.stops, &after.stops);
                }
                previous = after.stops.clone();
            }
            EditEvent::Update { value, .. } => {
                removed |= removed_stop(&previous, &value.stops);
                previous = value.stops.clone();
            }
            _ => {}
        }
    }
    if removed {
        selection = None;
    }
    for event in &events {
        match event {
            EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => {
                app.gradient.panel = None;
                app.gradient.panel_value = None;
                let mut params = stops::value_params(&committed, after);
                if params.as_object().is_some_and(|fields| !fields.is_empty()) {
                    params["layer"] = json!(layer.id.0);
                    let _ = app.run(cmds::SET, params);
                }
            }
            EditEvent::Update { value, .. } => {
                let params = stops::value_params(&committed, value);
                app.gradient.panel = Some((document, layer.id, params));
                app.gradient.panel_value = Some((document, layer.id, committed.clone(), value.clone()));
            }
            EditEvent::Cancel { .. } => {
                app.gradient.panel = None;
                app.gradient.panel_value = None;
            }
            _ => {}
        }
    }
    #[cfg(test)]
    let color_requested = requested.is_some();
    if let Some(requested) = requested {
        app.gradient.panel = None;
        app.gradient.panel_value = None;
        edit_stop_color(app, layer.id, requested.index);
    }
    if let Some(gesture) = pick {
        crate::screen_picker::hold(app, ui.ctx(), owner, gesture);
    }

    #[cfg(test)]
    {
        if TEST_GESTURE_TRACE_ENABLED.with(std::cell::Cell::get) {
            let (pointer, primary_down, modifiers) =
                ui.ctx().input(|input| (input.pointer.interact_pos(), input.pointer.button_down(egui::PointerButton::Primary), input.modifiers));
            let preview_stops = app
                .gradient
                .panel_in_document(document)
                .filter(|(id, _)| *id == layer.id)
                .and_then(|(_, params)| params.get("stops"))
                .and_then(serde_json::Value::as_array)
                .map(Vec::len);
            record_test_gesture_frame(format!(
                "pointer={pointer:?} primary_down={primary_down} modifiers={modifiers:?} properties_salt={properties_salt:?} target=document:{document:?}/layer:{} origin=GradientEditor events={stop_editor_events:?} color_request={color_requested} selection_before={selection_before:?} selection_after={selection:?} input_preview_stop_count={input_preview_stops:?} output_preview_stop_count={preview_stops:?}",
                layer.id.0,
            ));
        }
    }

    let current_stops = displayed_stops(app, layer, &value.stops);
    let current_revision = app.session.active().map_or(revision, |state| state.revision);
    set_shared_selection(ui.ctx(), document, layer.id, selection, &current_stops, current_revision);
}

/// The committed or Properties-preview stops after this pass, so the shared selection is validated against the same
/// value both editors are showing.
fn displayed_stops(
    app: &PhotocraftApp,
    layer: &Layer,
    fallback: &craft::color_ui::ui::gradient::GradientStops,
) -> craft::color_ui::ui::gradient::GradientStops {
    let Some(state) = app.session.active() else { return fallback.clone() };
    let Some(current_layer) = state.doc.layer(layer.id) else { return fallback.clone() };
    let Some(committed) = fill_of(current_layer) else { return fallback.clone() };
    let fill = app
        .gradient
        .panel_in_document(state.doc.id)
        .filter(|(id, _)| *id == layer.id)
        .and_then(|(_, params)| edited_fill(app, current_layer, state.doc.bounds(), cmds::SET, params))
        .unwrap_or_else(|| committed.clone());
    stops::of_fill(&fill)
}

#[cfg(test)]
mod echo_tests {
    use super::*;

    #[test]
    fn a_panel_echo_does_not_cross_documents_with_the_same_layer_and_values() {
        let document = photocraft_doc::DocId(1);
        let other_document = photocraft_doc::DocId(2);
        let layer = photocraft_doc::LayerId(7);
        let committed = GradientFill::new(craft::color_ui::ui::gradient::GradientStops::default());
        let echo = Some((document, layer, committed.clone(), committed.clone()));

        assert!(panel_echo(&echo, document, layer, &committed, &json!({})).is_some());
        assert!(panel_echo(&echo, other_document, layer, &committed, &json!({})).is_none());
    }
}
