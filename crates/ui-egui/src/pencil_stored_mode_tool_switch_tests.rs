//! #28572: leaving the Pencil, or closing the document, while the target refuses a stored Behind or Clear commits the
//! shown Normal; the pixel layer, a held tool letter and a target change without a tool switch keep the stored mode.

use craft::keymap::Key as HostKey;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Key, Modifiers, ViewportId, vec2};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::{Item, stored};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A pixel layer in an RGB document with Behind or Clear stored for the Pencil.
fn app(mode: Item) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Pencil);
    crate::paint_mouse::sync_tool_brush(&mut app);
    super::choose(&mut app, mode);
    assert_eq!(stored(&app, Tool::Pencil), Some(mode));
    app
}

/// A second document whose only layer refuses the modes.
fn open(app: &mut PhotocraftApp, convert: &str) {
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let bitmap = convert == "image.mode.bitmap";
    if bitmap {
        app.run("image.mode.grayscale", json!({})).unwrap();
    }
    app.run(convert, if bitmap { json!({"method": "threshold"}) } else { json!({}) }).unwrap();
}

/// The mode the Pencil has once it is picked again.
fn back_on_the_pencil(app: &mut PhotocraftApp) -> Option<Item> {
    crate::tool_memory::select(app, Tool::Pencil);
    crate::paint_mouse::sync_tool_brush(app);
    stored(app, Tool::Pencil)
}

/// Runs the passes that take a queued key event, and the one after them that runs the command it fired.
fn deliver(app: &mut PhotocraftApp) {
    for _ in 0..4 {
        testing::frame(app);
    }
}

/// Turns the pen to its eraser end, which stands in for the Pencil in hand.
fn turn_to_eraser_end(app: &mut PhotocraftApp) {
    app.stylus.feed.set(Some(crate::stylus::PenSample { eraser: true, ..Default::default() }));
    testing::window(app, vec2(900.0, 650.0));
    testing::shown(app);
    assert_eq!((app.ui.tool, app.stylus.tool_before_eraser), (Tool::Eraser, Some(Tool::Pencil)));
}

/// Presses `letter` and leaves it down. Its release is a tap however many frames pass in between.
fn press_letter(app: &mut PhotocraftApp, letter: HostKey) {
    app.session.edit_prefs(|p| p.tools.spring_loaded_timing_ms = 10_000);
    testing::window(app, vec2(900.0, 650.0));
    testing::shown(app);
    WindowHost::of(app.ctx()).inject_key(ViewportId::ROOT, letter, Default::default(), true);
    deliver(app);
    assert!(app.ui.spring.is_some(), "the letter is held");
}

fn release_letter(app: &mut PhotocraftApp, letter: HostKey) {
    WindowHost::of(app.ctx()).inject_release(ViewportId::ROOT, None, Released::Key(letter));
    deliver(app);
    assert!(app.ui.spring.is_none(), "the letter came up");
}

#[test]
fn a_tool_switch_on_a_refusing_target_commits_normal() {
    for mode in [Item::Behind, Item::Clear] {
        for target in ["pixels", "image.mode.indexedColor", "image.mode.bitmap", "alpha", "quick mask"] {
            let mut app = app(mode);
            match target {
                "pixels" => {}
                "alpha" => {
                    app.run("channel.new", json!({})).unwrap();
                    assert!(crate::panels::color::alpha_target(&app));
                }
                "quick mask" => drop(app.run(crate::panels::QUICK_MASK, json!({})).unwrap()),
                convert => open(&mut app, convert),
            }
            assert_eq!(stored(&app, Tool::Pencil), Some(mode), "{target}: the target alone keeps the mode");
            crate::tool_memory::select(&mut app, Tool::Brush);
            let wanted = if target == "pixels" { mode } else { Item::Blend(BlendMode::Normal) };
            assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "{target}");
        }
    }
}

#[test]
fn a_tapped_letter_commits_normal_and_a_held_one_keeps_the_mode() {
    for (letter, hold) in [(Key::V, false), (Key::B, false), (Key::V, true)] {
        let mut app = app(Item::Behind);
        // With no time left for a tap, every press of a letter is a hold that springs back.
        app.session.edit_prefs(|p| {
            p.tools.use_shift_key_for_tool_switch = false;
            p.tools.spring_loaded_timing_ms = if hold { 0 } else { 10_000 };
        });
        open(&mut app, "image.mode.indexedColor");
        testing::window(&mut app, vec2(900.0, 650.0));
        testing::key(&mut app, letter, Modifiers::NONE);
        assert_eq!(app.ui.tool == Tool::Pencil, hold, "{letter:?}");
        let wanted = if hold { Item::Behind } else { Item::Blend(BlendMode::Normal) };
        assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "{letter:?}, hold {hold}");
    }
}

/// The pen's eraser end stands in for the Pencil, so a tapped letter gives up the Pencil, not the Eraser.
#[test]
fn a_tap_from_the_pen_eraser_over_the_pencil_commits_normal() {
    let mut app = app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    turn_to_eraser_end(&mut app);
    press_letter(&mut app, HostKey::V);
    release_letter(&mut app, HostKey::V);
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)));
}

/// The target at the press decides, not the one at the release.
#[test]
fn quick_mask_toggled_while_a_tapped_letter_is_down_changes_nothing() {
    for masked_at_press in [true, false] {
        let mut app = app(Item::Behind);
        if masked_at_press {
            app.run(crate::panels::QUICK_MASK, json!({})).unwrap();
        }
        press_letter(&mut app, HostKey::V);
        app.run(crate::panels::QUICK_MASK, json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.quick_mask.is_some(), !masked_at_press);
        release_letter(&mut app, HostKey::V);
        assert_eq!(app.ui.tool, Tool::Move);
        // Back on the pixel layer, so picking the Pencil again shows what the tap left stored.
        if !masked_at_press {
            app.run(crate::panels::QUICK_MASK, json!({})).unwrap();
        }
        let wanted = if masked_at_press { Item::Blend(BlendMode::Normal) } else { Item::Behind };
        assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "Quick Mask at the press: {masked_at_press}");
    }
}

/// The committed Normal changes the session brush, which the Move tool leaves with the Pencil: the saved last brush
/// has to follow, or Behind comes back after a restart.
#[test]
fn the_committed_normal_is_saved_as_the_last_brush() {
    let ctx = egui::Context::default();
    let mut app = app(Item::Behind);
    crate::last_brush::persist(&mut app, &ctx);
    assert_eq!(app.session.prefs().last_brush["brush"]["behind"], json!(true));
    open(&mut app, "image.mode.indexedColor");
    crate::tool_memory::select(&mut app, Tool::Move);
    assert_eq!(app.ui.brush_tool, Tool::Pencil, "the Move tool has no brush, so the Pencil keeps the session brush");
    assert!(!app.session.tools.brush.behind);
    crate::last_brush::persist(&mut app, &ctx);
    assert_ne!(app.session.prefs().last_brush["brush"]["behind"], json!(true));
}

#[test]
fn closing_the_active_indexed_document_commits_normal() {
    for (active, convert, eraser_end) in
        [(1, "image.mode.indexedColor", false), (1, "image.mode.indexedColor", true), (0, "image.mode.indexedColor", false), (1, "image.mode.bitmap", false)]
    {
        let mut app = app(Item::Clear);
        open(&mut app, convert);
        app.run("document.activate", json!({"document": active})).unwrap();
        if eraser_end {
            turn_to_eraser_end(&mut app);
        }
        app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
        assert_eq!(app.session.documents().len(), 1);
        let commits = active == 1 && convert == "image.mode.indexedColor";
        let wanted = if commits { Item::Blend(BlendMode::Normal) } else { Item::Clear };
        assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "document {active} active, {convert}, eraser end {eraser_end}");
    }
}

/// A Pencil only its held letter picked is not the tool in hand, so closing the document commits nothing. Neither does
/// closing it with an Eraser that only its held letter picked over the pen's eraser end.
#[test]
fn closing_an_indexed_document_while_the_pencil_letter_is_held_keeps_the_mode() {
    let mut app = app(Item::Behind);
    // B picks its group's last-used tool.
    app.ui.remember_group_tool(Tool::Pencil);
    crate::tool_memory::select(&mut app, Tool::Move);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::B);
    assert_eq!(app.ui.tool, Tool::Pencil);
    app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
    release_letter(&mut app, HostKey::B);
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Behind));

    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    turn_to_eraser_end(&mut app);
    press_letter(&mut app, HostKey::V);
    assert_eq!(app.ui.tool, Tool::Move);
    press_letter(&mut app, HostKey::E);
    assert_eq!((app.ui.tool, app.stylus.tool_before_eraser), (Tool::Eraser, Some(Tool::Pencil)));
    app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Behind));
}

/// A letter held over the Pencil on a refusing target whose tool then becomes lasting another way settles the mode: the
/// toolbar, a menu or automation picking a tool, the pen's eraser end coming in and out, or a type edit. Picking the
/// Pencil again keeps the stored mode.
#[test]
fn a_held_letters_tool_made_lasting_another_way_commits_normal() {
    // The pen's eraser end stands in for the Pencil: picking Hand explicitly gives up the Pencil, not the Eraser.
    let mut app = app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    turn_to_eraser_end(&mut app);
    press_letter(&mut app, HostKey::V);
    crate::tool_memory::select(&mut app, Tool::Hand);
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)), "explicit pick over the eraser end");

    // A tool set outside the toolbar while the letter is down.
    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::V);
    app.ui.tool = Tool::Hand;
    deliver(&mut app);
    assert!(app.ui.spring.is_none());
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)), "tool set outside the toolbar");

    // The pen flips to its eraser end while the letter is down and a tick runs before the tip comes back.
    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::V);
    app.stylus.feed.set(Some(crate::stylus::PenSample { eraser: true, ..Default::default() }));
    testing::shown(&mut app);
    assert_eq!((app.ui.tool, app.stylus.tool_before_eraser), (Tool::Eraser, Some(Tool::Move)));
    deliver(&mut app);
    assert!(app.ui.spring.is_none());
    app.stylus.feed.set(Some(crate::stylus::PenSample { eraser: false, ..Default::default() }));
    testing::shown(&mut app);
    assert_eq!(app.ui.tool, Tool::Move, "the tip gives back the letter's tool");
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)), "eraser end flipped during the hold");

    // The Pencil in hand again keeps the mode.
    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::V);
    app.ui.tool = Tool::Pencil;
    deliver(&mut app);
    assert!(app.ui.spring.is_none());
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Behind), "Pencil in hand again");

    // A type edit begun with the held Type tool keeps the tool.
    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::T);
    assert_eq!(app.ui.tool, Tool::Type);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: 0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "pencil".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    crate::spring_tools::tick(&mut app, &egui::Context::default());
    assert!(app.ui.spring.is_none());
    app.ui.text_edit = None;
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)), "type edit");
}

/// A Close waiting for a running save judges the tab and the tool it was made with.
#[test]
fn a_close_that_waited_keeps_the_tab_and_tool_of_its_request() {
    use crate::discard_ui::CloseOrigin;
    // (tab active at the request, tab active at the resume, tool at the resume, commits)
    for (at_request, at_resume, tool_at_resume, commits) in
        [(1, 1, Tool::Pencil, true), (1, 0, Tool::Pencil, true), (1, 1, Tool::Move, true), (0, 1, Tool::Pencil, false)]
    {
        let mut app = app(Item::Behind);
        open(&mut app, "image.mode.indexedColor");
        app.run("document.activate", json!({"document": at_request})).unwrap();
        crate::tool_memory::select(&mut app, Tool::Pencil);
        let origin = CloseOrigin::capture(&app);
        // Meanwhile another tab or tool is chosen.
        app.run("document.activate", json!({"document": at_resume})).unwrap();
        crate::tool_memory::select(&mut app, tool_at_resume);
        app.close_request_active = Some(origin);
        app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
        assert!(app.close_request_active.is_none());
        assert_eq!(app.session.documents().len(), 1);
        let wanted = if commits { Item::Blend(BlendMode::Normal) } else { Item::Behind };
        assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "active {at_request} at the request, {at_resume} at the resume, {tool_at_resume:?}");
    }

    // A Move at the request is not made a Pencil by selecting it while the save runs.
    let mut app = app(Item::Behind);
    crate::tool_memory::select(&mut app, Tool::Move);
    open(&mut app, "image.mode.indexedColor");
    let origin = CloseOrigin::capture(&app);
    crate::tool_memory::select(&mut app, Tool::Pencil);
    app.close_request_active = Some(origin);
    app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
    assert!(app.close_request_active.is_none());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(stored(&app, Tool::Pencil), Some(Item::Behind));
}

/// A held letter decided at its press that the Pencil is given up on a refusing target: picking a tool explicitly while
/// the letter is down settles it, whatever tab is active by then.
#[test]
fn an_explicit_pick_while_a_letter_is_held_settles_the_pencil_the_press_found() {
    let mut app = app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::V);
    app.run("document.activate", json!({"document": 0})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Hand);
    assert_eq!(back_on_the_pencil(&mut app), Some(Item::Blend(BlendMode::Normal)));

    // The Pencil picked explicitly while the letter is down is the tool in hand again: the mode stays.
    let mut app = self::app(Item::Behind);
    open(&mut app, "image.mode.indexedColor");
    press_letter(&mut app, HostKey::V);
    crate::tool_memory::select(&mut app, Tool::Pencil);
    assert_eq!(stored(&app, Tool::Pencil), Some(Item::Behind));
}

/// A close settles the Behind or Clear its request found stored, not one chosen while it waited.
#[test]
fn a_close_that_waited_leaves_a_mode_chosen_after_its_request() {
    use crate::discard_ui::CloseOrigin;
    let mut app = app(Item::Behind);
    super::choose(&mut app, Item::Blend(BlendMode::Normal));
    open(&mut app, "image.mode.indexedColor");
    let origin = CloseOrigin::capture(&app);
    assert_eq!((origin.tool, origin.stored), (Tool::Pencil, false));
    app.run("document.activate", json!({"document": 0})).unwrap();
    super::choose(&mut app, Item::Behind);
    app.close_request_active = Some(origin);
    app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(stored(&app, Tool::Pencil), Some(Item::Behind));
}
