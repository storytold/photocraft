//! Space while the HUD Color Picker is open (#19735): holding it freezes the HUD and the view, and releasing it picks
//! at the pointer.

use craft::behavior::kurbo::Point;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const HUD_CHORD: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

/// A document larger than the window at 100%, so the view has room to pan.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 3000, "height": 2400})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = app_harness(app);
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(24);
    h
}

fn move_to(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

fn secondary(h: &mut H, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers });
    h.run_steps(2);
}

fn space(h: &mut H, pressed: bool) {
    h.event(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// The HUD's colour square: its picking content is the smallest node named "Color" around the HUD's anchor (the Color
/// panel's nodes carry the name too), and the content's height is the square's side.
fn square(h: &H) -> Rect {
    let [x, y] = h.state().ui.color_hud.expect("the HUD is open").anchor;
    let content = h
        .query_all_by_label("Color")
        .map(|node| node.rect())
        .filter(|rect| rect.expand(2.0).contains(pos2(x, y)))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the HUD is shown");
    Rect::from_min_size(content.min, Vec2::splat(content.height()))
}

/// Where the document's origin is on screen: it moves when the view pans.
fn origin(h: &H) -> Pos2 {
    active_view(h.state()).expect("the document canvas is shown").to_screen(Point::ZERO)
}

fn foreground(h: &H) -> [f32; 4] {
    h.state().session.tools.foreground
}

#[test]
fn space_freezes_the_hud_and_the_view_and_its_release_picks_at_the_pointer() {
    let mut h = harness();
    let c = active_view(h.state()).unwrap().rect.center();
    move_to(&mut h, c);
    secondary(&mut h, c, true, HUD_CHORD);
    assert!(crate::color_hud::is_open(&h.state().ui), "the HUD opens");
    // The chord's modifiers come up; the right button stays down.
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    let square = square(&h);
    let (start, view) = (foreground(&h), origin(&h));

    space(&mut h, true);
    // Bottom left of the square is black: a pick there would change the blue foreground.
    let dark = pos2(square.min.x + 2.0, square.max.y - 2.0);
    move_to(&mut h, square.center());
    move_to(&mut h, dark);
    assert_eq!(foreground(&h), start, "a move with Space held picks nothing");
    assert_eq!(origin(&h), view, "a move with Space held does not pan the view");
    assert!(crate::color_hud::is_open(&h.state().ui), "the HUD stays open");

    space(&mut h, false);
    let fg = foreground(&h);
    assert!(fg[..3].iter().all(|v| *v < 0.05), "releasing Space picks at the pointer: {fg:?}");
    assert_eq!(origin(&h), view, "the view stayed put");

    // Moves pick again.
    move_to(&mut h, pos2(square.max.x - 2.0, square.min.y + 2.0));
    let fg = foreground(&h);
    assert!(fg[..3].iter().any(|v| *v > 0.5), "a move after the release picks again: {fg:?}");
    secondary(&mut h, pos2(square.max.x - 2.0, square.min.y + 2.0), false, Modifiers::NONE);
    assert!(!crate::color_hud::is_open(&h.state().ui), "the release closes the HUD");
}
