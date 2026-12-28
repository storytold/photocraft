//! #14602: the Duplicate Layer dialog's rows. "Duplicate:" names the active layer (empty with several layers
//! selected); "As:" opens focused with the copy's name, and is shown greyed and empty with several layers; the
//! Destination rows follow their heading, with Name always shown and taking input only for Document = New.
//! #21920: Document and Name stand in a framed Destination group, choosing New moves the focus into Name, and OK
//! and Cancel are stacked on the right.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the layers Ink and Paint, Paint active; `both` selects Ink too.
fn dialog(both: bool) -> H {
    let mut h = harness(opened(both));
    h.run_steps(4);
    h
}

/// The app with the dialog open over that document, before any draw.
fn opened(both: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    if both {
        app.run("layer.select", json!({"name": "Ink", "mode": "add"})).unwrap();
    }
    super::duplicate_layer_ui::open(&mut app).unwrap();
    app
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

/// The read-only text of the "Duplicate:" row: the value of its label node that is not the caption.
fn duplicating(h: &H) -> String {
    h.query_all_by_role(Role::Label)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Duplicate"))
        .filter_map(|n| n.accesskit_node().value().map(|v| v.to_string()))
        .find(|v| v != "Duplicate")
        .unwrap_or_default()
}

fn field<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::TextInput, label)
}

#[test]
fn one_layer_shows_its_name_and_the_copys_name_focused() {
    let h = dialog(false);
    assert!(h.query_all_by_role(Role::Label).any(|n| n.accesskit_node().label().as_deref() == Some("Duplicate")), "the Duplicate: row");
    assert_eq!(duplicating(&h), "Paint", "Duplicate: names the active layer");
    let r#as = field(&h, "As");
    assert!(r#as.is_focused(), "As: has the focus");
    assert_eq!(r#as.accesskit_node().value().as_deref(), Some("Paint copy"));
    assert!(!r#as.accesskit_node().is_disabled());
}

#[test]
fn several_layers_leave_duplicate_empty_and_as_greyed_and_empty() {
    let h = dialog(true);
    assert!(h.query_all_by_role(Role::Label).any(|n| n.accesskit_node().label().as_deref() == Some("Duplicate")), "the Duplicate: row");
    assert_eq!(duplicating(&h), "", "Duplicate: is empty with several layers");
    let r#as = field(&h, "As");
    assert!(r#as.accesskit_node().is_disabled(), "As: is greyed");
    assert_eq!(r#as.accesskit_node().value().as_deref(), Some(""), "and empty");
}

/// #28113: a Background keeps its name in a new document, so As: is greyed on it; another destination frees it again.
#[test]
fn a_background_greys_as_on_its_name_only_for_new() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["Card", "Poster"] {
        app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
    }
    let card = app.session.documents()[0].doc.id.0.to_string();
    super::duplicate_layer_ui::open(&mut app).unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    let id = top(h.state());
    set(h.state_mut(), id, "name", json!("Foo")).unwrap();
    for (document, greyed, shown) in [("new", true, "Background"), (card.as_str(), false, "Foo")] {
        set(h.state_mut(), id, "document", json!(document)).unwrap();
        h.run_steps(4);
        let r#as = field(&h, "As");
        assert_eq!(r#as.accesskit_node().is_disabled(), greyed, "{document}");
        assert_eq!(r#as.accesskit_node().value().as_deref(), Some(shown), "{document}");
    }
}

#[test]
fn the_destination_name_is_always_shown_and_takes_input_only_for_new() {
    let mut h = dialog(false);
    let heading = h.get_by_role_and_label(Role::Heading, "Destination").rect();
    let document = h.get_by_role_and_label(Role::ComboBox, "Document").rect();
    let name = field(&h, "Name").rect();
    assert!(heading.bottom() <= document.top() && document.bottom() <= name.top(), "Destination heads Document, then Name");
    assert!(field(&h, "Name").accesskit_node().is_disabled(), "Name is shown greyed for the source document");
    let id = top(h.state());
    set(h.state_mut(), id, "document", json!("new")).unwrap();
    h.run_steps(3);
    assert!(!field(&h, "Name").accesskit_node().is_disabled(), "Name takes input for Document = New");
}

/// The Destination group: the outermost group named after its title.
fn destination(h: &H) -> egui::Rect {
    h.query_all_by_role(Role::Group).find(|n| n.accesskit_node().label().as_deref() == Some("Destination")).expect("a Destination group").rect()
}

#[test]
fn document_and_name_stand_in_the_framed_destination_group() {
    let h = dialog(false);
    let frame = destination(&h);
    let duplicate = h.query_all_by_role(Role::Group).find(|n| n.accesskit_node().label().as_deref() == Some("Duplicate")).expect("the Duplicate: row").rect();
    let document = h.get_by_role_and_label(Role::ComboBox, "Document").rect();
    let name = field(&h, "Name").rect();
    assert!(frame.contains_rect(document) && frame.contains_rect(name), "Document and Name are inside the group");
    assert!(!frame.intersects(field(&h, "As").rect()), "As: is outside the group");
    // A frame insets its rows from the form's edges; a plain heading's rows span the form as the other rows do.
    assert!(duplicate.left() < frame.left() && frame.right() < duplicate.right(), "the group is framed inside the form's rows");
}

#[test]
fn choosing_new_moves_the_focus_into_name() {
    let mut h = dialog(false);
    assert!(!field(&h, "Name").is_focused());
    h.get_by_role_and_label(Role::ComboBox, "Document").click();
    h.run_steps(3);
    h.get_by_label("New").click();
    h.run_steps(4);
    assert!(field(&h, "Name").is_focused(), "Name has the focus after Document = New");
    assert!(!field(&h, "Name").accesskit_node().is_disabled());
}

/// Automation sets Document and then Name before the next draw: building the rows for the second set must not use up
/// the move of the focus (CodeRabbit on #23387).
#[test]
fn new_set_with_a_name_before_a_draw_still_focuses_name() {
    let mut h = dialog(false);
    let id = top(h.state());
    set(h.state_mut(), id, "document", json!("new")).unwrap();
    set(h.state_mut(), id, "documentName", json!("Scan")).unwrap();
    h.run_steps(4);
    assert!(field(&h, "Name").is_focused(), "Name has the focus after Document = New set by automation");
}

/// Automation sets Document = New before the dialog's first draw: the measuring runs that draw Name first must leave
/// the move of the focus to the real draw (CodeRabbit on #23387).
#[test]
fn new_set_before_the_first_draw_still_focuses_name() {
    let mut app = opened(false);
    let id = top(&app);
    set(&mut app, id, "document", json!("new")).unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    assert!(field(&h, "Name").is_focused(), "Name has the focus after Document = New set before the first draw");
    field(&h, "As").click();
    h.run_steps(4);
    assert!(field(&h, "As").is_focused(), "Name takes the focus once, not on every draw");
}

/// The dialog opens on a remembered Document = New: the value it opens with is no change, so As: keeps the opening
/// focus and typing names the copy, not the new document (#23551).
#[test]
fn new_restored_at_open_leaves_the_focus_on_as() {
    use craft::ui::patterns::form_dialogs::DialogFields;
    use craft::ui::runtime::memory::{SaveKey, set_saved_value};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut saved = DialogFields::new();
    saved.set("document", "new");
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(super::duplicate_layer_ui::KEY)), Some(saved));
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    super::duplicate_layer_ui::open(&mut app).unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    assert!(!field(&h, "Name").accesskit_node().is_disabled(), "the dialog opened on the remembered Document = New");
    assert!(field(&h, "As").is_focused(), "As: keeps the opening focus");
    assert!(!field(&h, "Name").is_focused(), "a Document = New the dialog opened with does not move the focus");
}

#[test]
fn ok_and_cancel_are_stacked_right_of_the_rows() {
    let h = dialog(false);
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let frame = destination(&h);
    assert!(ok.left() >= frame.right() && cancel.left() >= frame.right(), "the buttons stand right of the rows");
    assert!(ok.bottom() <= cancel.top(), "OK stands over Cancel");
}

/// #14613: the Artboard row stands in the Destination group between Document and Name. It is greyed on Canvas for a
/// document without artboards, lists Canvas and the chosen document's artboards bottom to top once Document turns to
/// one with artboards, preselecting the board of its active layer, and goes back to greyed Canvas when Document does.
#[test]
fn the_artboard_row_follows_the_chosen_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "name": "src"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("file.new", json!({"width": 600, "height": 400, "name": "ab"})).unwrap();
    app.run("layer.new.artboard", json!({"name": "AB One", "rect": [0, 0, 200, 150]})).unwrap();
    app.run("layer.new.artboard", json!({"name": "AB Two", "rect": [300, 100, 200, 150]})).unwrap();
    app.run("layer.new.layer", json!({"name": "Inside"})).unwrap();
    let (src, ab) = (app.session.documents()[0].doc.id.0.to_string(), app.session.documents()[1].doc.id.0.to_string());
    app.session.set_active(0);
    super::duplicate_layer_ui::open(&mut app).unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    let combo = |h: &H| {
        let n = h.get_by_role_and_label(Role::ComboBox, "Artboard");
        (n.accesskit_node().value().map(|v| v.to_string()), n.accesskit_node().is_disabled(), n.rect())
    };
    let (value, greyed, artboard) = combo(&h);
    assert_eq!((value.as_deref(), greyed), (Some("Canvas"), true), "greyed on Canvas: src has no artboards");
    let document = h.get_by_role_and_label(Role::ComboBox, "Document").rect();
    let name = field(&h, "Name").rect();
    assert!(destination(&h).contains_rect(artboard), "Artboard is inside the Destination group");
    assert!(document.bottom() <= artboard.top() && artboard.bottom() <= name.top(), "Document, Artboard, Name");
    let id = top(h.state());
    set(h.state_mut(), id, "document", json!(ab)).unwrap();
    h.run_steps(4);
    let (value, greyed, _) = combo(&h);
    assert_eq!((value.as_deref(), greyed), (Some("AB Two"), false), "AB Two holds ab's active layer");
    h.get_by_role_and_label(Role::ComboBox, "Artboard").click();
    h.run_steps(3);
    // The open list's entries stand below the closed box; sorted by their place on screen.
    let below = h.get_by_role_and_label(Role::ComboBox, "Artboard").rect().bottom();
    let mut listed: Vec<(f32, &str)> = ["Canvas", "AB One", "AB Two"]
        .into_iter()
        .filter_map(|l| h.query_all_by_label(l).map(|n| n.rect().top()).filter(|y| *y >= below).reduce(f32::max).map(|y| (y, l)))
        .collect();
    listed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let listed: Vec<&str> = listed.into_iter().map(|(_, l)| l).collect();
    assert_eq!(listed, ["Canvas", "AB One", "AB Two"], "Canvas, then the boards bottom to top");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    set(h.state_mut(), id, "document", json!(src)).unwrap();
    h.run_steps(4);
    let (value, greyed, _) = combo(&h);
    assert_eq!((value.as_deref(), greyed), (Some("Canvas"), true), "back to greyed Canvas with src");
}
