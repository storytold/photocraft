use super::*;
use crate::i18n::Lang;
use craft::ui::testing::pointer::{moved, press};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Layer, LayerId};

fn frame_layer(app: &PhotocraftApp, id: LayerId) -> Layer {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().find_map(|(_, _, l)| (l.id == id).then(|| l.clone())).expect("the frame")
}

fn lens(m: [f64; 6], scales: [f64; 2]) -> [f64; 2] {
    [(m[0] * scales[0]).hypot(m[1] * scales[0]), (m[2] * scales[1]).hypot(m[3] * scales[1])]
}

#[test]
fn linked_dimensions_stay_inside_the_field_limits_after_rounding() {
    use super::properties::resize_scales;
    for (m, edited, target) in [
        ([49.0, 0., 0., 49.0, 0., 0.], 0, 1.0),
        ([2.0, 0., 0., 145.0, 0., 0.], 1, 300_000.0),
        ([2.0, 0., 0., 145.0, 0., 0.], 0, 300_000.0),
        ([1.0, 0., 0., 1.9230769230769231, 0., 0.], 0, 300_000.0),
        ([3.0, 4.0, -8.0, 6.0, 0., 0.], 1, 299_999.9),
    ] {
        let scales = resize_scales(m, edited, target, true).expect("a proportional result");
        let [w, h] = lens(m, scales);
        assert!((1.0..=300_000.0).contains(&w) && (1.0..=300_000.0).contains(&h), "{m:?}: {w} x {h}");
        assert_eq!(scales[0], scales[1], "one shared scale");
    }
}

#[test]
fn linked_subpixel_frames_keep_their_proportions_when_a_result_exists() {
    use super::properties::resize_scales;
    let m = [0.5, 0., 0., 50.0, 0., 0.];
    let [w, h] = lens(m, resize_scales(m, 1, 100.0, true).expect("a proportional result"));
    assert!((w - 1.0).abs() < 1e-9 && (h - 100.0).abs() < 1e-9, "{w} x {h}");
    // No scale takes 0.5 and 300000 inside the limits together: the edit is refused, not made independently.
    let tall = [0.5, 0., 0., 300_000.0, 0., 0.];
    assert_eq!(resize_scales(tall, 1, 100_000.0, true), None);
    assert!(resize_scales(tall, 1, 100_000.0, false).is_some());
}

#[test]
fn linked_field_limits_are_the_sizes_a_linked_edit_writes() {
    use super::properties::{linked_range, resize_scales};
    for (m, edited) in
        [([0.048575, 0., 0., 145.0, 50., 50.], 0), ([0.05025, 0., 0., 150.0, 0., 0.], 0), ([2.0, 0., 0., 145.0, 0., 0.], 1), ([49.0, 0., 0., 49.0, 0., 0.], 0)]
    {
        let range = linked_range(m, edited).expect("a proportional range");
        for end in [*range.start(), *range.end()] {
            let written = resize_scales(m, edited, end, true).map_or(end, |s| lens(m, s)[edited]);
            assert_eq!(written.round(), end.round(), "{m:?} {edited}: proposed {end}, written {written}");
            assert!((1.0..=300_000.0).contains(&end), "{m:?} {edited}: {end}");
        }
    }
    // No shared scale keeps both lengths inside the limits.
    assert_eq!(linked_range([0.5, 0., 0., 300_000.0, 0., 0.], 0), None);
}

#[test]
fn an_unlinked_edit_keeps_the_requested_length_exact() {
    use super::properties::resized_linear;
    let [a, b, c, d] = resized_linear([100.0, 0., 0., 50.0, 0., 0.], 0, 110.0, false).expect("an edit");
    assert_eq!([a, b, c, d], [110.0, 0., 0., 50.0]);
    // The size limits still bind.
    assert_eq!(resized_linear([100.0, 0., 0., 50.0, 0., 0.], 0, 0.5, false).map(|m| m[0].hypot(m[1]) >= 1.0), Some(true));
    assert_eq!(resized_linear([100.0, 0., 0., 50.0, 0., 0.], 0, f64::NAN, false), None);

    // Through the field: the pixel bounds of the frame at X = 0 are exactly as wide as the width entered.
    let (mut h, id) = linked_harness([100.0, 0., 0., 50.0, 0., 0.]);
    h.get_by_label("Constrain proportions").click();
    h.run_steps(4);
    enter(&mut h, 0, "110");
    let frame = frame_layer(h.state(), id).frame.unwrap();
    assert_eq!(frame.transform.m[0], 110.0);
    assert_eq!(frame.bounds().width(), 110);
}

#[test]
fn a_linked_edit_that_clamps_back_to_the_current_size_is_no_edit() {
    use super::properties::resize_scales;
    assert_eq!(resize_scales([2.0, 0., 0., 1.0, 0., 0.], 0, 1.0, true), None);
}

fn linked_harness(m: [f64; 6]) -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 72})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 50})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.run("layer.frame.set", json!({"layer": id.0, "transform": m})).unwrap();
    app.sync_views();
    let mut h =
        Harness::builder().with_size(egui::vec2(400.0, 600.0)).with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default())).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let _language = crate::i18n::language_scope(Lang::EN);
                let l = frame_layer(app, id);
                super::properties(app, ui, &l);
            },
            app,
        );
    h.run_steps(4);
    h.get_by_label("Constrain proportions").click();
    h.run_steps(4);
    (h, id)
}

fn enter(h: &mut Harness<'static, Box<PhotocraftApp>>, index: usize, text: &str) {
    h.query_all_by_role(Role::SpinButton).nth(index).expect("frame field").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

#[test]
fn a_linked_edit_whose_rounded_size_is_at_the_limit_is_stored() {
    let (mut h, id) = linked_harness([1.0, 0., 0., 1.9230769230769231, 0., 0.]);
    enter(&mut h, 0, "300000");
    let [a, b, c, d, ..] = frame_layer(h.state(), id).frame.unwrap().transform.m;
    let (w, ht) = (a.hypot(b), c.hypot(d));
    assert!(w > 100_000.0, "the edit was refused: {w} x {ht}");
    assert!((1.0..=300_000.0).contains(&w) && (1.0..=300_000.0).contains(&ht), "{w} x {ht}");
}

#[test]
fn a_linked_edit_that_changes_nothing_keeps_history_and_redo() {
    let (mut h, id) = linked_harness([2.0, 0., 0., 1.0, 50., 50.]);
    enter(&mut h, 1, "3");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    let before = frame_layer(h.state(), id).frame.unwrap().transform.m;
    let (count, redo) = {
        let history = &h.state().session.active().unwrap().history;
        (history.entries().len(), history.can_redo())
    };
    assert!(redo, "an undone step can be redone");
    enter(&mut h, 0, "1");
    let history = &h.state().session.active().unwrap().history;
    assert_eq!((history.entries().len(), history.can_redo()), (count, redo));
    assert_eq!(frame_layer(h.state(), id).frame.unwrap().transform.m, before);
}

#[test]
fn escape_during_a_scrub_restores_the_size_from_before_it() {
    // Under the field's lower limit a resize back to H = 50 (linked) or W = 0.5 (unlinked) would clamp. The last
    // case scrubs W far enough that the linked H reaches its limit first.
    let subpixel = [0.5, 0., 0., 50.0, 50., 50.];
    for (start, index, linked, travel) in [(subpixel, 1, true, 60.0), (subpixel, 0, false, 60.0), ([100., 0., 0., 50., 50., 50.], 0, true, -100.0)] {
        let (mut h, id) = linked_harness(start);
        if !linked {
            h.get_by_label("Constrain proportions").click();
            h.run_steps(4);
        }
        // A drag on a field that is not being typed into scrubs it.
        let from = h.query_all_by_role(Role::SpinButton).nth(index).expect("frame field").rect().center();
        h.event(moved(from));
        h.run_steps(1);
        h.event(press(from));
        h.run_steps(1);
        for part in [0.25, 0.5, 0.75, 1.0] {
            h.event(moved(from + egui::vec2(travel * part, 0.0)));
            h.run_steps(1);
        }
        assert_ne!(frame_layer(h.state(), id).frame.unwrap().transform.m, start, "linked {linked}: the scrub resizes");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert_eq!(frame_layer(h.state(), id).frame.unwrap().transform.m, start, "linked {linked}: Escape restores");
    }
}

#[test]
fn linked_dimensions_scale_about_the_top_left() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 72})).unwrap();
    let r = app.run("layer.new.frame", json!({"x": 50, "y": 50, "width": 100, "height": 50})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.sync_views();

    let mut h =
        Harness::builder().with_size(egui::vec2(400.0, 600.0)).with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default())).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let _language = crate::i18n::language_scope(Lang::EN);
                let l = frame_layer(app, id);
                super::properties(app, ui, &l);
            },
            app,
        );
    h.run_steps(4);

    let before = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("Constrain proportions").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before);
    for (index, text, expected) in [(0, "160", [160., 80., 50., 50.]), (1, "60", [120., 60., 50., 50.])] {
        let count = h.state().session.active().unwrap().history.entries().len();
        h.query_all_by_role(Role::SpinButton).nth(index).expect("frame field").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);

        let [a, b, c, d, x, y] = frame_layer(h.state(), id).frame.unwrap().transform.m;
        assert_eq!([a.hypot(b), c.hypot(d), x, y], expected, "{index} = {text}");
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), count + 1);
    }
}
