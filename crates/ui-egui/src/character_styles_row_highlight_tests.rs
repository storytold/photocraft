//! #27585: the text styles panels select one row, the style of the active type layer, and their buttons act on that row.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const DELETE: &str = "Delete style";
const DUPLICATE: &str = "Duplicate style";
const OPTIONS: &str = "Style Options…";
const REDEFINE: &str = "Redefine style by current selection";

/// The layers of [`harness`]'s document.
struct Layers {
    pixels: u64,
    /// Type that uses no style.
    bare: u64,
    /// Type that uses the style "Loud".
    loud: u64,
}

/// A document with the styles "Loud" and "Quiet" of `kind` and the [`Layers`], the pixel layer active, and the panel of
/// `kind` in a window of its own.
fn harness(kind: &str) -> (AppHarness, Layers) {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let id = |v: Value, key: &str| v[key].as_u64().unwrap();
    let bare = id(app.run("type.create", json!({"text": "Bare", "x": 20, "y": 60, "size": 12})).unwrap(), "layer");
    let loud = id(app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap(), "layer");
    let mut styles = Vec::new();
    for (name, size) in [("Loud", 40), ("Quiet", 8)] {
        styles.push(id(app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap(), "id"));
    }
    app.run(&format!("type.{kind}.apply"), json!({"id": styles[0], "layer": loud})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap().0;
    let ctx = app.ctx().clone();
    let panel = format!("{kind}s");
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for a row.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, Layers { pixels, bare, loud })
}

fn run(h: &mut AppHarness, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(6);
}

fn select(h: &mut AppHarness, layer: u64) {
    run(h, "layer.select", json!({"layer": layer}));
}

/// The styles panel the harness opened.
fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// Clicks the row `name`, too late to be the second click of a double click.
fn click_row(h: &mut AppHarness, name: &str) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.step();
    h.input_mut().time = None;
    panel(h).get_by_role_and_label(Role::ListItem, name).click();
    h.run_steps(6);
}

/// The names of the selected rows, without the mark of an overridden style.
fn picked(h: &AppHarness) -> Vec<String> {
    panel(h)
        .get_all_by_role(Role::ListItem)
        .filter(|row| row.accesskit_node().is_selected() == Some(true))
        .filter_map(|row| row.accesskit_node().label())
        .map(|name| name.trim_end_matches(", overridden").to_owned())
        .collect()
}

fn enabled(h: &AppHarness, button: &str) -> bool {
    !panel(h).get_by_role_and_label(Role::Button, button).accesskit_node().is_disabled()
}

/// Clicks Delete, and agrees where the panel asks first (#27579).
fn delete(h: &mut AppHarness) {
    panel(h).get_by_role_and_label(Role::Button, DELETE).click();
    h.run_steps(6);
    if h.state().dialog_open() {
        h.key_press(egui::Key::Enter);
        h.run_steps(6);
    }
}

/// The names of the character styles the document has.
fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| d.name.clone()).collect()
}

/// The character styles the runs of `layer` use.
fn in_use(h: &AppHarness, layer: u64) -> Vec<Option<u32>> {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().iter().map(|r| r.style.style_sheet).collect(),
        other => panic!("not type: {other:?}"),
    }
}

#[test]
fn a_type_layer_moves_the_row_to_its_style_and_another_layer_leaves_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (kind, base) in [("characterStyle", "None"), ("paragraphStyle", "Basic Paragraph")] {
        let (mut h, layers) = harness(kind);
        click_row(&mut h, "Quiet");
        assert_eq!(picked(&h), ["Quiet"], "{kind}: a click on a pixel layer selects the row");
        select(&mut h, layers.bare);
        assert_eq!(picked(&h), [base], "{kind}");
        assert!(!enabled(&h, DELETE), "{kind}: Delete does not act on the row clicked before");
        select(&mut h, layers.loud);
        assert_eq!(picked(&h), ["Loud"], "{kind}");
        assert!(enabled(&h, DELETE), "{kind}");
        select(&mut h, layers.pixels);
        assert_eq!(picked(&h), ["Loud"], "{kind}: a pixel layer leaves the row");
    }
}

#[test]
fn a_click_applies_to_a_type_layer_and_only_selects_on_another() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    let before = (in_use(&h, layers.bare), in_use(&h, layers.loud));
    click_row(&mut h, "Quiet");
    assert_eq!((in_use(&h, layers.bare), in_use(&h, layers.loud)), before, "nothing applied");
    select(&mut h, layers.bare);
    click_row(&mut h, "Loud");
    assert_eq!(in_use(&h, layers.bare), in_use(&h, layers.loud));
    assert_eq!(picked(&h), ["Loud"]);
}

#[test]
fn deleting_a_style_selects_none() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    // An unused style first, then the one the active layer uses.
    for (layer, row) in [(layers.pixels, Some("Quiet")), (layers.loud, None)] {
        select(&mut h, layer);
        if let Some(row) = row {
            click_row(&mut h, row);
        }
        let before = names(&h).len();
        delete(&mut h);
        assert_eq!(names(&h).len() + 1, before);
        assert_eq!(picked(&h), ["None"], "clicked {row:?}");
        for button in [DELETE, OPTIONS, DUPLICATE] {
            assert!(!enabled(&h, button), "{button}, clicked {row:?}");
        }
    }
    assert!(names(&h).is_empty());
}

#[test]
fn a_layer_with_several_styles_greys_the_commands_on_a_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    let quiet = h.state().session.active().unwrap().doc.text_styles.character[1].id;
    run(&mut h, "type.characterStyle.apply", json!({"id": quiet, "layer": layers.loud, "range": [0, 5]}));
    click_row(&mut h, "Quiet");
    assert!(enabled(&h, DELETE));
    select(&mut h, layers.loud);
    for button in [DELETE, OPTIONS, DUPLICATE, REDEFINE] {
        assert!(!enabled(&h, button), "{button}");
    }
    assert!(enabled(&h, "Create new style (from the selected type)"));
}

#[test]
fn another_document_never_takes_over_the_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyle");
    click_row(&mut h, "Quiet");
    run(&mut h, "file.new", json!({"width": 40, "height": 30, "background": "white"}));
    // The ids of the first document's styles again.
    for name in ["One", "Two"] {
        run(&mut h, "type.characterStyle.new", json!({"name": name, "fromSelection": false}));
    }
    assert!(picked(&h).is_empty(), "{:?}", picked(&h));
    assert!(!enabled(&h, DELETE));
    click_row(&mut h, "Two");
    run(&mut h, "document.activate", json!({"document": 0}));
    assert!(picked(&h).is_empty(), "{:?}", picked(&h));
    assert!(!enabled(&h, DELETE));
}

#[test]
fn several_type_layers_keep_the_row_clicked_last() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    click_row(&mut h, "Quiet");
    let session = &mut h.state_mut().session;
    session.execute("layer.select", json!({"layer": layers.bare})).unwrap();
    session.execute("layer.select", json!({"layer": layers.loud, "mode": "add"})).unwrap();
    h.run_steps(6);
    assert_eq!(picked(&h), ["Quiet"]);
}

#[test]
fn a_pixel_layer_joining_the_selection_leaves_the_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    let quiet = h.state().session.active().unwrap().doc.text_styles.character[1].id;
    select(&mut h, layers.loud);
    // A row picked without applying it, as the arrow keys do.
    h.state_mut().ui.type_panels.style_selection[0] = craft::behavior::Selection::single(u64::from(quiet));
    h.run_steps(6);
    assert_eq!(picked(&h), ["Quiet"]);
    h.state_mut().session.execute("layer.select", json!({"layer": layers.pixels, "mode": "add"})).unwrap();
    h.run_steps(6);
    assert_eq!(picked(&h), ["Quiet"]);
}

/// Opens the text of the active layer with the caret at its start and nothing selected.
fn edit_with_a_bare_caret(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.editText", json!({})).unwrap();
    h.run_steps(6);
    let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
    (edit.caret, edit.anchor) = (0, 0);
    h.run_steps(6);
}

#[test]
fn a_click_at_a_bare_caret_goes_back_to_the_style_in_use() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    select(&mut h, layers.loud);
    edit_with_a_bare_caret(&mut h);
    let before = in_use(&h, layers.loud);
    click_row(&mut h, "Quiet");
    assert_eq!(in_use(&h, layers.loud), before, "nothing applied");
    assert_eq!(picked(&h), ["Loud"]);
}

#[test]
fn editing_one_of_several_type_layers_selects_its_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layers) = harness("characterStyle");
    let loud = in_use(&h, layers.loud)[0].unwrap();
    run(&mut h, "type.characterStyle.apply", json!({"id": loud, "layer": layers.bare}));
    click_row(&mut h, "Quiet");
    let session = &mut h.state_mut().session;
    session.execute("layer.select", json!({"layer": layers.bare})).unwrap();
    session.execute("layer.select", json!({"layer": layers.loud, "mode": "add"})).unwrap();
    h.run_steps(6);
    assert_eq!(picked(&h), ["Quiet"], "both use Loud");
    edit_with_a_bare_caret(&mut h);
    assert_eq!(picked(&h), ["Loud"]);
}

#[test]
fn style_options_close_when_another_document_becomes_active() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyle");
    click_row(&mut h, "Quiet");
    panel(&h).get_by_role_and_label(Role::Button, OPTIONS).click();
    h.run_steps(6);
    let open = h.state().ui.type_panels.options;
    assert!(open.is_some());
    // The second document has styles with the same ids.
    h.state_mut().session.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    for name in ["One", "Two"] {
        h.state_mut().session.execute("type.characterStyle.new", json!({"name": name, "fromSelection": false})).unwrap();
    }
    h.run_steps(6);
    assert_eq!(h.state().ui.type_panels.options, None);
    // Opened there, they stay.
    click_row(&mut h, "Two");
    panel(&h).get_by_role_and_label(Role::Button, OPTIONS).click();
    h.run_steps(6);
    assert_eq!(h.state().ui.type_panels.options, open);
}
