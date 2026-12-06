//! #14142: Print's Labels line is the title of the document being printed, as its tab shows it at its view's zoom.

use craft::print::ui::HostedPrint;
use serde_json::json;

use super::custom_paper_tests::{app_with_document, set_fields};
use super::print::label_title;

#[test]
fn the_label_is_the_printed_documents_tab_title_at_its_view_zoom() {
    let (mut app, id) = app_with_document(json!({"width": 120, "height": 80, "name": "first"}), None);
    app.run("file.new", json!({"width": 60, "height": 40, "name": "second"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Blue"})).unwrap();
    app.sync_views();
    let active = app.session.active_index().unwrap();
    app.ui.views[active].zoom = 0.5;
    app.ui.views[0].zoom = 2.0;
    set_fields(&mut app, id, json!({"labels": true}));
    let fields = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("the Print dialog is open").fields_mut().clone();
    let title = label_title(&app, &fields).expect("a title with Labels on");
    assert_eq!(title, "second @ 50% (Blue, RGB/8)", "the active document's title, not the other open document's");
    set_fields(&mut app, id, json!({"labels": false}));
    let fields = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("the Print dialog is open").fields_mut().clone();
    assert_eq!(label_title(&app, &fields), None, "Labels off passes no title");
}
