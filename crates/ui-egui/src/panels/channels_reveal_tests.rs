//! #29241: the Channels list scrolls to the channel that became active (a new one, or one targeted by its key) and
//! otherwise stays where the user left it. One test runs the whole window, as its dock also measures the panel's body; the
//! others ask `reveal` which row a pass scrolls to.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{Row, reveal, rows};
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

type H = Harness<'static, Box<PhotocraftApp>>;

/// More channels than the panel has room for.
const CHANNELS: usize = 24;

/// The app with the Channels panel in front and `CHANNELS` alpha channels, the last one active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    for _ in 0..CHANNELS {
        app.run("channel.new", json!({})).unwrap();
    }
    crate::panel_docking::show_panel(&mut app, "channels", Some(true)).unwrap();
    app
}

/// The rows' view: the lowest of the nodes named Channels that hold rows (the tab is one row high, the panel around
/// the list also holds the footer).
fn list(h: &H) -> Rect {
    let named = h.query_all_by_label("Channels").map(|node| node.rect()).filter(|rect| rect.height() > 100.0);
    named.min_by(|a, b| a.height().total_cmp(&b.height())).expect("the rows list is shown")
}

/// Whether the row `name` is drawn wholly inside the rows' view. A row's node is cut to the view, down to no height for
/// a row outside it, so the row must be as high as the highest one.
fn in_view(h: &H, name: &str) -> bool {
    let list = list(h);
    let rows = || h.query_all_by_role(Role::ListItem).filter(|row| list.contains_rect(row.rect()));
    let full = rows().map(|row| row.rect().height()).fold(0.0, f32::max);
    rows().any(|row| row.accesskit_node().label().as_deref() == Some(name) && row.rect().height() > full - 1.0)
}

fn run(h: &mut H, id: &str, params: serde_json::Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(8);
}

fn wheel_to_top(h: &mut H) {
    let over = list(h).center();
    h.hover_at(over);
    h.event(Event::MouseWheel {
        source: MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, 5000.0),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
}

#[test]
fn a_channel_made_active_scrolls_into_view_and_the_list_stays_where_the_user_scrolled_it() {
    let mut h = app_harness(app());
    let last = format!("Alpha {CHANNELS}");
    run(&mut h, "channel.target", json!({"channel": 0}));
    run(&mut h, "channel.target", json!({"channel": CHANNELS - 1}));
    assert!(in_view(&h, &last) && !in_view(&h, "RGB"), "the command scrolls down to the last channel");
    tap(&mut h, Key::Num2, Modifiers::COMMAND);
    h.run_steps(8);
    assert!(in_view(&h, "RGB") && !in_view(&h, &last), "the composite's key scrolls back to the top");
    h.get_by_label("Create new channel").click();
    h.run_steps(8);
    assert!(in_view(&h, &format!("Alpha {}", CHANNELS + 1)), "the New button's channel is wholly in view");
    wheel_to_top(&mut h);
    assert!(in_view(&h, "RGB"), "the wheel scrolls away from the active channel");
    run(&mut h, "edit.fill", json!({"contents": "white"}));
    assert!(in_view(&h, "RGB"), "an edit does not scroll back");
    run(&mut h, "channel.move", json!({"channel": CHANNELS, "to": CHANNELS - 2}));
    assert!(in_view(&h, "RGB"), "moving the active channel does not scroll back");

    run(&mut h, "channel.target", json!({"channel": CHANNELS}));
    assert!(in_view(&h, &last) && !in_view(&h, "RGB"), "the list is at its end");
    run(&mut h, "channel.delete", json!({"channel": CHANNELS}));
    assert!(!in_view(&h, "RGB"), "deleting the active channel does not jump to the composite");
    let left = h.state().session.active().unwrap().doc.channels.last().unwrap().name.clone();
    assert!(in_view(&h, &left), "the last channel left is in view");
}

/// The row the next pass scrolls to after `commands` ran between two passes.
fn revealed(app: &mut PhotocraftApp, commands: &[(&str, serde_json::Value)]) -> Option<Row> {
    let pass = |app: &PhotocraftApp| reveal(app.ctx(), app.session.active().unwrap(), &rows(app));
    pass(app);
    for (id, params) in commands {
        app.run(id, params.clone()).unwrap();
    }
    pass(app)
}

/// A move, or a channel deleted above it, gives the active channel another index, but it stays the active one.
#[test]
fn the_list_stays_while_the_active_channel_is_the_same_under_another_index() {
    let mut app = app();
    app.run("channel.target", json!({"channel": CHANNELS - 1})).unwrap();
    assert_eq!(revealed(&mut app, &[("channel.move", json!({"channel": CHANNELS - 1, "to": CHANNELS - 3}))]), None, "the active channel moved");
    assert_eq!(revealed(&mut app, &[("channel.move", json!({"channel": 0, "to": CHANNELS - 1}))]), None, "another one moved past it");
    assert_eq!(revealed(&mut app, &[("channel.delete", json!({"channel": 0}))]), None, "one above it deleted");
}

/// Deleting the active channel falls back to the composite, which the list does not jump to. With another channel deleted
/// before the composite is targeted, the active channel was not the deleted one, so the composite is revealed.
#[test]
fn the_composite_scrolls_into_view_when_targeted_but_not_after_deleting_the_active_channel() {
    let mut app = app();
    assert_eq!(revealed(&mut app, &[("channel.delete", json!({"channel": CHANNELS - 1}))]), None, "the active channel deleted");
    app.run("channel.target", json!({"channel": CHANNELS - 2})).unwrap();
    let commands = [("channel.delete", json!({"channel": 0})), ("channel.target", json!({"channel": "composite"}))];
    assert_eq!(revealed(&mut app, &commands), Some(Row::Composite), "another one deleted, then the composite targeted");
}

/// The layer mask's row goes with its layer: fewer rows without a deleted channel.
#[test]
fn a_channel_made_active_while_the_mask_row_goes_scrolls_into_view() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Masked"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(rows(&app).iter().any(|row| row.key == Row::LayerMask), "the mask has a row");
    let commands = [("layer.select", json!({"name": "Background"})), ("channel.target", json!({"channel": CHANNELS - 1}))];
    assert_eq!(revealed(&mut app, &commands), Some(Row::Alpha(CHANNELS - 1)));
}

/// Two channels can share a name, so the same active name does not mean the same channel.
#[test]
fn a_channel_made_active_under_the_name_of_the_last_one_scrolls_into_view() {
    let mut app = app();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    let commands = [("channel.rename", json!({"channel": CHANNELS - 1, "name": "Alpha 1"})), ("channel.target", json!({"channel": CHANNELS - 1}))];
    assert_eq!(revealed(&mut app, &commands), Some(Row::Alpha(CHANNELS - 1)));
}
