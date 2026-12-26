use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::LayerRowKey;
use craft::ui::menu::MenuRow;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text::{AntiAlias, Orientation, TextShape};
use photocraft_doc::{LayerContent, TextLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H as AppHarness, click, harness, layer_id, name_point, right_click};
use crate::panels::layers_events::apply_layers_events;
use crate::panels::layers_tree::{PhotoLayers, row_menu_rows};

const TARGET: &str = "Type target";
const OTHER: &str = "Other type";
const PIXEL: &str = "Pixel layer";

const ORIENTATION: &str = "Text Orientation";
const ANTI_ALIASING: &str = "Text Anti-aliasing";
const POINT: &str = "Convert to Point Text";
const PARAGRAPH: &str = "Convert to Paragraph Text";
const WARP: &str = "Warp Text…";

fn session() -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 140, "height": 100})).unwrap();
    session.execute("layer.new.layer", json!({"name": PIXEL})).unwrap();
    session.execute("type.create", json!({"name": TARGET, "text": "First", "x": 10, "y": 20, "orientation": "vertical"})).unwrap();
    session.execute("type.antiAlias.crisp", json!({})).unwrap();
    session.execute("type.warpText", json!({"style": "flag", "bend": 15})).unwrap();
    session.execute("type.create", json!({"name": OTHER, "text": "Second", "x": 70, "y": 20})).unwrap();
    session
}

fn select(app: &mut PhotocraftApp, names: &[&str]) {
    let ids: Vec<_> = names.iter().map(|name| layer_id(app, name).0).collect();
    app.run("layer.select", json!({"layers": ids})).unwrap();
}

fn text<'a>(app: &'a PhotocraftApp, name: &str) -> &'a TextLayer {
    let layer = app.session.active().unwrap().doc.layer(layer_id(app, name)).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("{name} is a type layer") };
    text
}

/// The menu a right-click on the name of the layer `name` opens.
fn rows(app: &PhotocraftApp, name: &str) -> Vec<MenuRow<String>> {
    let target = MenuTarget::new(Some(LayerRowKey::Layer(layer_id(app, name))));
    row_menu_rows(app, &PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None), &target)
}

fn label(row: &MenuRow<String>) -> &str {
    match row {
        MenuRow::Entry(entry) | MenuRow::Shortcut(entry, _) => entry.label().as_str(),
        MenuRow::Submenu(label, _) => label.as_str(),
        _ => "",
    }
}

fn labels(rows: &[MenuRow<String>]) -> Vec<&str> {
    rows.iter().map(label).collect()
}

/// The enabled entries of the submenu `name` as (label, checked).
fn submenu(rows: &[MenuRow<String>], name: &str) -> Vec<(String, bool)> {
    let inner = rows.iter().find_map(|row| match row {
        MenuRow::Submenu(label, inner) if label.as_str() == name => Some(inner),
        _ => None,
    });
    let entries = inner.unwrap_or_else(|| panic!("no submenu {name}")).iter().filter_map(|row| match row {
        MenuRow::Entry(entry) if entry.is_enabled() => Some((entry.label().as_str().to_owned(), entry.is_checked())),
        _ => None,
    });
    entries.collect()
}

/// Picks the entry `name` in the menu of the row of `TARGET`, which the right-click has made the active layer.
fn pick_entry(app: &mut PhotocraftApp, name: &str) {
    pick_in(app, None, name);
}

/// Picks the entry `name` in the submenu `submenu` of the row menu of `TARGET`.
fn pick_submenu_entry(app: &mut PhotocraftApp, submenu: &str, name: &str) {
    pick_in(app, Some(submenu), name);
}

fn pick_in(app: &mut PhotocraftApp, submenu: Option<&str>, name: &str) {
    select(app, &[TARGET]);
    let menu = rows(app, TARGET);
    let entries: &[MenuRow<String>] = match submenu {
        None => &menu,
        Some(title) => menu
            .iter()
            .find_map(|row| match row {
                MenuRow::Submenu(label, inner) if label.as_str() == title => Some(inner.as_slice()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no submenu {title}")),
    };
    let command = entries
        .iter()
        .find_map(|row| match row {
            MenuRow::Entry(entry) | MenuRow::Shortcut(entry, _) if entry.label().as_str() == name && entry.is_enabled() => entry.value().cloned(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no live entry {name}"));
    let target = MenuTarget::new(Some(LayerRowKey::Layer(layer_id(app, TARGET))));
    let ctx = app.ctx().clone();
    apply_layers_events(app, &ctx, vec![LayersEvent::menu(target, command)]);
}

fn is_menu_item(role: Role) -> bool {
    matches!(role, Role::MenuItem | Role::MenuItemCheckBox)
}

fn menu_point(h: &AppHarness, label: &str) -> Pos2 {
    let entry = h.query_all_by_label(label).find(|node| is_menu_item(node.accesskit_node().role())).unwrap_or_else(|| panic!("no menu item named {label:?}"));
    assert!(!entry.accesskit_node().is_disabled(), "{label} is enabled");
    entry.rect().center()
}

fn pick(h: &mut AppHarness, label: &str) {
    let at = menu_point(h, label);
    click(h, at, Modifiers::NONE);
}

fn assert_checked(h: &AppHarness, label: &str) {
    let item = h.get_by_role_and_label(Role::MenuItemCheckBox, label);
    assert_eq!(item.accesskit_node().toggled(), Some(Toggled::True), "{label} is the checked choice");
}

fn assert_absent(h: &AppHarness, label: &str) {
    // Properties also has a quick-action button for the active type layer's conversion.
    assert!(!h.query_all_by_label(label).any(|node| is_menu_item(node.accesskit_node().role())), "{label} is absent from the row menu");
}

/// In the window: the menu of a row that is not active reads and edits the clicked layer, and a right-click on a
/// selected row keeps the selection and its generic menu.
#[test]
fn the_orientation_submenu_shows_and_applies_the_clicked_layers_own_setting() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(session());
    select(h.state_mut(), &[PIXEL]);
    h.run_steps(4);
    let at = name_point(&h, TARGET);
    right_click(&mut h, at);
    pick(&mut h, ORIENTATION);
    assert_checked(&h, "Vertical");
    pick(&mut h, "Horizontal");
    assert_eq!(text(h.state(), TARGET).orientation, Orientation::Horizontal);

    select(h.state_mut(), &[PIXEL, TARGET]);
    h.run_steps(4);
    let at = name_point(&h, TARGET);
    right_click(&mut h, at);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    h.get_by_label("Duplicate Layers…");
    for item in [ORIENTATION, ANTI_ALIASING, POINT, PARAGRAPH, WARP] {
        assert_absent(&h, item);
    }
}

#[test]
fn a_type_rows_entries_follow_the_clicked_layer_and_its_shape() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    select(&mut app, &[TARGET]);
    let menu = rows(&app, TARGET);
    let shown = labels(&menu);
    let at = |name: &str| shown.iter().position(|l| *l == name).unwrap_or_else(|| panic!("{name} is listed: {shown:?}"));
    let order = ["Create Clipping Mask", ORIENTATION, ANTI_ALIASING, PARAGRAPH, WARP, "Create Work Path"].map(at);
    assert!(order.is_sorted(), "{shown:?}");
    assert!(!shown.contains(&POINT), "point type offers paragraph type only");
    let checked = |name| submenu(&menu, name).into_iter().filter(|e| e.1).map(|e| e.0).collect::<Vec<_>>();
    assert_eq!((checked(ORIENTATION), checked(ANTI_ALIASING)), (vec!["Vertical".to_string()], vec!["Crisp".to_string()]));
    let modes: Vec<_> = submenu(&menu, ANTI_ALIASING).into_iter().map(|e| e.0).collect();
    for mode in ["None", "Sharp", "Crisp", "Strong", "Smooth", "Windows LCD", "Windows"] {
        assert!(modes.iter().any(|m| m == mode), "{mode}: {modes:?}");
    }

    let other_antialias = text(&app, OTHER).antialias;
    assert_ne!(other_antialias, AntiAlias::Sharp, "the other layer starts with a different anti-aliasing");
    pick_submenu_entry(&mut app, ANTI_ALIASING, "Sharp");
    assert_eq!(text(&app, TARGET).antialias, AntiAlias::Sharp);
    assert_eq!(text(&app, OTHER).antialias, other_antialias, "the pick edits the clicked layer only");

    pick_entry(&mut app, PARAGRAPH);
    assert!(matches!(text(&app, TARGET).shape, TextShape::Box { .. }));
    assert!(matches!(text(&app, OTHER).shape, TextShape::Point));
    assert!(!labels(&rows(&app, TARGET)).contains(&PARAGRAPH), "paragraph type offers point type only");
    pick_entry(&mut app, POINT);
    assert!(matches!(text(&app, TARGET).shape, TextShape::Point));
    pick_entry(&mut app, WARP);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("the row opens the Warp Text dialog");
    assert_eq!(dialog.fields().text("style"), Some("flag"), "the dialog reads the clicked layer's stored warp");

    let pixel_rows = rows(&app, PIXEL);
    assert!(labels(&pixel_rows).contains(&"Rename Layer…"));
    for item in [ORIENTATION, ANTI_ALIASING, POINT, PARAGRAPH, WARP] {
        assert!(!labels(&pixel_rows).contains(&item), "a pixel layer's menu lists no {item}");
    }
}
