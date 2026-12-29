//! Blending Options on a smart filter with filters above it: a notice first, with OK and "Don't show again", and a
//! preview of the stack up to the edited filter while the dialog is open (#26617).

use std::sync::Arc;

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::Document;

use super::tests::{cancel, confirm, open_count, pass, set, smart};
use super::*;
use crate::dialogs::alerts::{self, AlertOnce};

/// The notice's text, as measured on the reference application.
const NOTICE: &str = "Smart filters stacked on top of this filter will not preview while this filter is being edited. They will be applied after committing the filter parameters dialog.";

/// Inside the square as drawn, and inside it once Offset has moved it: [`stacked`] keeps the two apart.
const DRAWN: (i32, i32) = (16, 24);
const MOVED: (i32, i32) = (46, 24);

/// A smart object holding an opaque square at x 8..24 on transparent pixels, with `filters` of Gaussian Blur
/// (bottom), Offset 30 px to the right with Wrap Around, and Invert (top), in that order.
fn stacked(filters: usize) -> (Box<PhotocraftApp>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 16, "width": 16, "height": 16})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#e09040"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let stack = [
        ("filter.blur.gaussianBlur", json!({"radius": 1.0})),
        ("filter.other.offset", json!({"horizontal": 30, "vertical": 0, "undefinedAreas": "wrap"})),
        ("image.adjustments.invert", json!({})),
    ];
    for (command, params) in stack.into_iter().take(filters) {
        s.execute(command, params).unwrap();
    }
    let mut app = PhotocraftApp::new(s, Default::default());
    app.background_jobs = false;
    assert_eq!(smart(&app, layer).smart_filters.len(), filters);
    (app, layer)
}

/// Blending Options on filter `index` through the menu dispatcher, as the Layers panel and a script open it.
fn open_on(app: &mut PhotocraftApp, layer: LayerId, index: usize) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({"layer": layer.0, "index": index})).unwrap();
    app.framework.dialogs.get::<HostedParamDialog>().expect("the Blending Options dialog is open").id()
}

/// The message of the open notice.
fn notice(app: &PhotocraftApp) -> Option<String> {
    alerts::prompt_tagged::<AlertOnce>(app)?;
    Some(app.framework.dialogs.get::<StandardPrompt>()?.shown_message(app.framework.host()))
}

/// OK on the open notice, with "Don't show again" set to `skip`.
fn answer_notice(app: &mut PhotocraftApp, skip: bool) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<AlertOnce>(app).expect("the notice is open");
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The alpha of the smart object `layer` of `doc` at `at`, a point of the full-size document.
fn alpha(doc: &Document, full: &Document, layer: LayerId, at: (i32, i32)) -> f32 {
    let (x, y) = (at.0 * doc.size.width as i32 / full.size.width as i32, at.1 * doc.size.height as i32 / full.size.height as i32);
    doc.layer(layer).unwrap().surface().unwrap().pixel(x, y)[3]
}

/// The canvas preview of the open dialog.
fn canvas_preview(app: &mut PhotocraftApp) -> Arc<Document> {
    pass(app);
    let ctx = app.ctx().clone();
    let idx = app.session.active_index().unwrap();
    assert!(crate::canvas::ensure_filter_preview(app, idx, &ctx).is_some(), "the canvas shows a preview");
    app.filter_preview.as_ref().unwrap().result.clone().expect("the preview is rendered")
}

#[test]
fn a_filter_under_others_gets_the_notice_and_ok_continues_to_the_dialog() {
    for index in [0, 1] {
        let (mut app, layer) = stacked(3);
        let before = app.session.active().unwrap().history.past_len();
        let dialog = open_on(&mut app, layer, index);
        assert_eq!(notice(&app).as_deref(), Some(NOTICE), "filter {index}");
        let prompt = app.framework.dialogs.get::<StandardPrompt>().unwrap();
        let buttons: Vec<String> = prompt.shown_buttons(app.framework.host()).into_iter().map(|(_, label)| label).collect();
        assert_eq!(buttons, ["OK"], "the notice has OK alone");
        assert_eq!(prompt.json_fields().unwrap()["skip"], json!(false), "Don't show again starts unticked");
        answer_notice(&mut app, false);
        assert!(notice(&app).is_none(), "OK closes the notice");
        assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some(), "the dialog is open after OK");
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "the notice adds no History step");
        assert!(!alerts::dismissed(&app, FILTERS_ABOVE_PREF));
    }
}

#[test]
fn a_ticked_dont_show_again_keeps_the_notice_away_until_the_warnings_are_reset() {
    let (mut app, layer) = stacked(2);
    let dialog = open_on(&mut app, layer, 0);
    answer_notice(&mut app, false);
    cancel(&mut app, dialog);
    let dialog = open_on(&mut app, layer, 0);
    assert!(notice(&app).is_some(), "an unticked box shows it again");
    answer_notice(&mut app, true);
    cancel(&mut app, dialog);
    let dialog = open_on(&mut app, layer, 0);
    assert!(notice(&app).is_none(), "a ticked box keeps it away");
    assert_eq!(open_count(&app), 1, "the dialog opens alone");
    cancel(&mut app, dialog);
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    open_on(&mut app, layer, 0);
    assert!(notice(&app).is_some(), "resetting the warning dialogs brings it back");
}

#[test]
fn the_top_filter_and_a_single_filter_open_with_no_notice() {
    for (filters, index) in [(3, 2), (2, 1), (1, 0)] {
        let (mut app, layer) = stacked(filters);
        open_on(&mut app, layer, index);
        assert!(notice(&app).is_none(), "filter {index} of {filters}");
        assert_eq!(open_count(&app), 1, "filter {index} of {filters}: the dialog opens alone");
    }
}

#[test]
fn cancelling_the_dialog_closes_its_notice() {
    let (mut app, layer) = stacked(2);
    let dialog = open_on(&mut app, layer, 0);
    assert!(notice(&app).is_some());
    cancel(&mut app, dialog);
    pass(&mut app);
    assert!(notice(&app).is_none());
    assert_eq!(open_count(&app), 0);
}

#[test]
fn the_canvas_shows_the_stack_up_to_the_edited_filter_while_the_dialog_is_open() {
    let (mut app, layer) = stacked(2);
    let full = app.session.active().unwrap().doc.clone();
    assert!(alpha(&full, &full, layer, MOVED) > 0.9 && alpha(&full, &full, layer, DRAWN) < 0.1, "the document shows the square moved by Offset");

    let dialog = open_on(&mut app, layer, 0);
    answer_notice(&mut app, false);
    let preview = canvas_preview(&mut app);
    assert!(alpha(&preview, &full, layer, DRAWN) > 0.9, "the edited filter's result shows where the square was drawn");
    assert!(alpha(&preview, &full, layer, MOVED) < 0.1, "Offset, above the edited filter, is not applied");
    set(&mut app, dialog, "opacity", json!(0));
    let plain = canvas_preview(&mut app);
    assert!(alpha(&plain, &full, layer, DRAWN) > 0.9 && alpha(&plain, &full, layer, MOVED) < 0.1, "the dialog's values edit the same reduced stack");
    let pixels = |doc: &Document| doc.layer(layer).unwrap().surface().unwrap().read_region(doc.bounds());
    assert_ne!(pixels(&preview), pixels(&plain), "the blur at the dialog's opacity shows at the square's edge");
    assert!(Arc::ptr_eq(&full, &app.session.active().unwrap().doc), "the preview leaves the document alone");
}

#[test]
fn the_top_filter_previews_the_whole_stack() {
    let (mut app, layer) = stacked(2);
    let full = app.session.active().unwrap().doc.clone();
    open_on(&mut app, layer, 1);
    let preview = canvas_preview(&mut app);
    assert!(alpha(&preview, &full, layer, MOVED) > 0.9 && alpha(&preview, &full, layer, DRAWN) < 0.1);
}

#[test]
fn ok_and_cancel_bring_the_full_stack_back_and_only_ok_edits_the_document() {
    let (mut app, layer) = stacked(2);
    let full = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();

    let dialog = open_on(&mut app, layer, 0);
    answer_notice(&mut app, false);
    set(&mut app, dialog, "opacity", json!(50));
    canvas_preview(&mut app);
    cancel(&mut app, dialog);
    pass(&mut app);
    assert!(app.filter_preview.is_none(), "Cancel drops the preview");
    assert!(Arc::ptr_eq(&full, &app.session.active().unwrap().doc), "Cancel leaves the document alone");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    let dialog = open_on(&mut app, layer, 0);
    answer_notice(&mut app, false);
    set(&mut app, dialog, "opacity", json!(50));
    canvas_preview(&mut app);
    confirm(&mut app, dialog);
    pass(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "OK is one History step");
    assert!(smart(&app, layer).smart_filters.iter().all(|f| f.visible), "every filter stays on");
    assert!((smart(&app, layer).smart_filters[0].opacity - 0.5).abs() < 1e-6);
    assert!(alpha(&st.doc, &full, layer, MOVED) > 0.9 && alpha(&st.doc, &full, layer, DRAWN) < 0.1, "the committed document renders Offset again");
}

/// OK refuses the edit over a visible filter this build cannot render; the preview, which leaves the filters above
/// out, refuses with it and comes back once that filter is hidden.
#[test]
fn an_unsupported_filter_above_gets_no_preview_of_an_edit_ok_refuses() {
    let (app, layer) = stacked(2);
    let params = json!({"layer": layer.0, "index": 0, "blend": "normal", "opacity": 0.5});
    let with_top = |visible: bool| {
        let mut doc = app.session.active().unwrap().doc.as_ref().clone();
        let LayerContent::Smart(sm) = &mut doc.layer_mut(layer).unwrap().content else { panic!("smart") };
        sm.smart_filters[1].command = "filter.notInThisBuild".into();
        sm.smart_filters[1].visible = visible;
        doc
    };
    let ok = |doc: &Document| {
        let mut s = photocraft_engine::Session::new();
        s.add_document(doc.clone(), None);
        s.execute(COMMAND, params.clone()).is_ok()
    };
    let previews = |doc: &Document| crate::filter_dialog::preview_document(doc, Some(layer), COMMAND, &params, 1).is_some();
    assert!(!ok(&with_top(true)), "OK refuses over the unsupported filter");
    assert!(!previews(&with_top(true)), "so there is no preview");
    assert!(ok(&with_top(false)) && previews(&with_top(false)), "hidden, it stops neither");
}
