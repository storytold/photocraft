//! #27035: the toolbar's colour swatches are larger in two tool columns than in one, and work over the larger area.

use super::*;
use egui::accesskit::Role;
use egui::{PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a document, and the Tools palette floating in one column.
fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).expect("new document");
        app
    });
    h.run_steps(4);
    h.state_mut().run("window.panel.float", json!({"panel": "toolbar", "column": true, "x": 350.0, "y": 90.0})).expect("the Tools palette floats");
    h.run_steps(4);
    h
}

fn columns_button(h: &mut H, name: &str) {
    h.query_by_label(name).expect("the floating palette's column button").click();
    h.run_steps(4);
}

fn button(h: &H, name: &str) -> Rect {
    h.get_by_role_and_label(Role::Button, name).rect()
}

fn rail(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Toolbar, "Tools").rect()
}

/// The foreground and the background swatch.
fn swatches(h: &H) -> [Rect; 2] {
    ["Set foreground color", "Set background color"].map(|name| h.get_by_role_and_label(Role::RadioButton, name).rect())
}

fn click(h: &mut H, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn the_swatches_grow_in_two_columns_and_shrink_back_in_one() {
    let mut h = harness();
    let one = swatches(&h);
    columns_button(&mut h, "Show in two columns");
    let two = swatches(&h);

    // Measured in the reference application: 18 px swatches offset by 9 px in one column, about 25 px offset by about
    // 15 px in two.
    let grown = two[0].width() / one[0].width();
    assert!((1.3..1.7).contains(&grown), "the swatches grow by about the measured ratio: {one:?} to {two:?}");
    let offset = |[front, back]: [Rect; 2]| back.min - front.min;
    assert!(offset(two).x > offset(one).x * 1.3 && offset(two).y > offset(one).y * 1.3, "and so does their offset: {one:?} to {two:?}");

    let (rail, pair) = (rail(&h), two[0].union(two[1]));
    assert!(rail.contains_rect(pair) && (pair.center().x - rail.center().x).abs() <= 1.0, "the pair is centred in the toolbar: {pair:?} in {rail:?}");
    let (default, swap) = (button(&h, "Default Foreground and Background Colors (D)"), button(&h, "Switch Foreground and Background Colors (X)"));
    assert!(default.right() <= swap.left() && swap.bottom() <= two[0].top() + 0.5, "the icons stay apart and off the swatches: {default:?} {swap:?} {two:?}");
    let last = button(&h, "Add or generate images");
    assert!(pair.bottom() <= last.top() && last.bottom() <= rail.bottom(), "the toolbar is tall enough for all of its footer: {last:?} in {rail:?}");

    columns_button(&mut h, "Show in one column");
    let back = swatches(&h);
    assert!((back[0].size() - one[0].size()).length() < 0.01, "one column has its own size again: {one:?} then {back:?}");
}

#[test]
fn the_larger_swatches_and_their_arrow_take_clicks() {
    let mut h = harness();
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).expect("set the colours");
    columns_button(&mut h, "Show in two columns");
    let (red, blue) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);

    let swap = button(&h, "Switch Foreground and Background Colors (X)").center();
    click(&mut h, swap);
    assert_eq!((h.state().session.tools.foreground, h.state().session.tools.background), (blue, red), "the arrow switches the colours");

    // The outer corner of each swatch of the larger pair: the two run different actions in `color_chips`. The picker
    // opened by the first click is cancelled before the second.
    let [front, back] = swatches(&h);
    let corners = [(front.min + egui::Vec2::splat(1.5), true), (back.max - egui::Vec2::splat(1.5), false)];
    for (at, foreground) in corners {
        click(&mut h, at);
        assert_eq!(h.state().color_targets.len(), 1, "the click opens one Color Picker");
        let (&id, target) = h.state().color_targets.iter().next().expect("the click opens the Color Picker");
        let edits_clicked = if foreground {
            matches!(target, crate::color_picker_ui::PickTarget::Foreground)
        } else {
            matches!(target, crate::color_picker_ui::PickTarget::Background)
        };
        assert!(edits_clicked, "the picker edits the clicked swatch (foreground: {foreground})");
        crate::dialogs::testing::cancel(h.state_mut(), id).expect("cancel the Color Picker");
        h.run_steps(2);
        assert!(h.state().color_targets.is_empty(), "cancel closes the picker (foreground: {foreground})");
    }
}
