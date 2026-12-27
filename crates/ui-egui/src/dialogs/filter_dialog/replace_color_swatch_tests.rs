//! #26056: After Add to Sample, Replace Color's Color swatch shows the centre of the Lab bounding
//! box of the added samples (orange after red and yellow), not the first sample.

use craft::keymap::{Mods, Platform};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use photocraft_algo::selection::LabRange;
use photocraft_color::convert::{lab_to_srgb, srgb_to_lab};
use photocraft_geom::Rect;
use serde_json::json;

use super::super::open;
use super::{REPLACE_COLOR, SAMPLE_TOOL};
use crate::PhotocraftApp;

/// Four horizontal 10×10 bands: red (x 0..10), yellow (10..20), orange (20..30), blue (30..40).
const RED: [f32; 3] = [1.0, 0.0, 0.0];
const YELLOW: [f32; 3] = [1.0, 1.0, 0.0];
const ORANGE: [f32; 3] = [1.0, 0.5, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

fn banded_app() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 10, "background": "#ff0000"})).unwrap();
    s.edit("colour bands", |doc, id| {
        let surf = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 10, 10), &[RED[0], RED[1], RED[2], 1.0]);
        surf.fill_rect(Rect::new(10, 0, 20, 10), &[YELLOW[0], YELLOW[1], YELLOW[2], 1.0]);
        surf.fill_rect(Rect::new(20, 0, 30, 10), &[ORANGE[0], ORANGE[1], ORANGE[2], 1.0]);
        surf.fill_rect(Rect::new(30, 0, 40, 10), &[BLUE[0], BLUE[1], BLUE[2], 1.0]);
        Ok(())
    })
    .unwrap();
    PhotocraftApp::new(s, crate::Services::default())
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn sample_at(app: &mut PhotocraftApp, x: f64, y: f64, mods: egui::Modifiers) -> bool {
    let consumed = crate::dialogs::canvas_input::pick_dropper(app, [x, y], Mods::from_egui(&mods, Platform::current()));
    passes(app, 1);
    consumed
}

fn lab_box_centre_rgb(colors: &[[f32; 3]]) -> [f32; 3] {
    let labs: Vec<[f32; 3]> = colors.iter().copied().map(srgb_to_lab).collect();
    let range = LabRange::spanning(&labs).expect("at least one colour");
    lab_to_srgb([0, 1, 2].map(|k| 0.5 * (range.lo[k] + range.hi[k])))
}

fn close_rgb(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
}

#[test]
fn add_to_sample_updates_swatch_to_lab_box_centre_and_widens_on_third_click() {
    let mut app = banded_app();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);

    // Plain click on red: swatch shows red.
    assert!(sample_at(&mut app, 5.0, 5.0, egui::Modifiers::NONE));
    assert_eq!(fields_of(&app, id).color("color"), Some(RED));

    // Shift-click yellow: swatch moves off red to the centre of the red+yellow Lab box (an orange).
    assert!(sample_at(&mut app, 15.0, 5.0, egui::Modifiers::SHIFT));
    let two = fields_of(&app, id).color("color").expect("swatch colour");
    let want_two = lab_box_centre_rgb(&[RED, YELLOW]);
    assert_ne!(two, RED, "swatch must not stay on the first sample");
    assert!(two[0] > two[1] && two[1] > two[2], "red + yellow centre is orange: {two:?}");
    assert!(close_rgb(two, want_two), "swatch {two:?} should match Lab box centre {want_two:?}");

    // Third Add to Sample click on blue widens the box and moves the swatch to the new centre.
    assert!(sample_at(&mut app, 35.0, 5.0, egui::Modifiers::SHIFT));
    let three = fields_of(&app, id).color("color").expect("swatch colour");
    let want_three = lab_box_centre_rgb(&[RED, YELLOW, BLUE]);
    assert_ne!(three, two, "a third sample widening the box moves the swatch");
    assert!(close_rgb(three, want_three), "swatch {three:?} should match widened Lab box centre {want_three:?}");

    // Plain Eyedropper click resets the swatch to the clicked colour.
    assert!(sample_at(&mut app, 35.0, 5.0, egui::Modifiers::NONE));
    assert_eq!(fields_of(&app, id).color("color"), Some(BLUE));
}

#[test]
fn add_dropper_tool_updates_swatch_and_subtract_keeps_it() {
    let mut app = banded_app();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);

    // Click red with plain Eyedropper, then switch to the Add to Sample dropper button.
    assert!(sample_at(&mut app, 5.0, 5.0, egui::Modifiers::NONE));
    app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).expect("open dialog").set_field(SAMPLE_TOOL, "add".into());
    passes(&mut app, 1);

    assert!(sample_at(&mut app, 15.0, 5.0, egui::Modifiers::NONE));
    let added = fields_of(&app, id).color("color").expect("swatch colour");
    let want = lab_box_centre_rgb(&[RED, YELLOW]);
    assert!(close_rgb(added, want), "Add dropper swatch {added:?} should match Lab box centre {want:?}");

    // Subtract from Sample (Alt-click) is not measured and keeps the existing swatch.
    assert!(sample_at(&mut app, 25.0, 5.0, egui::Modifiers::ALT));
    assert_eq!(fields_of(&app, id).color("color"), Some(added), "Subtract keeps today's swatch");
}

#[test]
fn add_to_sample_matching_is_unchanged_after_swatch_update() {
    let mut app = banded_app();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);

    assert!(sample_at(&mut app, 5.0, 5.0, egui::Modifiers::NONE));
    assert!(sample_at(&mut app, 15.0, 5.0, egui::Modifiers::SHIFT));
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "fuzziness", json!(40)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "hue", json!(120)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK is enabled");
    passes(&mut app, 3);

    let doc = &app.session.active().unwrap().doc;
    let px = |x: i32| doc.layers[0].surface().unwrap().read_region(Rect::new(x, 5, x + 1, 6));
    let diff = |a: &[f32], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0f32, f32::max);
    assert!(diff(&px(5), RED) > 0.2, "red cell matched and shifted: {:?}", px(5));
    assert!(diff(&px(15), YELLOW) > 0.2, "yellow cell matched and shifted: {:?}", px(15));
    assert!(diff(&px(25), ORANGE) > 0.2, "orange cell inside the red+yellow box shifted: {:?}", px(25));
    assert!(diff(&px(35), BLUE) < 0.01, "blue cell outside the red+yellow box stayed untouched: {:?}", px(35));
}

/// #28499 review: a click on a Pattern Preview copy stores the point the swatch shows, not the document's edge.
#[test]
fn a_click_on_a_pattern_preview_copy_samples_the_point_it_shows() {
    let sample = |x: f64, y: f64| {
        let mut app = banded_app();
        app.ui.view.pattern_preview = true;
        let id = open(&mut app, REPLACE_COLOR).unwrap();
        passes(&mut app, 2);
        assert!(sample_at(&mut app, x, y, egui::Modifiers::NONE));
        super::super::command_params(REPLACE_COLOR, &fields_of(&app, id))
    };
    assert_eq!(sample(45.0, 12.0), sample(5.0, 2.0));
    assert_ne!(sample(45.0, 12.0), sample(39.0, 9.0));
}
