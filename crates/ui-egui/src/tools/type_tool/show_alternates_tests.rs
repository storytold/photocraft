//! #19579: the type edit menu's Show Alternates for Selection, through the real canvas and the menu's own entry
//! points. The row follows Clear in a group of its own and is live only for a selection within one line; choosing it
//! opens the glyph alternates popup under the text at once (with the hover preference off), a click on a cell sets
//! that character to the alternate, and the edit stays live throughout.

use craft::keymap::Mods;
use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::canvas_tool_menu::{CanvasToolMenu, EDIT_CLEAR, MenuKind, SHOW_ALTERNATES, available, choose, open_at, rows};
use crate::state::Tool;
use crate::tools::type_tool::layout;

/// Bundled Inter maps both: "1" has alternates, "$" has none. A paragraph break starts a second line.
const TEXT: &str = "1$ 1 word\r1 word";

/// A type layer of [`TEXT`] in edit mode on the canvas, with the glyph alternates preference off: the menu does not
/// depend on it.
fn editing() -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Type;
    app.run("prefs.set", json!({"path": "type.enableGlyphAlternates", "value": false})).unwrap();
    let id = LayerId(app.run("type.create", json!({"text": TEXT, "size": 120, "x": 300, "y": 300})).unwrap()["layer"].as_u64().unwrap());
    let ctx = app.ctx().clone();
    super::super::edit_active(&mut app, &ctx).unwrap();
    let mut h = Harness::builder().allow_missing_glyphs().with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).with_size(vec2(1200.0, 800.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            super::super::controls::CC[5].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    (h, id)
}

/// A point inside character `i`, `f` of the way along its advance, in the upper half of its line.
fn glyph(h: &mut Harness<'static, Box<PhotocraftApp>>, id: LayerId, i: usize, f: f32) -> Pos2 {
    let app = h.state_mut();
    let (l, aff, text) = layout(app, id).unwrap();
    let b = text.char_indices().nth(i).unwrap().0;
    let c = l.clusters.iter().find(|c| c.range.start == b).unwrap().clone();
    let ln = &l.lines[c.line];
    let p = aff.apply(Point::new(f64::from(c.x + c.advance * f), f64::from(ln.baseline - ln.ascent * 0.35)));
    crate::canvas::testing::to_screen(app, [p.x, p.y])
}

fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2) {
    h.hover_at(p);
    h.run_steps(1);
    button(h, p, true);
    button(h, p, false);
    h.run_steps(30);
}

/// A mouse drag from character `from` to character `to` (inclusive): from the left of one to the right of the other.
fn drag_over(h: &mut Harness<'static, Box<PhotocraftApp>>, id: LayerId, from: usize, to: usize) {
    let (a, b) = (glyph(h, id, from, 0.15), glyph(h, id, to, 0.85));
    h.hover_at(a);
    h.run_steps(1);
    button(h, a, true);
    for k in 1..=6 {
        h.hover_at(a + (b - a) * (k as f32 / 6.0));
        h.run_steps(1);
    }
    button(h, b, false);
    h.run_steps(4);
}

fn key(h: &mut Harness<'static, Box<PhotocraftApp>>, key: egui::Key, modifiers: Modifiers) {
    h.event(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    h.run_steps(1);
}

fn selection(h: &Harness<'static, Box<PhotocraftApp>>) -> (usize, usize) {
    let e = h.state().ui.text_edit.clone().expect("the edit stays open");
    (e.anchor.min(e.caret), e.anchor.max(e.caret))
}

/// The type edit menu, opened by a right-click away from the text as the canvas opens it, without a pass in between.
fn open_menu(h: &mut Harness<'static, Box<PhotocraftApp>>) -> CanvasToolMenu {
    let app = h.state_mut();
    assert!(open_at(app, Tool::Type, Mods::NONE, pos2(10.0, 10.0), [1500.0, 850.0], None), "the menu opens");
    let menu = app.ui.canvas_tool_menu.clone().expect("the edit menu opened");
    assert!(matches!(menu.kind, MenuKind::TypeEdit { .. }), "the type edit menu, got {:?}", menu.kind);
    menu
}

/// Whether the menu's Show Alternates for Selection row is live for the current selection; the menu closes again.
fn row_live(h: &mut Harness<'static, Box<PhotocraftApp>>) -> bool {
    let menu = open_menu(h);
    let live = available(h.state(), &menu, SHOW_ALTERNATES);
    h.state_mut().ui.canvas_tool_menu = None;
    live
}

/// Opens the menu and chooses Show Alternates for Selection, as a click on the row does.
fn choose_row(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let menu = open_menu(h);
    assert!(available(h.state(), &menu, SHOW_ALTERNATES), "the row is live");
    let ctx = h.state().ctx().clone();
    choose(h.state_mut(), &ctx, SHOW_ALTERNATES);
    assert!(h.state().ui.canvas_tool_menu.is_none(), "choosing the row closes the menu");
}

/// Whether the alternates popup is in the accessibility tree.
fn popup(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.query_all_by_label("Glyph alternates").next().is_some()
}

/// The popup's cells on screen, in the grid's order.
fn cells(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<egui::Rect> {
    let mut out = Vec::new();
    for n in 1.. {
        let name = format!("Alternate {n} of ");
        let Some(node) = h.query_by_label_contains(&name) else { break };
        out.push(node.rect());
    }
    out
}

fn text(h: &Harness<'static, Box<PhotocraftApp>>, id: LayerId) -> String {
    super::super::text_layer(&h.state().session.active().unwrap().doc, id).expect("a type layer").text.clone()
}

/// The style of character `i` of layer `id`.
fn style_at(h: &Harness<'static, Box<PhotocraftApp>>, id: LayerId, i: usize) -> CharStyle {
    let layer = super::super::text_layer(&h.state().session.active().unwrap().doc, id).expect("a type layer");
    let byte = layer.text.char_indices().nth(i).expect("the character").0;
    let mut start = 0;
    for run in layer.char_runs().iter() {
        if (start..start + run.len).contains(&byte) {
            return run.style.clone();
        }
        start += run.len;
    }
    panic!("no run holds character {i}");
}

/// Whether `style` turns on a glyph alternate feature (`aalt`, `salt`, a stylistic set).
fn sets_an_alternate(style: &CharStyle) -> bool {
    style.features.iter().any(|f| photocraft_text::glyphs::is_alternate_feature(&f.tag) && f.value > 0)
}

#[test]
fn the_row_follows_clear_in_a_group_of_its_own() {
    let (mut h, _) = editing();
    let menu = open_menu(&mut h);
    let groups: Vec<Vec<&str>> = rows(&menu).split(Option::is_none).map(|g| g.iter().flatten().map(|(_, id)| *id).collect()).collect();
    let at = groups.iter().position(|g| g.contains(&SHOW_ALTERNATES)).unwrap_or_else(|| panic!("the row is listed: {groups:?}"));
    assert!(at > 0, "a group comes before it: {groups:?}");
    assert_eq!(groups[at], [SHOW_ALTERNATES], "a group of its own: {groups:?}");
    assert_eq!(groups[at - 1].last(), Some(&EDIT_CLEAR), "right after Clear: {groups:?}");
}

#[test]
fn the_row_is_live_only_for_a_selection_within_one_line() {
    let (mut h, id) = editing();
    let p = glyph(&mut h, id, 0, 0.1);
    click(&mut h, p);
    assert_eq!(selection(&h), (0, 0), "a caret before the first character");
    assert!(!row_live(&mut h), "greyed with only a caret");
    key(&mut h, egui::Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(selection(&h), (0, 1));
    assert!(row_live(&mut h), "live for one character");
    // "word" and the paragraph break up to the "1" that starts the second line.
    drag_over(&mut h, id, 5, 10);
    assert_eq!(selection(&h), (5, 11), "the drag crosses the paragraph break");
    assert!(!row_live(&mut h), "greyed for a selection over two lines");
    // "1$ 1": two words of the first line.
    drag_over(&mut h, id, 0, 3);
    assert_eq!(selection(&h), (0, 4));
    assert!(row_live(&mut h), "live for two words of one line");
    assert!(h.state().ui.text_edit.is_some(), "the edit stays live");
}

#[test]
fn choosing_it_shows_the_alternates_under_the_text_and_a_pick_sets_that_glyph() {
    let (mut h, id) = editing();
    // "1 " with its space: the popup is for the "1", as the reference showed the alternates of "o" for "Hello ".
    drag_over(&mut h, id, 3, 4);
    eprintln!("P after drag {}", super::PROBE.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(selection(&h), (3, 5));
    h.run_steps(120);
    eprintln!("P after 120 {} cc={:?}", super::PROBE.load(std::sync::atomic::Ordering::Relaxed), super::super::controls::CC.iter().map(|c| c.load(std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>());
    assert!(!popup(&h), "with the preference off the drag shows no flyout");
    choose_row(&mut h);
    eprintln!("P after choose {} cc={:?}", super::PROBE.load(std::sync::atomic::Ordering::Relaxed), super::super::controls::CC.iter().map(|c| c.load(std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>());
    h.run_steps(60);
    let dump: Vec<String> = format!("{:#?}", h.root()).lines().filter(|l| l.contains("lyph") || l.contains("lternate") || l.contains("opover")).map(str::to_owned).collect();
    assert!(popup(&h), "the popup shows at once, preference off; probe={} flyout={:?} tree={dump:?}", super::PROBE.load(std::sync::atomic::Ordering::Relaxed), h.state().canvas_tools.type_tool.glyph_flyout);
    let shown = cells(&h);
    assert!(!shown.is_empty(), "the alternates of \"1\" are listed");
    let under = glyph(&mut h, id, 3, 0.5).y;
    assert!(shown[0].top() > under, "the popup hangs under the text: {} vs {under}", shown[0].top());
    assert_eq!(selection(&h), (3, 5), "the selection stays");
    assert!(h.state().ui.text_edit.is_some(), "the edit stays live while it shows");

    let (text_before, first_before, picked_before) = (text(&h, id), style_at(&h, id, 0), style_at(&h, id, 3));
    assert!(!sets_an_alternate(&picked_before), "\"1\" starts with its default glyph: {:?}", picked_before.features);
    let last = *shown.last().expect("a cell");
    click(&mut h, last.center());
    let picked_after = style_at(&h, id, 3);
    assert!(sets_an_alternate(&picked_after), "the picked alternate is set on the \"1\": {:?}", picked_after.features);
    assert_eq!(style_at(&h, id, 0), first_before, "the other \"1\" keeps its glyph");
    assert_eq!(text(&h, id), text_before, "the characters stay");
    assert!(!popup(&h), "the pick closes the popup");
    assert!(h.state().ui.text_edit.is_some(), "the edit stays live after the pick");
}

#[test]
fn a_character_without_alternates_opens_nothing_and_says_why() {
    let (mut h, id) = editing();
    drag_over(&mut h, id, 1, 1);
    assert_eq!(selection(&h), (1, 2), "the \"$\" is selected");
    choose_row(&mut h);
    assert!(h.state().ui.status_error && !h.state().ui.status.is_empty(), "the status line says why: {:?}", h.state().ui.status);
    h.run_steps(4);
    assert!(!popup(&h), "\"$\" has no alternates in the face");
    assert!(h.state().ui.text_edit.is_some(), "the edit stays live");
}
