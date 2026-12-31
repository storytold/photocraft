use craft::menu::Node;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::{fresh_bar, menu_rows, row};
use crate::shortcut_dispatch::tests::app_harness;

// #18322 replaced Replace All Missing Fonts and Resolve Missing Fonts… with one Manage Missing Fonts
// row (`type.resolveMissingFonts`); Replace All is the dialog's box now, not a Type menu row.
const UNAVAILABLE_WHILE_EDITING: [&str; 2] = ["type.updateAllTextLayers", "type.resolveMissingFonts"];
const AVAILABLE_WHILE_EDITING: [&str; 6] = [
    "type.createWorkPath",
    "type.convertToShape",
    "type.rasterizeTypeLayer",
    "type.pasteLoremIpsum",
    "type.saveDefaultTypeStyles",
    "type.loadDefaultTypeStyles",
];

// The Layer menu during a type edit (#32918): single rows and rows of submenus.
const LAYER_UNAVAILABLE_WHILE_EDITING: [&str; 5] =
    ["layer.duplicate", "layer.delete", "layer.newFillLayer.solidColor", "layer.layerMask.revealAll", "layer.smartObjects.convertToSmartObject"];
const LAYER_AVAILABLE_WHILE_EDITING: [&str; 5] =
    ["layer.new.layer", "layer.layerStyle.blendingOptions", "layer.createClippingMask", "layer.rasterize.type", "layer.newLayerBasedSlice"];

fn add_text_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 320, "height": 240, "background": "white"})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 8, "y": 32, "text": "Sample"})).unwrap();
}

fn begin_edit(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "type.editText", json!({})).unwrap();
    assert!(app.ui.text_edit.is_some());
}

fn assert_type_menu(app: &PhotocraftApp, editing: bool) {
    let rows = menu_rows(app);
    for id in UNAVAILABLE_WHILE_EDITING {
        assert!(app.session.is_enabled(id), "engine availability for {id}");
        assert_eq!(row(&rows, id).unwrap().enabled, !editing, "{id}");
    }
    for id in LAYER_UNAVAILABLE_WHILE_EDITING {
        assert_eq!(row(&rows, id).unwrap().enabled, !editing, "{id}");
    }
    for id in LAYER_AVAILABLE_WHILE_EDITING {
        assert!(row(&rows, id).unwrap().enabled, "{id}");
    }
    if editing {
        for id in AVAILABLE_WHILE_EDITING {
            assert!(row(&rows, id).unwrap().enabled, "{id}");
        }
    }

    // Both menu renderers use this model. A native submenu needs its own disabled state.
    let bar = fresh_bar(app);
    let type_menu = bar.menus.iter().find(|menu| menu.title == "Type").unwrap();
    let (enabled, children) = type_menu
        .children
        .iter()
        .find_map(|node| match node {
            Node::Submenu { label, english, enabled, children, .. } if english.as_deref().unwrap_or(label) == "Font Preview Size" => Some((enabled, children)),
            _ => None,
        })
        .expect("Font Preview Size submenu");
    assert!(!children.is_empty());
    for leaf in children {
        let Node::Item(item) = leaf else { panic!("unexpected font preview row") };
        assert_eq!(item.enabled, !editing, "{}", item.command.id);
    }
    assert_eq!(*enabled, !editing, "Font Preview Size submenu");

    // The native Layer menu reads each submenu's own state, so the submenus whose rows are all greyed go with them.
    let layer_menu = bar.menus.iter().find(|menu| menu.title == "Layer").unwrap();
    let layer_submenu = |name: &str| {
        layer_menu
            .children
            .iter()
            .find_map(|node| match node {
                Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == name => Some(*enabled),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Layer submenu {name}"))
    };
    for name in ["New Fill Layer", "New Adjustment Layer", "Layer Mask", "Smart Objects", "Arrange"] {
        assert_eq!(layer_submenu(name), !editing, "{name} submenu");
    }
    for name in ["New", "Layer Style"] {
        assert!(layer_submenu(name), "{name} submenu");
    }
}

#[test]
fn type_menu_follows_the_text_edit_session_and_preserves_engine_availability() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    add_text_document(&mut app);
    assert_type_menu(&app, false);
    for end_edit in [crate::type_tool::commit, crate::type_tool::cancel] {
        begin_edit(&mut app);
        assert_type_menu(&app, true);
        end_edit(&mut app);
        assert!(app.ui.text_edit.is_none());
        assert_type_menu(&app, false);
    }
}

fn click_at(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
}

#[test]
fn the_drawn_type_menu_exposes_and_refuses_disabled_rows_during_editing() {
    use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};

    // Install the drawn frame when the context is first set up. The runtime keeps that frame.
    let ctx = egui::Context::default();
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), Default::default());
    add_text_document(&mut app);
    let mut h = app_harness(app);
    begin_edit(h.state_mut());
    h.run_steps(4);
    let title = h.get_by_label("Type").rect().center();
    click_at(&mut h, title);
    for label in ["Update All Text Layers", "Manage Missing Fonts", "Font Preview Size"] {
        assert!(h.get_by_role_and_label(Role::MenuItem, label).accesskit_node().is_disabled(), "{label}");
    }
    assert!(!h.get_by_role_and_label(Role::MenuItem, "Create Work Path").accesskit_node().is_disabled());

    let update = h.get_by_role_and_label(Role::MenuItem, "Update All Text Layers").rect().center();
    let before = h.state().commands_run;
    click_at(&mut h, update);
    assert_eq!(h.state().commands_run, before);
    assert!(h.state().ui.text_edit.is_some());
}
