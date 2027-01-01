//! #31323: the Libraries panel lists the libraries and shows what is in each one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::text::CharStyle;
use photocraft_engine::preset_store::{Asset, LIBRARIES_DIR, MemBackend, PresetBackend, PresetStoreExt, open};
use serde_json::{Value, json};

use super::libraries_panel::{DeleteAsk, PANEL, check_window, decode, sample};
use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::panel_docking::{is_front, show_panel};

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with its store in `files`, the panel in front and, with `document`, a small document open.
pub(super) fn harness(files: &MemBackend, document: bool) -> H {
    harness_at(files, document, 0.25)
}

/// [`harness`] with `seconds` from one pass to the next.
pub(super) fn harness_at(files: &MemBackend, document: bool, seconds: f32) -> H {
    let files = files.clone();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1140.0)).with_max_steps(64).with_step_dt(seconds).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.attach_preset_store(open(Box::new(files)));
        // Without a document the Home screen would cover the panels.
        session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        if document {
            app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
        }
        show_panel(&mut app, PANEL, Some(true)).unwrap();
        // High enough for four sections.
        let ctx = cc.egui_ctx.clone();
        crate::menus::invoke(&mut app, &ctx, "ui.dock", json!({"operation": "float", "panel": PANEL, "rect": [200, 100, 320, 900]})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

pub(super) fn run(h: &mut H, id: &str, params: Value) -> Value {
    let reply = h.state_mut().run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(4);
    reply
}

fn key(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn write(h: &mut H, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run_steps(4);
}

pub(super) fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(Role::TabPanel, "Libraries").get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

pub(super) fn shown(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::TabPanel, "Libraries").query_all_by_label(label).next().is_some()
}

pub(super) fn enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::TabPanel, "Libraries").get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

fn menu(h: &mut H, entry: &str) {
    click(h, Role::Button, "Panel Menu");
    h.get_by_role_and_label(Role::MenuItem, entry).click();
    h.run_steps(8);
}

fn answer(h: &mut H, choice: &str) {
    let app = h.state_mut();
    let id = alerts::prompt_tagged::<DeleteAsk>(app).expect("the panel asks first");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    h.run_steps(6);
}

fn names(h: &mut H) -> Vec<String> {
    let reply = h.state_mut().run("library.list", json!({})).unwrap();
    reply["libraries"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn the_panel_is_the_tab_after_adjustments_and_its_menu_entry_toggles_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let layout = app.ui.docking.layout();
    let place = layout.place(&PANEL.to_owned()).expect("it is in the default workspace");
    assert_eq!(layout.group(&place).unwrap().panels, ["properties", "adjustments", PANEL]);
    let ctx = app.ctx().clone();
    let entry = |app: &PhotocraftApp| {
        let rows = crate::menus::menu_rows(app);
        let row = crate::menus::row(&rows, "window.panel.libraries").expect("the Window menu has it");
        assert!(row.enabled && row.path == ["Window"]);
        row.kind.checked()
    };
    assert_eq!((is_front(&app, PANEL), entry(&app)), (false, Some(false)));
    for front in [true, false, true] {
        crate::menus::invoke(&mut app, &ctx, "window.panel.libraries", json!({})).unwrap();
        assert_eq!((is_front(&app, PANEL), entry(&app)), (front, Some(front)));
    }
}

#[test]
fn a_library_is_made_renamed_and_deleted_by_keyboard_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&MemBackend::default(), false);
    h.get_by_role_and_label(Role::TabPanel, "Libraries").get_by_role_and_label(Role::Button, "Create new library").focus();
    h.run_steps(2);
    key(&mut h, Key::Enter);
    assert!(!enabled(&h, "Create"), "a library needs a name");
    write(&mut h, "   ");
    assert!(!enabled(&h, "Create"), "and not one of spaces");
    key(&mut h, Key::Enter);
    assert!(names(&mut h).is_empty());
    write(&mut h, "Mine");
    key(&mut h, Key::Enter);
    assert_eq!(names(&mut h), ["Mine"]);
    assert!(shown(&h, "Start building a library") && !enabled(&h, "Delete"), "the new library is open, and nothing is selected");

    // The old name is selected, so typing replaces it.
    menu(&mut h, "Rename library");
    write(&mut h, "Ours");
    key(&mut h, Key::Enter);
    assert_eq!(names(&mut h), ["Ours"]);
    // The focus is on the link back, then on the library's row in the list.
    key(&mut h, Key::Enter);
    assert!(shown(&h, "Create new library"));
    key(&mut h, Key::Enter);
    assert!(shown(&h, "Start building a library"), "the row opens it again");

    // Escape leaves the form, and the library as it was.
    for typed in ["Theirs", ""] {
        menu(&mut h, "Rename library");
        write(&mut h, typed);
        key(&mut h, Key::Escape);
        assert!(shown(&h, "Start building a library"), "typed {typed:?}");
        assert_eq!(names(&mut h), ["Ours"]);
    }

    menu(&mut h, "Delete library");
    h.get_by_label("Are you sure you want to delete \"Ours\"?");
    answer(&mut h, "cancel");
    assert_eq!(names(&mut h), ["Ours"]);
    menu(&mut h, "Delete library");
    answer(&mut h, "proceed");
    assert!(names(&mut h).is_empty() && shown(&h, "Create new library"), "back on the list");
}

/// A library with one item of each kind, open in the panel.
fn filled(files: &MemBackend) -> H {
    let mut h = harness(files, true);
    run(&mut h, "layer.new.layer", json!({"name": "Box"}));
    run(&mut h, "select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 10}));
    run(&mut h, "edit.fill", json!({"color": "#ff0000"}));
    run(&mut h, "layer.layerStyle.stroke", json!({"size": 3}));
    let library = run(&mut h, "library.create", json!({"name": "Mine"}))["library"].clone();
    run(&mut h, "library.add", json!({"library": library, "type": "graphic", "name": "Badge"}));
    run(&mut h, "library.add", json!({"library": library, "type": "layerStyle", "name": "Outline"}));
    run(&mut h, "type.create", json!({"text": "Hello", "x": 5, "y": 40, "size": 20}));
    run(&mut h, "library.add", json!({"library": library, "type": "characterStyle", "name": "Title"}));
    run(&mut h, "library.add", json!({"library": library, "type": "color", "color": "#336699", "name": "Sea"}));
    click(&mut h, Role::ListItem, "Mine");
    h
}

/// Where the asset called `name` stands.
pub(super) fn tile(h: &H, name: &str) -> egui::Rect {
    let named = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().is_some_and(|label| label.split(", ").any(|part| part == name));
    let panel = h.get_by_role_and_label(Role::TabPanel, "Libraries");
    panel.query_all_by_role(Role::ListItem).find(named).unwrap_or_else(|| panic!("no tile {name}")).rect()
}

#[test]
fn assets_stand_in_their_sections_and_a_selected_one_is_deleted() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = filled(&MemBackend::default());
    let panel = |h: &H, label: &str| h.get_by_role_and_label(Role::TabPanel, "Libraries").get_by_label(label).rect();
    let order = [tile(&h, "Sea"), tile(&h, "Title"), tile(&h, "Outline"), tile(&h, "Badge")];
    assert!(order.windows(2).all(|pair| pair[0].bottom() < pair[1].top()), "colors, character styles, layer styles, graphics: {order:?}");
    assert!(tile(&h, "Title").width() > tile(&h, "Outline").width(), "a character style is a wide card");
    assert!(tile(&h, "#336699").contains_rect(tile(&h, "Sea")), "a color says its value");

    let steps = |h: &H| h.state().session.active().unwrap().history.past_len();
    let before = steps(&h);
    assert!(!enabled(&h, "Delete"));
    let badge = tile(&h, "Badge").center();
    h.drag_at(badge);
    h.drop_at(badge);
    h.run_steps(4);
    assert!(enabled(&h, "Delete"));
    assert_eq!(steps(&h), before, "a click on a graphic leaves the document as it was");
    let below = panel(&h, "Delete").center_top() - vec2(0.0, 12.0);
    h.drag_at(below);
    h.drop_at(below);
    h.run_steps(4);
    assert!(!enabled(&h, "Delete"), "a click on empty space deselects");

    h.drag_at(badge);
    h.drop_at(badge);
    h.run_steps(4);
    // The Delete key is about the asset, not about the layer that is selected in the document.
    let layers = |h: &H| h.state().session.active().unwrap().doc.layers.len();
    let there = layers(&h);
    key(&mut h, Key::Delete);
    h.get_by_label("Are you sure you want to delete \"Badge\"?");
    answer(&mut h, "cancel");
    assert_eq!((layers(&h), steps(&h)), (there, before));
    click(&mut h, Role::Button, "Delete");
    h.get_by_label("Are you sure you want to delete \"Badge\"?");
    answer(&mut h, "proceed");
    assert!(!shown(&h, "Graphics") && shown(&h, "Colors") && !enabled(&h, "Delete"));
}

/// Another program works on the same files: what it did shows when the user comes back to this window.
#[test]
fn a_library_another_program_made_shows_when_the_window_is_back_in_front() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = MemBackend::default();
    let mut h = harness(&files, true);
    // The panel need not show meanwhile.
    show_panel(h.state_mut(), PANEL, Some(false)).unwrap();
    h.input_mut().focused = false;
    h.run_steps(4);
    let id = "0123456789abcdef";
    files.write(&format!("{LIBRARIES_DIR}/{id}.json"), br#"{"format":"photocraft-library","version":1,"name":"Shared"}"#).unwrap();
    files.write(&format!("{LIBRARIES_DIR}/fedcba9876543210.json"), b"damaged").unwrap();
    h.input_mut().focused = true;
    h.run_steps(4);
    show_panel(h.state_mut(), PANEL, Some(true)).unwrap();
    h.run_steps(6);
    assert!(shown(&h, "Shared"));
    let damaged = |label: String| label.contains("Some library files can't be read");
    let panel = h.get_by_role_and_label(Role::TabPanel, "Libraries");
    assert!(panel.children_recursive().filter_map(|node| node.accesskit_node().label()).any(damaged), "and it says what it could not read");

    // The user can come back to a document's own window as well.
    h.input_mut().focused = false;
    h.run_steps(4);
    files.write(&format!("{LIBRARIES_DIR}/{id}.json"), br#"{"format":"photocraft-library","version":1,"name":"Renamed"}"#).unwrap();
    let input = egui::RawInput { events: vec![egui::Event::WindowFocused(true)], ..Default::default() };
    crate::testing::run_ui(&egui::Context::default(), input, |ui| check_window(h.state_mut(), ui.ctx()));
    h.run_steps(4);
    assert!(shown(&h, "Renamed"));
}

/// At the start the app is open before its store. A damaged library is not among the warnings about presets then.
#[test]
fn damaged_libraries_have_a_notice_of_their_own_at_the_start() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = MemBackend::default();
    for id in ["0123456789abcdef", "fedcba9876543210"] {
        files.write(&format!("{LIBRARIES_DIR}/{id}.json"), b"damaged").unwrap();
    }
    let mut h = harness(&MemBackend::default(), false);
    let (loaded, store) = std::sync::mpsc::channel();
    h.state_mut().services.preset_store = Some(store);
    loaded.send(open(Box::new(files))).unwrap();
    h.run_steps(4);
    let status = &h.state().ui.status;
    assert!(!status.contains("preset"), "{status}");
    let notices = crate::notices::shown(h.state(), &h.ctx);
    let (_, lines, _) = notices.iter().find(|(title, ..)| title == "Some libraries could not be loaded").expect("a notice");
    assert_eq!(lines.len(), 2, "{lines:?}");
}

/// Files in a folder that is away for a while, as one on a network can be.
#[derive(Clone, Default)]
struct Remote {
    files: MemBackend,
    away: Arc<AtomicBool>,
}

impl PresetBackend for Remote {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        if self.away.load(Relaxed) { Err("the folder is away".into()) } else { self.files.list() }
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.files.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.files.remove(name)
    }
}

#[test]
fn a_folder_that_is_away_for_a_moment_closes_nothing() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = Remote::default();
    let mut h = harness(&MemBackend::default(), false);
    h.state_mut().session.attach_preset_store(open(Box::new(files.clone())));
    run(&mut h, "library.create", json!({"name": "Mine"}));
    click(&mut h, Role::ListItem, "Mine");
    menu(&mut h, "Rename library");
    write(&mut h, "Ours");
    for away in [true, false] {
        files.away.store(away, Relaxed);
        for focused in [false, true] {
            h.input_mut().focused = focused;
            h.run_steps(4);
        }
    }
    click(&mut h, Role::Button, "Rename");
    assert_eq!(names(&mut h), ["Ours"], "the name typed before is still there");
    assert!(shown(&h, "Start building a library"), "and the library open");
}

/// The pictures of a graphic and of a character style, whose names do not tell what they are.
#[test]
fn previews_show_the_graphic_and_the_font() {
    let h = filled(&MemBackend::default());
    let libraries = h.state().session.libraries().unwrap();
    let library = libraries.list().unwrap().found.remove(0).id;
    let assets: Vec<Asset> = libraries.items(&library).unwrap().found.into_iter().map(|item| item.asset).collect();
    let preview = assets.iter().find_map(|asset| if let Asset::Graphic { preview, .. } = asset { Some(preview) } else { None }).unwrap();
    let graphic = decode(preview).unwrap();
    let middle = graphic[(graphic.width() / 2, graphic.height() / 2)];
    assert!(middle.r() > 200 && middle.g() < 60, "the red box: {middle:?}");
    assert_eq!(graphic[(graphic.width() / 2, 0)].a(), 0, "a flat graphic is not stretched to the square");

    let preview = assets.iter().find_map(|asset| if let Asset::LayerStyle { preview, .. } = asset { Some(preview) } else { None }).unwrap();
    assert!(decode(preview).unwrap().pixels.iter().any(|px| px.a() > 0), "the style on its square");

    let ink = |name: &str, bold: bool| {
        let style = CharStyle { weight: if bold { 700 } else { 400 }, ..Default::default() };
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let image = sample(&mut engine, name, &style, 40, egui::Color32::BLACK);
        let columns = |x: &usize| (0..image.height()).any(|y| image[(*x, y)].a() > 0);
        (image.pixels.iter().map(|px| u64::from(px.a())).sum::<u64>(), (0..image.width()).filter(columns).count(), image.width())
    };
    assert!(ink("Inter", true).0 > ink("Inter", false).0, "a bold style looks bold");
    let (_, long, room) = ink("A family with a very long name indeed", false);
    assert!(long > ink("Inter", false).1 && long < room, "a long name is drawn smaller to fit: {long} of {room}");
}
