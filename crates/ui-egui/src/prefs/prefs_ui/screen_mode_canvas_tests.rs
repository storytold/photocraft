//! #25948: Preferences › Interface shows a Color / Border grid with a row for each screen mode and one for artboards.
//! Each row edits its own slot only, and the canvas draws the border of the slot in use.
use craft::ui::shell::ScreenMode;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{CanvasBorder, Interface, PasteboardSlot, SavedPrefsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const ROWS: [&str; 4] = ["Standard Screen Mode", "Full Screen with Menus", "Full Screen", "Artboards"];

/// Preferences open on the Interface page.
fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "interface");
        app
    });
    h.run_steps(5);
    h
}

/// The open window's draft of the Interface page.
fn draft(h: &H) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).unwrap().fields.unwrap()["values"]["interface"].clone()
}

/// The keys whose value differs between two drafts.
fn changed(before: &Value, after: &Value) -> Vec<String> {
    after.as_object().unwrap().iter().filter(|(key, value)| before.get(key.as_str()) != Some(value)).map(|(key, _)| format!("interface.{key}")).collect()
}

fn choose(h: &mut H, list: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, list).scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run_steps(4);
    h.query_all_by_role(Role::ListBoxOption)
        .find(|n| n.accesskit_node().label().as_deref() == Some(entry))
        .unwrap_or_else(|| panic!("{entry} in {list}"))
        .click();
    h.run_steps(4);
}

#[test]
fn the_grid_lists_the_four_rows_in_order_with_their_defaults_and_the_note() {
    let h = window();
    let select = |name: String| {
        let node = h.get_by_role_and_label(Role::ComboBox, &name);
        (node.rect(), node.accesskit_node().value().unwrap_or_default())
    };
    let rows: Vec<_> = ROWS.iter().map(|row| (select(format!("{row} color")), select(format!("{row} border")))).collect();
    let shown: Vec<_> = rows.iter().map(|(color, border)| (color.1.as_str(), border.1.as_str())).collect();
    assert_eq!(shown, [("Default", "Drop Shadow"), ("Default", "Drop Shadow"), ("Black", "None"), ("Default", "Line")]);
    assert!(rows.windows(2).all(|pair| pair[0].0.0.bottom() <= pair[1].0.0.top()), "the rows go top to bottom: {rows:?}");
    for (color, border) in &rows {
        assert!(color.0.right() <= border.0.left(), "Border stands right of Color");
        assert!((color.0.left() - rows[0].0.0.left()).abs() < 0.5 && (border.0.left() - rows[0].1.0.left()).abs() < 0.5, "the lists line up in columns");
    }
    assert!(h.query_all_by_label_contains("GPU drawing in RGB documents").next().is_some(), "the note about the Artboards row");
    h.get_by_role_and_label(Role::Image, "Note");
}

#[test]
fn searching_either_old_row_name_finds_the_grid() {
    for query in ["canvas color", "canvas border"] {
        let mut h = window();
        h.get_by_label("Search settings").click();
        h.run_steps(2);
        h.get_by_label("Search settings").type_text(query);
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::ComboBox, "Artboards border").is_some(), "{query}");
    }
}

#[test]
fn each_list_changes_only_its_own_rows_setting() {
    let mut h = window();
    for (slot, row) in PasteboardSlot::ALL.into_iter().zip(ROWS) {
        let before = draft(&h);
        choose(&mut h, &format!("{row} color"), "Light Gray");
        let colored = draft(&h);
        assert_eq!(changed(&before, &colored), [slot.color_key()]);
        let border = if slot == PasteboardSlot::Artboards { "None" } else { "Line" };
        choose(&mut h, &format!("{row} border"), border);
        assert_eq!(changed(&colored, &draft(&h)), [slot.border_key()]);
    }
    crate::prefs_ui::apply_window(h.state_mut()).unwrap();
    let saved = &h.state().session.prefs().interface;
    assert_eq!(PasteboardSlot::ALL.map(|slot| saved.border(slot)), [CanvasBorder::Line, CanvasBorder::Line, CanvasBorder::Line, CanvasBorder::None]);
}

#[test]
fn select_custom_color_sets_the_row_it_was_picked_in() {
    let mut h = window();
    let before = draft(&h);
    choose(&mut h, "Artboards color", "Select Custom Color…");
    h.get_by_role_and_label(Role::Dialog, "Color Picker (Artboards Canvas Color)");
    let id = h.state().framework.dialogs.open_dialogs().last().unwrap().id;
    let ctx = h.ctx.clone();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#2a5d3c");
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let after = draft(&h);
    assert_eq!(changed(&before, &after), ["interface.artboardsCanvasColor", "interface.artboardsCanvasCustomColor"]);
    assert_eq!((&after["artboardsCanvasColor"], &after["artboardsCanvasCustomColor"]), (&json!("custom"), &json!("#2a5d3c")));
}

#[test]
fn an_old_border_loads_as_the_standard_rows_and_prefs_set_checks_every_border() {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(&json!({"interface": {"canvasBorder": "none"}}).to_string()).unwrap();
    let borders = |interface: &Interface| PasteboardSlot::ALL.map(|slot| interface.border(slot));
    assert_eq!(borders(&session.prefs().interface), [CanvasBorder::None, CanvasBorder::DropShadow, CanvasBorder::None, CanvasBorder::Line]);
    for slot in PasteboardSlot::ALL {
        let before = borders(&session.prefs().interface);
        let to = if session.prefs().interface.border(slot) == CanvasBorder::Line { CanvasBorder::None } else { CanvasBorder::Line };
        session.execute("prefs.set", json!({"path": slot.border_key(), "value": to.name()})).unwrap();
        let after = borders(&session.prefs().interface);
        for (i, other) in PasteboardSlot::ALL.into_iter().enumerate() {
            assert_eq!(after[i], if other == slot { to } else { before[i] }, "{other:?} after setting {slot:?}");
        }
        assert!(session.execute("prefs.set", json!({"path": slot.border_key(), "value": "dotted"})).is_err(), "an unknown border is refused");
    }
}

/// What the canvas paints, once it has settled.
fn painted(h: &mut H) -> String {
    h.run_steps(4);
    h.output().shapes.iter().map(|clipped| format!("{:?}", clipped.shape)).collect()
}

#[test]
fn the_canvas_draws_the_border_of_the_slot_in_use() {
    use crate::canvas::canvas_tool_menu::tests::harness;
    for (mode, artboard, used) in [
        (ScreenMode::Standard, false, PasteboardSlot::Standard),
        (ScreenMode::FullScreenWithMenuBar, false, PasteboardSlot::FullScreenWithMenus),
        (ScreenMode::FullScreen, false, PasteboardSlot::FullScreen),
        (ScreenMode::Standard, true, PasteboardSlot::Artboards),
        (ScreenMode::FullScreen, true, PasteboardSlot::Artboards),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        if artboard {
            app.run("layer.new.artboard", json!({"rect": [8, 8, 32, 32]})).unwrap();
        }
        app.ui.tool = crate::state::Tool::RectMarquee;
        app.ui.view.screen_mode = mode;
        for slot in PasteboardSlot::ALL {
            app.run("prefs.set", json!({"path": slot.border_key(), "value": "none"})).unwrap();
        }
        let mut h = harness(app);
        let plain = painted(&mut h);
        assert_eq!(painted(&mut h), plain, "the canvas has settled");
        for slot in PasteboardSlot::ALL {
            for border in ["dropShadow", "line"] {
                h.state_mut().run("prefs.set", json!({"path": slot.border_key(), "value": border})).unwrap();
                let shown = painted(&mut h);
                assert_eq!(shown != plain, slot == used, "{border} on {slot:?} in {mode:?}, artboard {artboard}");
            }
            h.state_mut().run("prefs.set", json!({"path": slot.border_key(), "value": "none"})).unwrap();
        }
    }
}
