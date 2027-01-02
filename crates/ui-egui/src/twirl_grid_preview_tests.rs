//! #32297: Twirl shows a square cross of lines twisted by the current angle, drawn from theme tokens with a
//! translated accessible name and description. Changes are announced politely, and the preview takes no keyboard focus.

use craft::theme::contrast_ratio;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::frame::take_output;
use craft::ui::style::StyleCx;
use egui::accesskit::{Live, Role};
use egui::{Color32, Pos2, Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services};

const TWIRL: &str = "filter.distort.twirl";
const PREVIEW_NAME: &str = "Twirl preview";

type App = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

/// Every painted shape in the last frame, with nested groups flattened.
fn painted_shapes(h: &App) -> Vec<Shape> {
    fn collect(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|c| collect(&c.shape, out)),
            other => out.push(other.clone()),
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|c| collect(&c.shape, &mut out));
    out
}

/// The two open cross paths (and their stroke colours) painted inside the `Twirl preview` square.
fn cross_paths(h: &App) -> (Rect, Vec<(Vec<Pos2>, Color32)>) {
    let box_rect = h.get_by_role_and_label(Role::Image, PREVIEW_NAME).rect();
    let inside = box_rect.expand(1.0);
    let paths = painted_shapes(h)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if !path.closed && path.points.len() > 16 && path.points.iter().all(|p| inside.contains(*p)) => {
                let color = match path.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => c,
                    _ => Color32::TRANSPARENT,
                };
                Some((path.points, color))
            }
            _ => None,
        })
        .collect();
    (box_rect, paths)
}

fn current_angle(h: &App, id: DialogId) -> f64 {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog");
    crate::filter_dialog::command_params(TWIRL, dialog.fields())["angle"].as_f64().unwrap()
}

fn preview_description(h: &App) -> Option<String> {
    h.get_by_role_and_label(Role::Image, PREVIEW_NAME).accesskit_node().description()
}

fn preview_announcements(h: &mut App, frames: usize) -> Vec<String> {
    let mut heard = Vec::new();
    for _ in 0..frames {
        h.step();
        for text in take_output(&h.ctx).announcements.into_iter().filter(|text| text.starts_with(PREVIEW_NAME)) {
            assert!(
                h.query_all_by_role(Role::Status).any(|node| {
                    let node = node.accesskit_node();
                    node.live() == Live::Polite && node.label().is_some_and(|label| label.contains(&text))
                }),
                "the polite live region includes {text:?}"
            );
            heard.push(text);
        }
    }
    heard
}

/// Twirl shows the twisted cross on normal open and smart-filter open, redraws on typing, arrows, slider and Reset,
/// draws straight lines at 0, mirrors opposite angles, takes no keyboard focus, and leaves other dialogs untouched.
#[test]
fn twirl_cross_redraws_mirrors_skips_focus_and_works_in_smart_edit() {
    let mut h = harness();
    let id = crate::filter_dialog::open(h.state_mut(), TWIRL).expect("Twirl dialog opens");
    assert!(preview_announcements(&mut h, 4).is_empty(), "opening does not announce a change");
    assert_eq!(preview_description(&h).as_deref(), Some("Cross twisted 50° clockwise"));

    // Square of ~128 px with two open lines, taking no keyboard focus.
    let node = h.get_by_role_and_label(Role::Image, PREVIEW_NAME);
    node.click();
    h.run_steps(2);
    assert!(!h.get_by_role_and_label(Role::Image, PREVIEW_NAME).is_focused(), "clicking the preview gives no keyboard focus");
    let (rect, initial_paths) = cross_paths(&h);
    assert!((rect.width() - rect.height()).abs() < 0.5 && rect.width() >= 96.0, "square preview: {rect:?}");
    assert_eq!(initial_paths.len(), 2, "two cross lines at opening angle");

    // Tab cycle never lands on the preview node.
    for _ in 0..8 {
        h.key_press(egui::Key::Tab);
        h.run_steps(1);
        assert!(h.ctx.memory(|m| m.focused()).is_some());
        assert!(!h.get_by_role_and_label(Role::Image, PREVIEW_NAME).is_focused(), "Tab must skip the preview");
    }

    // Typing 0 straightens both lines along the midlines.
    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Angle")).unwrap().click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("0".into()));
    assert_eq!(preview_announcements(&mut h, 3), ["Twirl preview. Straight cross at 0°"]);
    assert_eq!(preview_description(&h).as_deref(), Some("Straight cross at 0°"));
    assert!(preview_announcements(&mut h, 3).is_empty(), "an idle preview does not repeat the announcement");
    assert_eq!(current_angle(&h, id), 0.0);
    let (_, zero_paths) = cross_paths(&h);
    assert_eq!(zero_paths.len(), 2);
    let (horiz, vert) = if (zero_paths[0].0.first().unwrap().x - zero_paths[0].0.last().unwrap().x).abs()
        > (zero_paths[0].0.first().unwrap().y - zero_paths[0].0.last().unwrap().y).abs()
    {
        (&zero_paths[0].0, &zero_paths[1].0)
    } else {
        (&zero_paths[1].0, &zero_paths[0].0)
    };
    let center = rect.center();
    assert!(horiz.iter().all(|p| (p.y - center.y).abs() < 1.0), "horizontal line is straight at angle 0");
    assert!(vert.iter().all(|p| (p.x - center.x).abs() < 1.0), "vertical line is straight at angle 0");

    // Arrow key bends the lines again.
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_ne!(current_angle(&h, id), 0.0);
    let (_, arrow_paths) = cross_paths(&h);
    assert_ne!(arrow_paths, zero_paths, "arrow key redraws the cross");

    // Slider click redraws to the slider's angle.
    let track = h.get_by_role(Role::Slider).rect();
    let target = egui::pos2(track.left() + track.width() * 0.25, track.center().y);
    h.event(egui::Event::PointerMoved(target));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    let (_, slider_paths) = cross_paths(&h);
    assert_ne!(slider_paths, arrow_paths, "slider redraws the cross");

    // Alt + Reset restores the opening angle (50) and its cross.
    let _ = take_output(&h.ctx);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    assert_eq!(preview_announcements(&mut h, 5), ["Twirl preview. Cross twisted 50° clockwise"]);
    assert_eq!(preview_description(&h).as_deref(), Some("Cross twisted 50° clockwise"));
    let (_, reset_paths) = cross_paths(&h);
    assert_eq!(reset_paths, initial_paths, "Reset restores the opening cross");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(2);

    check_smart_edit(&mut h, &ctx);

    // Other filter dialogs stay unchanged.
    for other in ["filter.distort.pinch", "filter.distort.spherize", "filter.blur.gaussianBlur"] {
        let oid = crate::filter_dialog::open(h.state_mut(), other).unwrap();
        h.run_steps(3);
        assert!(h.query_all_by_role_and_label(Role::Image, PREVIEW_NAME).next().is_none(), "{other} must not show Twirl preview");
        h.state_mut().framework.dialogs.cancel_by_id(&ctx, oid);
        h.run_steps(2);
    }
}

fn check_smart_edit(h: &mut App, ctx: &egui::Context) {
    // Smart-filter edit at +100 and -100: top arm at +100 bends right, and -100 mirrors +100.
    let split = |rect: Rect, paths: &[(Vec<Pos2>, Color32)]| -> (Vec<Pos2>, Vec<Pos2>) {
        // Horizontal line runs from left edge to right edge; vertical line runs from top edge to bottom edge.
        let is_horiz = (paths[0].0.first().unwrap().x - rect.left()).abs() < 4.0;
        if is_horiz { (paths[0].0.clone(), paths[1].0.clone()) } else { (paths[1].0.clone(), paths[0].0.clone()) }
    };
    let smart_pos = crate::filter_dialog::open_smart_edit(h.state_mut(), TWIRL, &Map::from_iter([("angle".into(), json!(100))]), Value::Null).unwrap();
    assert!(preview_announcements(h, 4).is_empty());
    assert_eq!(preview_description(h).as_deref(), Some("Cross twisted 100° clockwise"));
    let (pos_rect, pos_paths) = cross_paths(h);
    assert_eq!(pos_paths.len(), 2);
    let (pos_h, pos_v) = split(pos_rect, &pos_paths);
    let half_w = (pos_rect.center().x - pos_h[0].x).abs();
    let half_h = (pos_rect.center().y - pos_v[0].y).abs();
    let upper_mid = pos_v[pos_v.len() / 4];
    let (exp_u, exp_v) = photocraft_algo::twirl_point(0.0, -0.5, 100.0);
    assert!(exp_u > 0.0 && exp_v < 0.0);
    let expected_mid = egui::pos2(pos_rect.center().x + exp_u * half_w, pos_rect.center().y + exp_v * half_h);
    assert!(
        (upper_mid.x - expected_mid.x).abs() < 1.0 && (upper_mid.y - expected_mid.y).abs() < 1.0,
        "at +100 the vertical top arm bends clockwise toward {expected_mid:?}, got {upper_mid:?}"
    );
    h.state_mut().framework.dialogs.cancel_by_id(ctx, smart_pos);
    h.run_steps(2);

    let smart_neg = crate::filter_dialog::open_smart_edit(h.state_mut(), TWIRL, &Map::from_iter([("angle".into(), json!(-100))]), Value::Null).unwrap();
    assert!(preview_announcements(h, 4).is_empty(), "a new smart-filter dialog has its own preview state");
    assert_eq!(preview_description(h).as_deref(), Some("Cross twisted 100° counterclockwise"));
    let (neg_rect, neg_paths) = cross_paths(h);
    assert_eq!(neg_paths.len(), 2);
    let (neg_h, neg_v) = split(neg_rect, &neg_paths);
    for (p, n) in pos_h.iter().zip(neg_h.iter()) {
        let mirror_x = neg_rect.center().x + (p.x - pos_rect.center().x);
        let mirror_y = neg_rect.center().y - (p.y - pos_rect.center().y);
        assert!((n.x - mirror_x).abs() < 0.5 && (n.y - mirror_y).abs() < 0.5, "horizontal line must mirror across y: {p:?} vs {n:?}");
    }
    for (p, n) in pos_v.iter().zip(neg_v.iter()) {
        let mirror_x = neg_rect.center().x - (p.x - pos_rect.center().x);
        let mirror_y = neg_rect.center().y + (p.y - pos_rect.center().y);
        assert!((n.x - mirror_x).abs() < 0.5 && (n.y - mirror_y).abs() < 0.5, "vertical line must mirror across x: {p:?} vs {n:?}");
    }
    h.state_mut().framework.dialogs.cancel_by_id(ctx, smart_neg);
    h.run_steps(2);
}

/// The preview's line and well tokens stand apart across every built-in theme, and the painted paths use those tokens.
#[test]
fn twirl_preview_uses_theme_tokens_with_contrast_in_every_theme() {
    let mut h = harness();
    let id = crate::filter_dialog::open(h.state_mut(), TWIRL).expect("Twirl dialog opens");
    for theme_id in [
        "proDark",
        "proMedium",
        "proLightGray",
        "proLight",
        "studio",
        "studioLight",
        "classic",
        "adwaita",
        "adwaitaDark",
        "solarizedDark",
        "breezeLight",
        "breezeDark",
        "softDark",
        "softLight",
    ] {
        h.state_mut().run("prefs.set", json!({"path": "interface.theme", "value": theme_id})).unwrap();
        let ctx = h.ctx.clone();
        crate::prefs_ui::tick(h.state_mut(), &ctx, std::time::Instant::now());
        h.run_steps(3);

        let (well_bg, line_fg) = StyleCx::with_root(&h.ctx, |cx| (cx.tokens.color.surface.sunken, cx.tokens.color.text.normal));
        let ratio = contrast_ratio(line_fg, well_bg);
        assert!(ratio >= 4.5, "{theme_id}: text.normal vs surface.sunken contrast {ratio:.2} < 4.5");

        let (rect, paths) = cross_paths(&h);
        assert_eq!(paths.len(), 2, "{theme_id}: two lines");
        assert!(paths.iter().all(|(_, c)| craft::theme::Rgba::from(*c) == line_fg), "{theme_id}: line stroke matches text.normal");
        let has_well_bg = painted_shapes(&h).into_iter().any(|s| {
            matches!(s, Shape::Rect(r) if r.rect.contains(rect.center()) && rect.expand(1.0).contains_rect(r.rect) && craft::theme::Rgba::from(r.fill) == well_bg)
        });
        assert!(has_well_bg, "{theme_id}: well background matches surface.sunken");
    }
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
}

/// `photocraft_algo::twirl_point` and the filter's own `FilterParams::Twirl` stay in lockstep because they share
/// `twirl_unit`.
#[test]
fn twirl_point_matches_filter_inverse_mapping() {
    use photocraft_algo::{FilterParams, apply_tiled};
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_geom::Rect as GRect;
    use photocraft_raster::Surface;

    let area = GRect::new(0, 0, 256, 256);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            surface.write_pixel(x, y, &[(x as f32 + 0.5) / 512.0, (y as f32 + 0.5) / 512.0, 0.0, 1.0]);
        }
    }
    let angle = 100.0;
    let out = apply_tiled(&surface, &FilterParams::Twirl { angle }, area, area, None, 256, Some(area));
    for (x, y) in [(128, 64), (160, 128), (96, 96)] {
        let px = out.pixel(x, y);
        let (sx, sy) = (px[0] * 512.0, px[1] * 512.0);
        let (su, sv) = ((sx - 128.5) / 128.0, (sy - 128.5) / 128.0);
        let (du, dv) = photocraft_algo::twirl_point(su, sv, angle);
        let (dx, dy) = (128.5 + du * 128.0, 128.5 + dv * 128.0);
        assert!((dx - (x as f32 + 0.5)).abs() < 0.05 && (dy - (y as f32 + 0.5)).abs() < 0.05, "({x}, {y}) -> ({dx}, {dy})");
    }
}
