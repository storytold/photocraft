//! #29241: the Channels list scrolls to the channel that became active (a new one, or one targeted by its key) and
//! otherwise stays where the user left it. The whole window runs, as its dock also measures the panel's body.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

type H = Harness<'static, Box<PhotocraftApp>>;

/// More channels than the panel has room for.
const CHANNELS: usize = 24;

/// The app with the Channels panel in front and `CHANNELS` alpha channels made with its New button.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    crate::panel_docking::show_panel(&mut app, "channels", Some(true)).unwrap();
    let mut h = app_harness(app);
    assert!(in_view(&h, "RGB"), "the list starts at the top");
    for n in 1..=CHANNELS {
        h.get_by_label("Create new channel").click();
        h.run_steps(4);
        assert!(in_view(&h, &format!("Alpha {n}")), "the new Alpha {n} is wholly in view");
    }
    assert!(!in_view(&h, "RGB"), "the top scrolled away");
    h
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
fn a_channel_made_active_scrolls_into_view() {
    let mut h = harness();
    let last = format!("Alpha {CHANNELS}");
    tap(&mut h, Key::Num2, Modifiers::COMMAND);
    h.run_steps(8);
    assert!(in_view(&h, "RGB") && !in_view(&h, &last), "the composite's key scrolls back to the top");
    run(&mut h, "channel.target", json!({"channel": CHANNELS - 1}));
    assert!(in_view(&h, &last), "the command scrolls down to the last channel");
}

#[test]
fn the_list_stays_where_the_user_scrolled_it_while_the_active_channel_is_the_same() {
    let mut h = harness();
    wheel_to_top(&mut h);
    assert!(in_view(&h, "RGB"), "the wheel scrolls away from the active channel");
    run(&mut h, "edit.fill", json!({"contents": "white"}));
    assert!(in_view(&h, "RGB"), "an edit does not scroll back");
    // The active last channel gets another index, but stays the active channel.
    run(&mut h, "channel.move", json!({"channel": CHANNELS - 1, "to": CHANNELS - 3}));
    assert!(in_view(&h, "RGB"), "moving the active channel does not scroll back");
    run(&mut h, "channel.move", json!({"channel": 0, "to": CHANNELS - 1}));
    assert!(in_view(&h, "RGB"), "moving another channel past it does not scroll back");
    run(&mut h, "channel.delete", json!({"channel": 0}));
    assert!(in_view(&h, "RGB"), "deleting a channel above it does not scroll back");
}

#[test]
fn deleting_the_active_channel_leaves_the_list_at_its_place() {
    let mut h = harness();
    run(&mut h, "channel.delete", json!({"channel": CHANNELS - 1}));
    assert!(!in_view(&h, "RGB"), "the list does not jump to the composite");
    assert!(in_view(&h, &format!("Alpha {}", CHANNELS - 1)), "the last channel left is in view");
}

/// Another channel is deleted and the composite targeted before the panel draws again: the active channel was not the
/// deleted one, so the composite is revealed.
#[test]
fn the_composite_targeted_after_deleting_another_channel_scrolls_into_view() {
    let mut h = harness();
    assert!(!in_view(&h, "RGB"), "the list is at its end");
    h.state_mut().run("channel.delete", json!({"channel": 0})).unwrap();
    run(&mut h, "channel.target", json!({"channel": "composite"}));
    assert!(in_view(&h, "RGB"), "the composite is in view");
}

/// The layer mask's row goes with its layer: fewer rows without a deleted channel.
#[test]
fn a_channel_made_active_while_the_mask_row_goes_scrolls_into_view() {
    let mut h = harness();
    run(&mut h, "layer.new.layer", json!({"name": "Masked"}));
    run(&mut h, "layer.layerMask.revealAll", json!({}));
    run(&mut h, "channel.target", json!({"channel": "composite"}));
    assert!(in_view(&h, "Masked Mask") && in_view(&h, "RGB"), "the mask's row shows at the top");
    let last = format!("Alpha {CHANNELS}");
    h.state_mut().run("layer.select", json!({"name": "Background"})).unwrap();
    run(&mut h, "channel.target", json!({"channel": CHANNELS - 1}));
    assert!(in_view(&h, &last), "the last channel is in view");
}

/// Two channels can share a name, so the same active name does not mean the same channel.
#[test]
fn a_channel_made_active_under_the_name_of_the_last_one_scrolls_into_view() {
    let mut h = harness();
    run(&mut h, "channel.target", json!({"channel": 0}));
    assert!(in_view(&h, "Alpha 1") && !in_view(&h, &format!("Alpha {}", CHANNELS - 1)), "the first channel is active at the top");
    h.state_mut().run("channel.rename", json!({"channel": CHANNELS - 1, "name": "Alpha 1"})).unwrap();
    run(&mut h, "channel.target", json!({"channel": CHANNELS - 1}));
    assert!(in_view(&h, "Alpha 1") && in_view(&h, &format!("Alpha {}", CHANNELS - 1)), "the list scrolled to the renamed last channel");
}
