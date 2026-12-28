//! #18226: the Art History Brush's Angle field shows the angle icon directly left of it, in the
//! field's own leading slot, and dragging there scrubs the angle one degree per screen point,
//! clamped at the ends, with no alert.

use craft::behavior::IconId;
use craft::ui::contract::Bind;
use craft::ui::primitives::IconSpec;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::option_cells::number;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 80 x 80 document with the Art History Brush active at angle 0, in the pro theme its bars are
/// drawn in.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    app.session.tools.brush.angle = 0.0;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    app
}

/// The options bar with the Art History Brush active, and the dialog host its alerts open on.
fn bar() -> H {
    let app = app();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The number field whose accessible name is `label`, with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
}

/// The messages of the open framework alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// Drags the icon slot at the Angle field's left edge `dx` points right in four moves.
fn scrub(h: &mut H, dx: f32) {
    let rect = field(h, "Angle").expect("the Angle field").rect();
    let from = rect.left_center() + vec2(8.0, 0.0);
    h.hover_at(from);
    h.run();
    h.drag_at(from);
    h.run();
    for i in 1..=4 {
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.hover_at(from + vec2(dx / 4.0 * i as f32, 0.0));
        h.run();
    }
    h.drop_at(from + vec2(dx, 0.0));
    h.run_steps(2);
}

#[test]
fn dragging_the_angle_icon_scrubs_one_degree_per_point() {
    let mut h = bar();
    scrub(&mut h, 50.0);
    assert_eq!(h.state().session.tools.brush.angle, 50.0, "50 points right is 50 degrees");
    assert!(alerts(&h).is_empty(), "a scrub in range opens no alert: {:?}", alerts(&h));
}

#[test]
fn the_scrub_stops_at_the_ends_of_the_range() {
    let mut h = bar();
    scrub(&mut h, 300.0);
    assert_eq!(h.state().session.tools.brush.angle, 180.0, "clamped at 180");
    scrub(&mut h, -500.0);
    assert_eq!(h.state().session.tools.brush.angle, -180.0, "clamped at -180");
    assert!(alerts(&h).is_empty(), "a clamped scrub opens no alert: {:?}", alerts(&h));
}

/// The shared number cell twice in a row: the Angle field with the Art History Brush's angle icon,
/// and the same cell named "Turn" without an icon, so the icon's slot inside the field can be read
/// against a field that never has one. `None` without a GPU adapter.
fn cells() -> Option<H> {
    // Only creating the renderer may be skipped: it panics when this machine has no GPU adapter.
    // A panic building the cells or drawing the first frame must fail the test, not pass as a skip.
    std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())).ok()?;
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(600.0, 120.0))
        .with_pixels_per_point(1.0)
        .wgpu_setup(crate::gpu_canvas::wgpu_setup())
        .build_ui_state(
            move |ui, _app: &mut Box<PhotocraftApp>| {
                ui.horizontal(|ui| {
                    let mut angle = 0.0f32;
                    let _ =
                        number(tl!("Angle"), Bind::bound(&mut angle), -180.0..=180.0).whole().unit("°").icon(IconSpec::svg(IconId::new("rotate_cw"))).show(ui);
                    let _ = number(tl!("Turn"), Bind::given(0.0f32), -180.0..=180.0).whole().unit("°").show(ui);
                });
            },
            app,
        );
    h.run_steps(4);
    Some(h)
}

#[test]
fn the_angle_icon_is_drawn_in_the_fields_leading_slot() {
    let Some(mut h) = cells() else {
        eprintln!("skipping the angle icon paint: no GPU adapter");
        return;
    };
    let with_icon = field(&h, "Angle").expect("the Angle field").rect();
    let plain = field(&h, "Turn").expect("the Turn field").rect();
    let img = h.render().expect("render");
    // The same cell, value and unit: at the same offset from the field's left edge, the field
    // without the icon has only its padding and the one with it has the glyph.
    let mut drawn = 0;
    let mut seen = 0;
    for dy in -6i32..=6 {
        for dx in 2i32..=10 {
            seen += 1;
            let a = img.get_pixel((with_icon.left() + dx as f32) as u32, (with_icon.center().y + dy as f32) as u32).0;
            let b = img.get_pixel((plain.left() + dx as f32) as u32, (plain.center().y + dy as f32) as u32).0;
            if (0..3).any(|i| a[i].abs_diff(b[i]) > 30) {
                drawn += 1;
            }
        }
    }
    assert!(drawn >= 15, "the icon is painted in the slot: {drawn} of {seen} pixels differ from the same cell without it");
}
