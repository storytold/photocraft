//! Exposure's presets in Image › Adjustments and the adjustment layer's Properties panel.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft::behavior::{EditEvent, EditEvents, Mixed};
use craft::imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords};
use craft::ui::contract::{Bind, Entry, Show as _, ShowContainer as _, Tracked};
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use egui::{Id, Ui};
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_engine::DocState;

use super::AdjustValue;
use crate::PhotocraftApp;

/// Exposure compensation in stops, with neutral offset and gamma.
const STOPS: [f64; 5] = [0.0, -2.0, -1.0, 1.0, 2.0];
const CUSTOM: usize = STOPS.len();

// Only manual labels need storage. A preset is derived from the adjustment.
type ManualLayers = HashMap<u64, HashSet<LayerId>>;

pub(crate) struct Position {
    key: Id,
    row: u64,
    next: u64,
}

fn position(st: &Tracked<DocState>) -> Option<Position> {
    Some(Position { key: Id::unique(("exposure-preset-history", st.source())), row: st.history.row_id(st.history.past_len())?, next: st.history.next_row_id() })
}

pub(crate) fn current(app: &PhotocraftApp) -> Option<Position> {
    position(app.session.active_tracked()?)
}

/// Jobs may finish after a tab switch. Record each document's source row
/// before polling, then match it by document and history identity.
pub(crate) fn before_jobs(app: &PhotocraftApp) -> Vec<(DocId, Position)> {
    if !app.session.has_jobs() {
        return Vec::new();
    }
    app.session.documents().iter().filter_map(|st| Some((st.doc.id, position(st)?))).collect()
}

pub(crate) fn after_jobs(app: &PhotocraftApp, sources: Vec<(DocId, Position)>) {
    for (id, from) in sources {
        if let Some(st) = app.session.tracked(id) {
            inherit_row(app, st, from);
        }
    }
}

/// A non-linear edit can put former redo rows between its source and its result.
/// Carry the source labels when the command records a row, even with Properties hidden.
pub(crate) fn inherit(app: &PhotocraftApp, from: Option<Position>) {
    if let (Some(st), Some(from)) = (app.session.active_tracked(), from) {
        inherit_row(app, st, from);
    }
}

fn inherit_row(app: &PhotocraftApp, st: &Tracked<DocState>, from: Position) {
    let Some(Position { key, row, .. }) = position(st) else { return };
    if from.key != key || row < from.next {
        return;
    }
    let Some(last_before) = st.history.recorded_before() else { return };
    app.ctx().data_mut(|data| {
        let labels = data.get_temp_mut_or_default::<ManualLayers>(key);
        if let Some(mut manual) = labels.get(&from.row).cloned() {
            // Scripts can record several undoable edits in one invocation. Walk
            // only the new rows, stopping inheritance on the first changed value.
            let end = st.history.past_len();
            let mut start = end;
            while start > 0 && st.history.row_id(start - 1).is_some_and(|id| id >= from.next) {
                start -= 1;
            }
            let before = if start == end { Some(last_before) } else { st.history.row_of(from.row).and_then(|i| st.history.row_doc(i, &st.doc)) };
            if let Some(mut before) = before {
                for i in start..=end {
                    let (Some(id), Some(after)) = (st.history.row_id(i), st.history.row_doc(i, &st.doc)) else { break };
                    manual.retain(|&layer| {
                        matches!((before.layer(layer), after.layer(layer)), (Some(a), Some(b))
                            if matches!((&a.content, &b.content), (LayerContent::Adjustment(x), LayerContent::Adjustment(y)) if x == y))
                    });
                    if manual.is_empty() {
                        break;
                    }
                    labels.entry(id).or_insert_with(|| manual.clone());
                    before = after;
                }
            }
        }
        if labels.len() > st.history.past_len() + 1 {
            let kept: HashSet<_> = st.history.kept_ids().collect();
            labels.retain(|id, _| kept.contains(id));
        }
    });
}

pub(crate) fn is_manual(app: &PhotocraftApp, layer: LayerId) -> bool {
    let Some(Position { key, row, .. }) = current(app) else { return false };
    app.ctx().data_mut(|data| data.get_temp_mut_or_default::<ManualLayers>(key).get(&row).is_some_and(|layers| layers.contains(&layer)))
}

pub(crate) fn remember(app: &PhotocraftApp, layer: LayerId, manual: bool) {
    let Some(Position { key, row, .. }) = current(app) else { return };
    app.ctx().data_mut(|data| {
        let labels = data.get_temp_mut_or_default::<ManualLayers>(key);
        if manual {
            labels.entry(row).or_default().insert(layer);
        } else if let Some(layers) = labels.get_mut(&row) {
            layers.remove(&layer);
        }
    });
}

fn value(values: Vec<f64>, manual: bool) -> AdjustValue {
    AdjustValue::Exposure { values, manual }
}

pub(super) fn show_menu(ui: &mut Ui, values: &mut Vec<f64>, manual: &mut bool) -> EditEvents<AdjustValue> {
    let active = if *manual { CUSTOM } else { STOPS.iter().position(|&stops| *values == [stops, 0.0, 1.0]).unwrap_or(CUSTOM) };
    let entries = [
        Entry::new(0, tl!("Default")),
        Entry::new(1, tl!("−2 EV")),
        Entry::new(2, tl!("−1 EV")),
        Entry::new(3, tl!("+1 EV")),
        Entry::new(4, tl!("+2 EV")),
        Entry::new(CUSTOM, tl!("Custom")),
    ];
    let mut edit = EditEvents::new();
    let _ = Field::new(tl!("Preset")).show(ui, |ui, _| {
        let menu = Select::new(tl!("Preset"), Bind::given(active), &entries).show(ui);
        if let Some(&index) = menu.events.committed() {
            let (next, manual_next) = match STOPS.get(index) {
                Some(&stops) => (vec![stops, 0.0, 1.0], false),
                None => (values.clone(), true),
            };
            if *values != next || *manual != manual_next {
                let before = value(std::mem::replace(values, next.clone()), std::mem::replace(manual, manual_next));
                edit.push(EditEvent::set(Mixed::Same(before), value(next, manual_next), Arc::from(tl!("Preset")), None));
            }
        }
    });
    edit
}

pub(super) fn show(ui: &mut Ui, values: &mut Vec<f64>, manual: &mut bool, context: AdjustContext) -> EditEvents<AdjustValue> {
    let mut edit = show_menu(ui, values, manual);
    let fields = AdjustField::exposure(&Env::of(ui).words::<AdjustWords>());
    let sliders = AdjustSliders::new("Exposure", &fields, Bind::bound(values)).context(context).show(ui);
    if sliders.events.committed().is_some() {
        *manual = true;
    }
    edit.extend(sliders.events.map(|values| value(values, true)));
    edit
}
