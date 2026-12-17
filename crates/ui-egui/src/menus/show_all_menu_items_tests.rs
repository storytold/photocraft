//! #14333: a menu with items hidden in Edit › Menus ends with a separator and Show All Menu Items; choosing it opens
//! the menu again with every item shown, and a ⌘-click (Ctrl+click) on the title does the same, for that open only.
//! Builds on hectorviov's tests in #14884.

use craft::host::target::Os;
use craft::menu::Node;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;

type H = Harness<'static, Box<PhotocraftApp>>;

const HIDDEN: [&str; 3] = ["edit.fade", "file.new", "edit.transform.skew"];

/// A document, with Edit › Fade…, File › New… and Edit › Transform › Skew hidden.
fn app() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.session.edit_prefs(|p| p.menus.hidden = HIDDEN.map(String::from).to_vec());
    Ok(app)
}

/// The app in a window that draws its own menu bar, tall enough for the whole Edit menu.
fn harness() -> Result<H, String> {
    let app = app()?;
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let mut h = app_harness(app);
    h.set_size(egui::vec2(1440.0, 2000.0));
    h.run_steps(4);
    Ok(h)
}

fn show_all(path: &str) -> String {
    format!("{}{path}", crate::menus::SHOW_ALL_ITEM)
}

/// The command ids and separators of `nodes`, submenus by `<name>`.
fn ids(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .map(|node| match node {
            Node::Item(item) => item.command.id.clone(),
            Node::Separator => "---".into(),
            Node::Submenu { label, .. } => format!("<{label}>"),
            _ => String::new(),
        })
        .collect()
}

fn menu<'a>(bar: &'a craft::menu::MenuBar, title: &str) -> Result<&'a [Node], String> {
    bar.menus.iter().find(|m| m.english.as_deref().unwrap_or(&m.title) == title).map(|m| m.children.as_slice()).ok_or(format!("no {title} menu"))
}

fn submenu<'a>(nodes: &'a [Node], name: &str) -> Result<&'a [Node], String> {
    nodes
        .iter()
        .find_map(|node| match node {
            Node::Submenu { label, children, .. } if label == name => Some(children.as_slice()),
            _ => None,
        })
        .ok_or(format!("no {name} submenu"))
}

/// A press and release on the node labelled `label`, with `modifiers` held, then a few passes.
fn click(h: &mut H, label: &str, modifiers: Modifiers) -> Result<(), String> {
    let pos = h.query_by_label(label).ok_or(format!("no {label} on screen"))?.rect().center();
    h.event(Event::PointerMoved(pos));
    h.step();
    h.event(Event::ModifiersChanged(modifiers));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(6);
    Ok(())
}

/// Escape until the menus are closed: one press closes a submenu the pointer opened, the next its menu.
fn escape(h: &mut H) {
    for _ in 0..4 {
        for pressed in [true, false] {
            h.event(Event::Key { key: Key::Escape, physical_key: Some(Key::Escape), pressed, repeat: false, modifiers: Modifiers::NONE });
            h.step();
        }
        h.run_steps(4);
        if !craft::ui::menu::bar::is_open(&h.ctx) {
            return;
        }
    }
}

fn shown(h: &H, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

#[test]
fn a_menu_with_hidden_items_ends_with_show_all_menu_items() -> Result<(), String> {
    let app = app()?;
    let bar = crate::menus::fresh_bar(&app);
    let edit = ids(menu(&bar, "Edit")?);
    assert_eq!(edit[edit.len() - 2..], ["---".to_owned(), show_all("Edit")], "Edit ends with a separator and the row, after its submenus");
    let transform = ids(submenu(menu(&bar, "Edit")?, "Transform")?);
    assert_eq!(transform.last(), Some(&show_all("Edit > Transform")), "a submenu with a hidden item ends with its own row");
    assert_eq!(ids(menu(&bar, "File")?).last(), Some(&show_all("File")));
    for hidden in HIDDEN {
        assert!(!crate::menus::menu_rows(&app).iter().any(|row| row.command.id == hidden), "{hidden} is hidden");
    }
    for top in ["Image", "Layer", "Select", "Filter", "View", "Help"] {
        assert!(!ids(menu(&bar, top)?).iter().any(|id| id.starts_with(crate::menus::SHOW_ALL_ITEM)), "{top} hides nothing: no row");
    }
    let mut plain = app;
    plain.session.edit_prefs(|p| p.menus.hidden.clear());
    assert!(!crate::menus::menu_rows(&plain).iter().any(|row| row.command.id.starts_with(crate::menus::SHOW_ALL_ITEM)), "nothing hidden: no row");
    Ok(())
}

#[test]
fn choosing_show_all_menu_items_reopens_the_menu_whole_for_one_open() -> Result<(), String> {
    let mut h = harness()?;
    click(&mut h, "Edit", Modifiers::NONE)?;
    assert!(!shown(&h, "Fade…") && shown(&h, "Show All Menu Items"), "Edit hides Fade… and ends with the row");
    click(&mut h, "Show All Menu Items", Modifiers::NONE)?;
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Edit is open again");
    assert!(shown(&h, "Fade…"), "with Fade… shown");
    assert!(!shown(&h, "Show All Menu Items"), "and without the row");
    assert_eq!(h.state().session.prefs().menus.hidden, HIDDEN, "the saved menu set is unchanged");
    escape(&mut h);
    click(&mut h, "Edit", Modifiers::NONE)?;
    assert!(!shown(&h, "Fade…") && shown(&h, "Show All Menu Items"), "the next plain open hides it again");
    Ok(())
}

#[test]
fn a_command_click_on_a_title_shows_every_item_for_that_open() -> Result<(), String> {
    let mut h = harness()?;
    click(&mut h, "Edit", Modifiers::COMMAND)?;
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Ctrl+click opens Edit");
    assert!(shown(&h, "Fade…") && !shown(&h, "Show All Menu Items"), "every item, no row");
    escape(&mut h);
    click(&mut h, "Edit", Modifiers::NONE)?;
    assert!(!shown(&h, "Fade…"), "a plain open hides it again");
    Ok(())
}

#[test]
fn moving_to_another_menu_ends_the_whole_view() -> Result<(), String> {
    let mut h = harness()?;
    click(&mut h, "Edit", Modifiers::COMMAND)?;
    assert!(shown(&h, "Fade…"), "Ctrl+click shows Edit whole");
    for title in ["File", "Edit"] {
        let pos = h.query_by_label(title).ok_or(format!("no {title} title"))?.rect().center();
        h.event(Event::PointerMoved(pos));
        h.run_steps(6);
    }
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Edit is open again");
    assert!(!shown(&h, "Fade…") && shown(&h, "Show All Menu Items"), "back from File, Edit hides Fade… again");
    Ok(())
}

#[test]
fn the_overflow_menu_taking_a_whole_menu_s_place_ends_it() -> Result<(), String> {
    let mut h = harness()?;
    // Narrow enough that the later titles fold into the overflow menu, while Edit keeps its own title.
    h.set_size(egui::vec2(560.0, 2000.0));
    h.run_steps(6);
    let more = ["…", "Menu"].into_iter().find(|label| shown(&h, label)).ok_or("the bar folds titles into an overflow menu")?;
    click(&mut h, "Edit", Modifiers::COMMAND)?;
    assert!(shown(&h, "Fade…"), "Ctrl+click shows Edit whole");
    for title in [more, "Edit"] {
        let pos = h.query_by_label(title).ok_or(format!("no {title} title"))?.rect().center();
        h.event(Event::PointerMoved(pos));
        h.run_steps(6);
    }
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Edit is open again");
    assert!(!shown(&h, "Fade…") && shown(&h, "Show All Menu Items"), "back from the overflow menu, Edit hides Fade… again");
    Ok(())
}

#[test]
fn agents_see_and_run_the_row() -> Result<(), String> {
    let mut app = app()?;
    let ctx = app.ctx().clone();
    let id = show_all("Edit");
    assert!(crate::menus::model(&mut app, &ctx).rows().iter().any(|row| row.command.id == id), "ui.menu.list's rows hold the row");
    let reply = crate::menus::invoke(&mut app, &ctx, &id, json!({}))?;
    let listed: Vec<&str> = reply["items"].as_array().ok_or("an item list")?.iter().filter_map(|item| item["id"].as_str()).collect();
    assert!(listed.contains(&"edit.fade") && listed.contains(&"edit.transform.skew"), "Edit with every item: {listed:?}");
    assert!(!listed.iter().any(|id| id.starts_with(crate::menus::SHOW_ALL_ITEM)), "and no row: {listed:?}");
    let file = crate::menus::model(&mut app, &ctx).rows().iter().any(|row| row.command.id == show_all("File"));
    assert!(file, "File keeps its row");
    assert!(crate::menus::invoke(&mut app, &ctx, &show_all("Nowhere"), json!({})).is_err(), "a row of no menu is an error");
    Ok(())
}
