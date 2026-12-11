//! Exposure's presets in Image › Adjustments and the adjustment layer's Properties panel.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft::behavior::{EditEvent, EditEvents, Mixed};
use craft::imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords};
use craft::ui::contract::{Bind, Entry, Show as _, ShowContainer as _};
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use egui::{Id, Ui};
use photocraft_doc::{Adjustment, LayerContent, LayerId};

use super::AdjustValue;
use crate::PhotocraftApp;

/// Exposure compensation in stops, with neutral offset and gamma.
const STOPS: [f64; 5] = [0.0, -2.0, -1.0, 1.0, 2.0];
const CUSTOM: usize = STOPS.len();

fn history_key(source: u64, layer: LayerId) -> Id {
    Id::unique(("exposure-preset-history", source, layer))
}

fn record(st: &photocraft_engine::DocState, labels: &mut HashMap<u64, bool>, id: u64, manual: bool) {
    if labels.insert(id, manual).is_none() && !st.history.is_cleared() && labels.len() > st.history.row_ids().count() {
        let retained: HashSet<_> = st.history.row_ids().collect();
        labels.retain(|id, _| retained.contains(id));
    }
}

/// The label associated with these settings. Unrelated history steps can inherit the label
/// while the settings on this layer stay the same.
pub(crate) fn is_manual(app: &PhotocraftApp, ui: &Ui, layer: LayerId, adjustment: &Adjustment) -> bool {
    let Some(st) = app.session.active_tracked() else { return false };
    let key = history_key(st.source(), layer);
    ui.data_mut(|data| {
        let labels = data.get_temp_mut_or_default::<HashMap<u64, bool>>(key);
        if labels.is_empty() {
            return false;
        }
        let current = st.history.past_len();
        let manual = (0..=current)
            .rev()
            .take_while(|&row| {
                row == current
                    || st.history.state(row).is_some_and(|doc| {
                        doc.layer(layer).is_some_and(|layer| matches!(&layer.content, LayerContent::Adjustment(value) if value == adjustment))
                    })
            })
            .find_map(|row| labels.get(&st.history.row_id(row)?).copied())
            .unwrap_or(false);
        if manual && let Some(id) = st.history.row_id(current) {
            record(st, labels, id, true);
        }
        manual
    })
}

/// Remember whether a Properties edit chose a preset or entered the same values manually.
pub(crate) fn remember(app: &PhotocraftApp, ui: &Ui, layer: LayerId, manual: bool) {
    let Some(st) = app.session.active_tracked() else { return };
    let Some(current) = st.history.row_id(st.history.past_len()) else { return };
    ui.data_mut(|data| {
        let labels = data.get_temp_mut_or_default::<HashMap<u64, bool>>(history_key(st.source(), layer));
        record(st, labels, current, manual);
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
