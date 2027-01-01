//! #30690: Filter > Blur > Lens Blur. With a depth source, a click in the dialog's preview sets Blur Focal Distance to
//! the depth of the document pixel under it, at every preview zoom, so that spot stays sharp (with Invert too). A drag
//! still pans. The Set Focal Point check box under Source is greyed with source None, and then a click changes nothing.
//! Blur Focal Distance can still be typed and set by automation.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::filter_dialog::{self, command_params, open};

const LENS_BLUR: &str = "filter.blur.lensBlur";
const WIDTH: u32 = 200;
const HEIGHT: u32 = 120;
/// The Set Focal Point check box's key.
const SET_FOCAL_POINT: &str = "setFocalPoint";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The depth level of column `x` in the fixture's ramp: 0 on the left to 255 on the right.
fn level(x: u32) -> f64 {
    (f64::from(x) * 255.0 / f64::from(WIDTH - 1)).round()
}

/// A 200 × 120 document of 2-pixel black and white stripes, with an alpha channel "Depth" that ramps from 0 on the left
/// to 255 on the right, as the reference test does. The composite stays the target.
fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": WIDTH, "height": HEIGHT, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Depth"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.edit("fixture", |doc, active| {
        let fmt = doc.pixel_format();
        let black = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]);
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in (0..WIDTH as i32).step_by(4) {
            surface.fill_rect(photocraft_geom::Rect::new(x, 0, x + 2, HEIGHT as i32), &black);
        }
        for x in 0..WIDTH {
            let depth = (level(x) / 255.0) as f32;
            doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(x as i32, 0, x as i32 + 1, HEIGHT as i32), &[depth]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The Lens Blur dialog over the fixture, drawn by the dialogs' own pass, with `source` as its Source.
fn dialog(source: &str) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    app.use_en_us_number_region();
    let id = open(&mut app, LENS_BLUR).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 1300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    set(&mut h, id, "depthMap", json!(source));
    (h, id)
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn focal(h: &H, id: DialogId) -> f64 {
    fields(h, id).number("focalDistance").expect("a Blur Focal Distance")
}

/// `ui.dialog.set`, as an agent sets a field.
fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
}

/// The preview pane's well.
fn pane(h: &H) -> Rect {
    h.query_all_by_role(Role::Group).find(|n| n.accesskit_node().label().as_deref() == Some("Preview")).expect("the preview pane").rect()
}

/// The picture point at the centre of the pane's view.
fn centre(h: &H, id: DialogId) -> Pos2 {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().preview_centre().expect("the pane shows a picture")
}

/// The pane's zoom, in percent.
fn zoom(h: &H) -> f64 {
    let node = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Zoom")).expect("the zoom field");
    node.accesskit_node().value().unwrap_or_default().trim_end_matches('%').trim().parse().expect("a zoom")
}

/// The proxy factor of the pane's picture: a picture point times it is a document point.
fn factor(h: &H, id: DialogId) -> f64 {
    let app = h.state();
    let doc = &app.session.active().unwrap().doc;
    f64::from(crate::canvas::filter_preview::direct_filter_preview_factor(app, doc, LENS_BLUR, &command_params(LENS_BLUR, &fields(h, id))).max(1))
}

/// The depth level of the document column under picture point `at`.
fn level_at(h: &H, id: DialogId, at: Pos2) -> f64 {
    level(((f64::from(at.x) * factor(h, id)).floor() as u32).min(WIDTH - 1))
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// A plain click at `at`.
fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    button(h, at, true);
    button(h, at, false);
    h.run_steps(3);
}

/// A press at `from`, a drag to `to` in steps, and the release there.
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    for step in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
        h.run_steps(1);
    }
    button(h, to, false);
    h.run_steps(3);
}

/// Presses the pane's Zoom In or Zoom Out button.
fn press_zoom(h: &mut H, label: &str) {
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    click(h, at);
}

/// Centres the pane on document point `at`, as a click on the image under the dialog does.
fn centre_on(h: &mut H, at: [f64; 2]) {
    assert!(crate::filter_preview_ui::centre_on(h.state_mut(), at));
    h.run_steps(3);
}

#[test]
fn a_click_in_the_preview_sets_the_focal_distance_at_every_zoom() {
    let (mut h, id) = dialog("channel:0");
    assert_eq!(focal(&h, id), 0.0);
    let (revision, history) = {
        let st = h.state().session.active().unwrap();
        (st.revision, st.history.past_len())
    };
    let mut seen = Vec::new();
    // From the opening zoom in three steps, then out below it.
    let steps = ["", "Zoom in", "Zoom in", "Zoom in", "Zoom out", "Zoom out", "Zoom out", "Zoom out"];
    for step in steps {
        if !step.is_empty() {
            press_zoom(&mut h, step);
        }
        let shown = zoom(&h);
        centre_on(&mut h, [150.0, 60.0]);
        // A click on the centre of the view picks the picture point the pane centres there.
        let at = centre(&h, id);
        let target = pane(&h).center();
        click(&mut h, target);
        assert_eq!(focal(&h, id), level_at(&h, id, at), "a click on the centre at {shown} %");
        seen.push((shown, focal(&h, id)));
        // A click right of the centre picks the point under it: 12 points there are 12 / zoom picture pixels.
        centre_on(&mut h, [100.0, 60.0]);
        let before = centre(&h, id);
        let target = pane(&h).center() + vec2(12.0, 0.0);
        click(&mut h, target);
        let under = before + vec2((12.0 * 100.0 / shown) as f32, 0.0);
        assert_eq!(focal(&h, id), level_at(&h, id, under), "a click right of the centre at {shown} %");
        assert!(focal(&h, id) > level_at(&h, id, before), "further right is deeper at {shown} %");
    }
    let zooms: Vec<f64> = seen.iter().map(|(zoom, _)| *zoom).collect();
    assert!(zooms.iter().any(|z| *z > 100.0) && zooms.iter().any(|z| *z < 100.0), "the zoom changed: {seen:?}");
    assert!(seen.iter().any(|(_, focal)| *focal == level(150)), "zoomed in, the centre is document column 150: {seen:?}");
    // The click only edits the dialog: no command ran.
    let st = h.state().session.active().unwrap();
    assert_eq!((st.revision, st.history.past_len()), (revision, history));
}

#[test]
fn the_clicked_spot_is_sharp_also_with_invert() {
    for invert in [false, true] {
        let (mut h, id) = dialog("channel:0");
        set(&mut h, id, "invert", json!(invert));
        set(&mut h, id, "radius", json!(20));
        let at = centre(&h, id);
        let target = pane(&h).center();
        click(&mut h, target);
        let x = ((f64::from(at.x) * factor(&h, id)).floor() as u32).min(WIDTH - 1);
        let want = if invert { 255.0 - level(x) } else { level(x) };
        assert_eq!(focal(&h, id), want, "invert {invert}");
        // OK runs the command with the dialog's params: the clicked column keeps its pixels, a far one blurs.
        let params = command_params(LENS_BLUR, &fields(&h, id));
        let app = h.state_mut();
        let read = |app: &PhotocraftApp, x: u32| {
            let st = app.session.active().unwrap();
            let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            surface.read_region(photocraft_geom::Rect::from_xywh(x as i32, 60, 1, 1))
        };
        let far = if x > WIDTH / 2 { 2 } else { WIDTH - 3 };
        let (sharp, blurred) = (read(app, x), read(app, far));
        app.run(LENS_BLUR, params).unwrap();
        assert_eq!(read(app, x), sharp, "invert {invert}: the clicked column {x} stays sharp");
        assert_ne!(read(app, far), blurred, "invert {invert}: column {far} blurs");
    }
}

#[test]
fn a_drag_still_pans_and_leaves_the_focal_distance() {
    let (mut h, id) = dialog("channel:0");
    press_zoom(&mut h, "Zoom in");
    press_zoom(&mut h, "Zoom in");
    centre_on(&mut h, [100.0, 60.0]);
    let before = centre(&h, id);
    let from = pane(&h).center();
    drag(&mut h, from, from + vec2(-60.0, 0.0));
    let after = centre(&h, id);
    assert!(after.x > before.x + 5.0, "the drag pans the picture: {before:?} → {after:?}");
    assert_eq!(focal(&h, id), 0.0, "a drag sets no focal point");
}

#[test]
fn set_focal_point_sits_under_source_and_is_greyed_with_source_none() {
    let (mut h, id) = dialog("none");
    let rows = {
        let spec = photocraft_engine::commands::find(LENS_BLUR).expect("Lens Blur is a command");
        crate::i18n::with_language(crate::i18n::Lang::EN, || filter_dialog::params(h.state_mut(), LENS_BLUR, spec.params))
    };
    let keys: Vec<&str> = rows.iter().map(|p| p.key.as_str()).collect();
    let at = keys.iter().position(|k| *k == "depthMap").expect("a Source row");
    assert_eq!(keys.get(at + 1), Some(&SET_FOCAL_POINT), "{keys:?}");
    let row = &rows[at + 1];
    assert_eq!(row.label.as_str(), "Set Focal Point");
    let check = |h: &H| {
        let node = h.get_by_role_and_label(Role::CheckBox, "Set Focal Point");
        (node.accesskit_node().is_disabled(), node.accesskit_node().toggled())
    };
    assert!(check(&h).0, "greyed with source None");
    assert!(!row.enabled(&fields(&h, id)));
    for source in ["transparency", "layerMask", "channel:0"] {
        set(&mut h, id, "depthMap", json!(source));
        assert!(!check(&h).0, "live with source {source}");
        assert!(row.enabled(&fields(&h, id)), "{source}");
    }
    assert_eq!(check(&h).1, Some(egui::accesskit::Toggled::True), "the dialog opens with it on");
    // A row of the dialog only: the command never gets it.
    let params = command_params(LENS_BLUR, &fields(&h, id));
    assert!(params.get(SET_FOCAL_POINT).is_none(), "{params}");
}

#[test]
fn without_a_depth_source_or_with_set_focal_point_off_a_click_changes_nothing() {
    for (source, on) in [("none", true), ("channel:0", false)] {
        let (mut h, id) = dialog(source);
        if !on {
            set(&mut h, id, SET_FOCAL_POINT, json!(false));
        }
        set(&mut h, id, "focalDistance", json!(33));
        let target = pane(&h).center() + vec2(40.0, 0.0);
        click(&mut h, target);
        assert_eq!(focal(&h, id), 33.0, "source {source}, Set Focal Point {on}");
    }
}

#[test]
fn the_focal_distance_can_still_be_typed_and_set_by_automation() {
    let (mut h, id) = dialog("channel:0");
    set(&mut h, id, "focalDistance", json!(77));
    assert_eq!(focal(&h, id), 77.0);
    assert_eq!(command_params(LENS_BLUR, &fields(&h, id))["focalDistance"], json!(77.0));
    let field = h.get_by_role_and_label(Role::SpinButton, "Focal Distance").rect().center();
    click(&mut h, field);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("120".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(focal(&h, id), 120.0);
}

/// The depth each source gives, read without the dialog, and the points and documents that give none.
#[test]
fn the_focal_distance_is_the_depth_of_the_pixel_from_each_source() {
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    let with = |source: &str, invert: bool| {
        let mut fields = DialogFields::default();
        fields.set("depthMap", source);
        fields.set("invert", invert);
        fields
    };
    let distance = |app: &PhotocraftApp, fields: &DialogFields, at: [f64; 2]| {
        let st = app.session.active().unwrap();
        filter_dialog::lens_blur_focal_distance(&st.doc, st.active_layer, fields, at)
    };
    let channel = with("channel:0", false);
    assert_eq!(distance(&app, &channel, [150.7, 60.0]), Some(level(150)));
    assert_eq!(distance(&app, &with("channel:0", true), [150.0, 60.0]), Some(255.0 - level(150)));
    // The picture's far edge is on the last pixel; points off the document clamp to it.
    assert_eq!(distance(&app, &channel, [200.0, 120.0]), Some(level(WIDTH - 1)));
    assert_eq!(distance(&app, &channel, [-5.0, 1e30]), Some(level(0)));
    for at in [[f64::NAN, 1.0], [1.0, f64::INFINITY]] {
        assert_eq!(distance(&app, &channel, at), None);
    }
    assert_eq!(distance(&app, &with("none", false), [10.0, 10.0]), None);
    assert_eq!(distance(&app, &with("channel:7", false), [10.0, 10.0]), None, "a channel the document lacks");
    assert_eq!(distance(&app, &with("layerMask", false), [10.0, 10.0]), None, "no layer mask");
    // The Background is opaque: as the filter reads it, its transparency is the far end of the depth.
    assert_eq!(distance(&app, &with("transparency", false), [10.0, 10.0]), Some(255.0));
    assert_eq!(distance(&app, &DialogFields::default(), [10.0, 10.0]), None, "no source");
    // A layer's transparency and its mask.
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("depths", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let fmt = layer.surface().unwrap().format();
            let half = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 0.5]);
            layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 50, 50), &half);
            Ok(())
        })
        .unwrap();
    assert_eq!(distance(&app, &with("transparency", false), [10.0, 10.0]), Some(128.0));
    assert_eq!(distance(&app, &with("transparency", false), [100.0, 100.0]), Some(0.0));
    assert_eq!(distance(&app, &with("transparency", true), [100.0, 100.0]), Some(255.0));
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(distance(&app, &with("layerMask", false), [10.0, 10.0]), Some(255.0));
    assert_eq!(distance(&app, &with("layerMask", true), [10.0, 10.0]), Some(0.0));
    // An empty document gives no depth.
    let doc = photocraft_doc::Document::new("empty", photocraft_geom::Size::new(0, 0), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    assert_eq!(filter_dialog::lens_blur_focal_distance(&doc, None, &channel, [0.0, 0.0]), None);
}
