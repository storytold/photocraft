//! #27780: Select Layer Above / Below / Top / Bottom and Add Layer Above / Below to Selection step through the Layers
//! panel's rows. While the filter deselects what it hides ([`settle`](super::settle)), a step onto an unlisted row would
//! be undone at once and the next one would start over from no layer, so these commands follow the listed rows instead,
//! wrapping at the ends as the engine's do. A layer inside a closed group is a row of its own where the filtered panel
//! lists it (every type but Artboard and Group).

use craft::layers::ui::tree::LayerTree as _;
use photocraft_doc::LayerId;
use photocraft_engine::EngineError;
use photocraft_engine::layer_nav_cmds::{panel_rows, row_of, rows_with_closed_groups};
use serde_json::{Value, json};

use crate::PhotocraftApp;

#[derive(Clone, Copy)]
enum Step {
    Above,
    Below,
    Top,
    Bottom,
}

/// The step and whether it adds to the selection, for a navigation command.
fn step_of(id: &str) -> Option<(Step, bool)> {
    Some(match id {
        "layer.selectAbove" => (Step::Above, false),
        "layer.selectBelow" => (Step::Below, false),
        "layer.selectTop" => (Step::Top, false),
        "layer.selectBottom" => (Step::Bottom, false),
        "layer.addAboveToSelection" => (Step::Above, true),
        "layer.addBelowToSelection" => (Step::Below, true),
        _ => return None,
    })
}

/// The listed row a navigation command goes to, and whether every listed row is selected already.
fn target(app: &PhotocraftApp, step: Step) -> Option<(LayerId, bool)> {
    let filter = super::listing(&app.ui);
    let st = app.session.active()?;
    // The filtered panel opens closed groups to list a match inside one, except under the Artboard and Group types.
    let rows = if filter.lists_closed_contents() { rows_with_closed_groups(&st.doc) } else { panel_rows(&st.doc) };
    let tree = crate::panels::layers_tree::PhotoLayers::new(app, st, filter, false, None);
    let listed: Vec<usize> = (0..rows.len()).filter(|&row| tree.listed(&rows[row], filter)).collect();
    let (&first, &last) = (listed.first()?, listed.last()?);
    // The row the active layer is on, or the row of the group that holds it while the group is collapsed.
    let current = st.active_layer.and_then(|active| row_of(&st.doc, &rows, active));
    let row = match (step, current) {
        (Step::Top, _) | (Step::Above, None) => first,
        (Step::Bottom, _) | (Step::Below, None) => last,
        (Step::Above, Some(at)) => listed.iter().rev().copied().find(|row| *row < at).unwrap_or(last),
        (Step::Below, Some(at)) => listed.iter().copied().find(|row| *row > at).unwrap_or(first),
    };
    let full = listed.iter().all(|row| st.is_layer_selected(rows[*row]));
    Some((rows[row], full))
}

/// Run the navigation command `id` on the listed rows while the filter deselects what it hides: a `layer.select` of
/// the row, or an add of it. `None` for any other command, with no such filter, with parameters (the engine refuses
/// them) or with no listed row, which the engine's own command handles.
pub(crate) fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, EngineError>> {
    let (step, add) = step_of(id)?;
    if !super::settle::deselects(super::listing(&app.ui))
        || params.as_object().is_some_and(|fields| !fields.is_empty())
        || !(params.is_null() || params.is_object())
    {
        return None;
    }
    let (layer, full) = target(app, step)?;
    // An action being recorded keeps the navigation command, which plays on any document, not a select of this layer.
    let recording = app.session.recording.target.take();
    let steps = app.session.journal.len();
    let mut failed = None;
    // Adding stops once every listed row is selected, as the engine's does with every row.
    if !(add && full) {
        let params = json!({"layer": layer.0, "mode": if add { "add" } else { "replace" }});
        failed = crate::menus::development::without_steps(app, |app| app.run_typed("layer.select", params)).err();
    }
    if failed.is_none() {
        app.session.record_shell_step(id, &json!({}));
    }
    if let Some(recording) = recording {
        app.session.journal.truncate(steps);
        if failed.is_none() {
            app.session.journal.push((id.to_string(), json!({})));
        }
        app.session.recording.target = Some(recording);
    }
    if let Some(error) = failed {
        return Some(Err(error));
    }
    let st = app.session.active()?;
    Some(Ok(json!({"layer": st.active_layer.map(|l| l.0), "selected": st.selected_layers().iter().map(|l| l.0).collect::<Vec<_>>()})))
}
