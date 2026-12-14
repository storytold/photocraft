use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A two-layer document in a window that draws its own menu bar.
fn two_layers() -> AppHarness {
    let ctx = egui::Context::default();
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app_harness(app)
}

/// Opens the menu whose title `key` marks, as a keyboard sends Alt+letter: Alt goes down, the letter is pressed and
/// released, Alt comes up.
fn alt(h: &mut AppHarness, key: Key) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Alt+{key:?} opens its menu");
}

/// The access key AccessKit gives the menu row labelled `label`: the letter the row underlines and runs on.
fn access_key(h: &AppHarness, label: &str) -> Option<String> {
    let row = h.query_all_by(|node| node.role() == Role::MenuItem && node.label().as_deref() == Some(label)).next();
    let row = row.unwrap_or_else(|| panic!("no menu row {label}"));
    row.accesskit_node().data().access_key().map(str::to_owned)
}

/// #15406: Layer › Link Layers takes Photoshop's K, Flatten Image F and the New Fill Layer submenu W, not the first
/// free letter of each label.
#[test]
fn layer_rows_take_photoshop_s_letters() {
    let mut h = two_layers();
    alt(&mut h, Key::L);
    assert_eq!(access_key(&h, "Link Layers").as_deref(), Some("K"), "Lin_k Layers");
    assert_eq!(access_key(&h, "Flatten Image").as_deref(), Some("F"), "_Flatten Image");
    assert_eq!(access_key(&h, "New Fill Layer").as_deref(), Some("W"), "Ne_w Fill Layer");
    assert_eq!(access_key(&h, "Smart Objects").as_deref(), Some("B"), "Smart O_bjects");
}

/// #15406: Image › Adjustments › Selective Color takes S and Shadows/Highlights H.
#[test]
fn adjustments_rows_take_photoshop_s_letters() {
    let mut h = two_layers();
    alt(&mut h, Key::I);
    let at = h.get_by(|node| node.role() == Role::MenuItem && node.label().as_deref() == Some("Adjustments")).rect().center();
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
    assert_eq!(access_key(&h, "Selective Color…").as_deref(), Some("S"), "_Selective Color…");
    assert_eq!(access_key(&h, "Hue/Saturation…").as_deref(), Some("H"), "_Hue/Saturation…");
    assert_eq!(access_key(&h, "Shadows/Highlights…").as_deref(), Some("A"), "Sh_adows/Highlights…");
}

/// Every preferred row exists where the list says: a renamed command id would silently drop its letter.
#[test]
fn every_preferred_row_is_in_the_menu() {
    let app = PhotocraftApp::new(Session::new(), Default::default());
    let bar = super::fresh_bar(&app);
    fn has(nodes: &[craft::menu::Node], key: &str) -> bool {
        nodes.iter().any(|node| match node {
            craft::menu::Node::Item(item) => item.command.id == key,
            craft::menu::Node::Submenu { label, children, .. } => label == key || has(children, key),
            _ => false,
        })
    }
    for (key, _) in super::bar::PREFERRED {
        assert!(bar.menus.iter().any(|menu| menu.title == key || has(&menu.children, key)), "{key} is not in the menu bar");
    }
}
