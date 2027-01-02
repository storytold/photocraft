//! The controls of Dynamic Text: the toggle in the type task bar and the Type options bar, and the Properties section
//! with its layouts, its spacing and Release. All of them read the target type layer and run the `type.dynamicText.*` commands on it.

use craft::behavior::IconId;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_doc::text::{DynamicLayout, DynamicText};

use super::defaults::{target, target_text};
use super::editing::edit_home;
use super::{PhotocraftApp, json};

const BLOCK: &str = "type.dynamicText.block";
const OFF: &str = "type.dynamicText.off";
const RELEASE: &str = "type.dynamicText.release";

/// The target type layer's layout; `None` for ordinary type and without a target.
fn shown(app: &PhotocraftApp) -> Option<DynamicText> {
    target_text(app)?.dynamic
}

/// Whether the target can be switched on, or off again. Mask type stays as it is typed.
fn available(app: &PhotocraftApp) -> bool {
    can_run(app, if shown(app).is_some() { OFF } else { BLOCK })
}

/// Whether the command `id` can run on the target.
fn can_run(app: &PhotocraftApp, id: &str) -> bool {
    let here = app.ui.text_edit.as_ref().is_none_or(|ed| !ed.mask && edit_home(app, ed) == app.session.active_index());
    here && target(app).is_some() && crate::menus::is_enabled(app, id)
}

/// Runs `id` on the target layer; a refusal goes to the status bar.
fn run(app: &mut PhotocraftApp, id: &str, mut params: serde_json::Value) {
    let Some((layer, _)) = target(app) else { return };
    params["layer"] = json!(layer);
    if let Some(ed) = &app.ui.text_edit {
        // One history state with the typing, so Cancel takes both back.
        params["coalesce"] = json!(ed.session);
    }
    if let Err(e) = app.run(id, params) {
        refused(app, e);
    }
}

fn refused(app: &mut PhotocraftApp, why: String) {
    app.ui.status = why;
    app.ui.status_error = true;
}

/// Runs `id` as a history state of its own: a text edit in progress is committed first.
fn run_after_edit(app: &mut PhotocraftApp, id: &str) {
    let Some((layer, _)) = target(app) else { return };
    if app.ui.text_edit.is_none() {
        run(app, id, json!({}));
        return;
    }
    // Refused first, so the edit goes on when the command cannot run.
    if let Err(e) = app.session.precheck(id, &json!({"layer": layer})) {
        return refused(app, e.to_string());
    }
    super::editing::commit(app);
    // Committing an emptied layer deletes it, and another type layer can be active then.
    if app.ui.text_edit.is_none() && target(app).is_some_and(|(now, _)| now == layer) {
        run(app, id, json!({}));
    }
}

fn switch(app: &mut PhotocraftApp, on: bool) {
    run(app, if on { BLOCK } else { OFF }, json!({}));
}

/// The Dynamic Text toggle: on while the target type layer is Dynamic Text, greyed without one.
pub(super) fn toggle(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let on = shown(app).is_some();
    let name = tl!("Dynamic Text");
    let button = ToggleButton::new(name, Bind::given(on))
        .icon(IconId::new(crate::icons::TYPE_DYNAMIC))
        .icon_only()
        .tooltip(tl!("Fit each line of text to the width of its box"))
        .enabled(available(app))
        .show(ui);
    if button.events.committed().is_some() {
        switch(app, !on);
    }
}

/// The Properties section: Dynamic fit, Release, the layouts, and the spacing of a Block layer.
pub(super) fn section(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if target_text(app).is_none() {
        return;
    }
    let (now, enabled) = (shown(app), available(app));
    let (can_block, can_release) = (can_run(app, BLOCK), can_run(app, RELEASE));
    // A number typed for one layer is not committed to the next one selected.
    let edited =
        (app.session.active_tracked().map(|st| st.source()), target(app).map(|(layer, _)| layer), app.ui.text_edit.as_ref().map(|ed| ed.session.as_str()));
    let edit_target = egui::Id::unique("photocraft.dynamic-text.spacing").with(edited);
    let mut alert: Option<RangeAlert> = None;
    let mut changes = Vec::new();
    let mut switched = false;
    let mut own_step = None;
    super::panel::page_section(ui, "dynamic_text", tl!("Dynamic Text"), |ui| {
        Row::new().show(ui, |ui, _| {
            let fit = Checkbox::new(Bind::given(now.is_some())).label(tl!("Dynamic fit")).enabled(enabled).show(ui);
            switched = fit.events.committed().is_some();
            let release = Button::new(tl!("Release")).tooltip(tl!("Make the fitted lines ordinary type that looks the same")).enabled(can_release).show(ui);
            if release.response.clicked() {
                own_step = Some(RELEASE);
            }
        });
        // Only the layouts the text engine draws have a button.
        let layouts = [Entry::new(Some(DynamicLayout::Block), tl!("Block"))];
        let layout = now.map(|d| d.layout);
        let picked = Field::new(tl!("Layout"))
            .show(ui, |ui, _| Segmented::optional(tl!("Layout"), Bind::given(layout), &layouts).enabled(can_block).show(ui).value().copied().flatten());
        if picked.inner.flatten().is_some_and(|l| Some(l) != layout) {
            own_step = Some(BLOCK);
        }
        let Some(d) = now.filter(|d| d.layout == DynamicLayout::Block) else { return };
        let rows = [
            (tl!("Word spacing"), "wordSpacing", d.word_spacing, DynamicText::WORD_SPACING_MIN, DynamicText::WORD_SPACING_MAX),
            (tl!("Line spacing"), "lineSpacing", d.line_spacing, DynamicText::LINE_SPACING_MIN, DynamicText::LINE_SPACING_MAX),
        ];
        FieldGroup::new(tl!("Dynamic Text")).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            for (label, key, value, min, max) in rows {
                let percent = |v: f32| f64::from(v) * 100.0;
                let field = Field::new(label).show(ui, |ui, _| {
                    NumberField::new(label, Bind::given(Some(percent(value).round())))
                        .range(percent(min)..=percent(max))
                        .whole_only(true)
                        .unit("%")
                        .commit_typed(true)
                        .edit_target(edit_target.with(key))
                        .enabled(enabled)
                        .show(ui)
                });
                let Some(out) = field.inner else { continue };
                if let Some(Some(v)) = out.edit.events.committed() {
                    changes.push(json!({ (key): v }));
                }
                alert = out.out_of_range.or(alert.take());
            }
        });
    });
    // A spacing field can commit when the user clicks Release or switches Dynamic fit off.
    for change in changes {
        run(app, "type.dynamicText.set", change);
    }
    if switched {
        switch(app, now.is_none());
    }
    if let Some(id) = own_step {
        run_after_edit(app, id);
    }
    if let Some(alert) = alert {
        crate::tools::option_cells::range_alert(app, ui, &alert);
    }
}

#[cfg(test)]
#[path = "dynamic_text_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../panels/type_dynamic_text_tests.rs"]
mod release_tests;
