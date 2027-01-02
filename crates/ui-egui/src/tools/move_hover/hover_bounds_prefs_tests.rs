//! #18994: Preferences › Guides, Grid & Slices › Hover layer bounds. The three settings exist with
//! the reference's defaults, the width is held to 0.5-3 px on both paths that write it (the command
//! and a hand-edited settings file), both colours validate as colours, all three rows show on the
//! page, the rollover outline is 1 px in Line Color on the layer's edge pixels, and Panel Color (never
//! Line Color) tints the hovered Layers row.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::parse_prefs_json;
use serde_json::json;

use super::{hover_line_rgb, rollover};
use crate::PhotocraftApp;
use crate::prefs::prefs_ui::{apply_window, hover_color_entries, open_preferences};

type H = Harness<'static, Box<PhotocraftApp>>;

const LINE: &str = "guidesGridAndSlices.hoverLineColor";
const WIDTH: &str = "guidesGridAndSlices.hoverLineWidth";
const PANEL: &str = "guidesGridAndSlices.hoverPanelColor";

/// A document with one painted layer at 8,8-24,24 and an empty layer on top, the Move tool current.
fn app_with_hover_target() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app
}

/// Whether the engine accepts `value` for the preference `path`.
fn set_pref(app: &mut PhotocraftApp, path: &str, value: serde_json::Value) -> bool {
    app.session.execute("prefs.set", json!({"path": path, "value": value})).is_ok()
}

/// The other path into the model: a hand-edited settings file. The width is held to the range there
/// too, and a colour that is no `#rrggbb` keeps its default and is named as invalid.
#[test]
fn a_hand_edited_settings_file_clamps_the_width_and_keeps_the_default_for_a_bad_colour() {
    let text = r##"{"version":3,"guidesGridAndSlices":{"hoverLineColor":"zzzzzz","hoverLineWidth":99,"hoverPanelColor":"#ffff4a"}}"##;
    let (saved, invalid) = parse_prefs_json(text).unwrap();
    let g = &saved.prefs.guides_grid_and_slices;
    assert_eq!(g.hover_line_width, 3.0, "99 in the file lands on the high end, not on 99");
    assert_eq!(g.hover_line_color, "#4a84ff", "a colour that is no #rrggbb keeps the default");
    assert!(invalid.iter().any(|p| p.path() == LINE), "{LINE} is reported: {invalid:?}");
    assert_eq!(g.hover_panel_color, "#ffff4a", "a good colour in the file is kept");
    let low = r#"{"version":3,"guidesGridAndSlices":{"hoverLineWidth":0.1}}"#;
    let (saved, _) = parse_prefs_json(low).unwrap();
    assert_eq!(saved.prefs.guides_grid_and_slices.hover_line_width, 0.5, "0.1 in the file lands on the low end");
}

#[test]
fn hover_colors_are_color_paths_and_only_a_hex_value_is_stored() {
    assert!(photocraft_engine::prefs::is_color(LINE), "Line Color is a colour row");
    assert!(photocraft_engine::prefs::is_color(PANEL), "Panel Color is a colour row");
    let mut app = app_with_hover_target();
    assert!(!set_pref(&mut app, LINE, json!("nonsense")), "text that is no colour is refused");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_color, "#4a84ff", "the refused entry changed nothing");
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_color, "#ff4a4a", "Light Red stores as #ff4a4a");
}

/// Line Color offers Custom… above the nine colours; Panel Color is the same list without it.
#[test]
fn panel_color_lists_the_same_colours_as_line_color_but_no_custom_entry() {
    let line = hover_color_entries(true);
    let panel = hover_color_entries(false);
    let labels = |entries: &[craft::ui::contract::Entry<Option<&'static str>>]| -> Vec<String> {
        entries.iter().filter(|e| !e.is_separator()).map(|e| e.label().as_str().to_owned()).collect()
    };
    assert_eq!(labels(&line)[0], "Custom…", "Line Color starts with Custom…");
    assert_eq!(labels(&panel), labels(&line)[1..], "Panel Color lists the same nine colours");
    assert!(!labels(&panel).iter().any(|l| l == "Custom…"), "Panel Color has no Custom…");
    assert_eq!(labels(&panel).len(), 9, "nine named colours");
}

/// The page shows the two colour dropdowns and the width combo. A width outside 0.5-3 is held to the closest end with the
/// measured alert; text that is no number alerts as the field is left and at Enter (#20995), and keeps the last value.
#[test]
fn the_page_shows_the_three_rows_and_the_width_field_alerts_on_what_it_cannot_take() {
    let mut h = hover_window();
    assert!(combo(&h, "Line Color").is_some(), "the Line Color dropdown is on the page");
    assert!(combo(&h, "Panel Color").is_some(), "the Panel Color dropdown is on the page");
    assert!(field(&h, "width").is_some(), "the width combo is on the page");

    let ends = format!("{} and {}", local("0.5000 Pixels"), local("3.0000 Pixels"));
    for (typed, landed) in [("0", 0.5), ("99", 3.0)] {
        type_number(&mut h, "width", typed, egui::Key::Tab);
        assert_eq!(alerts(&h), [format!("A value between {ends} is required. Closest value inserted.")], "{typed} px alerts");
        dismiss_alert(&mut h);
        assert_eq!(drafted(&h), landed, "{typed} px lands on {landed} px");
    }
    type_number(&mut h, "width", &local("1.5"), egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "1.5 px is inside the range");
    assert_eq!(drafted(&h), 1.5, "1.5 px is kept");
    for key in [egui::Key::Tab, egui::Key::Enter] {
        type_number(&mut h, "width", "abc", key);
        let invalid = format!("Invalid numeric entry. A number between {ends} is required. Restored last valid value.");
        assert_eq!(alerts(&h), [invalid], "text that is no number alerts at {key:?}");
        dismiss_alert(&mut h);
        assert_eq!(drafted(&h), 1.5, "the last valid value stays");
    }
    apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.hover_line_width, 1.5);
}

/// The command path behaves like the field: the closest end, not a refusal.
#[test]
fn prefs_set_holds_the_width_to_the_range_instead_of_refusing_it() {
    let mut app = app_with_hover_target();
    for (typed, landed) in [(0.25, 0.5), (1.5, 1.5), (3.5, 3.0)] {
        assert!(set_pref(&mut app, WIDTH, json!(typed)), "{typed} is taken, not refused");
        assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, landed, "{typed} lands on {landed}");
    }
    assert!(!set_pref(&mut app, WIDTH, json!("ten")), "text that is no number is refused");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, 3.0, "the refused entry changed nothing");
}

#[test]
fn the_outline_looks_up_never_panel_color() {
    let mut app = app_with_hover_target();
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    assert!(set_pref(&mut app, PANEL, json!("#ffff4a")), "Panel Color Yellow is accepted");
    assert_eq!(hover_line_rgb(&app), [0xff, 0x4a, 0x4a], "the outline follows Line Color");
    assert_ne!(hover_line_rgb(&app), [0xff, 0xff, 0x4a], "Panel Color never tints the canvas outline");
}

/// The layer the reference measured: 200 by 150 pixels at (400, 300).
const LAYER: [f64; 4] = [400.0, 300.0, 600.0, 450.0];

/// The lines one frame strokes in `color` on a 1000 by 800 document shown at 100 %, centred on
/// [`LAYER`], with `paint` drawing over it: each line's traced box, tessellated ink box and width.
fn canvas_lines(color: egui::Color32, paint: impl Fn(&mut egui::Ui, egui::Rect) + 'static) -> Vec<(egui::Rect, egui::Rect, f32)> {
    use craft::behavior::CanvasView;
    use craft::behavior::kurbo::{Point, Size};
    use craft::ui::canvas::Canvas;
    use craft::ui::contract::ShowContainer as _;
    use egui::epaint::{ColorMode, Mesh, TessellationOptions, Tessellator};
    let mut fixture = craft::ui::testing::Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(500.0, 375.0), 1.0);
        let _ = Canvas::new("Document").document(Size::new(1000.0, 800.0)).view(view).show(ui, |ui, body| paint(ui, body.rect));
    });
    fixture.settle();
    let options = TessellationOptions { feathering: false, coarse_tessellation_culling: false, ..Default::default() };
    let mut tessellator = Tessellator::new(1.0, options, [1, 1], Vec::new());
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match &shape {
            egui::Shape::Path(path) if path.stroke.color == ColorMode::Solid(color) => {
                let mut mesh = Mesh::default();
                tessellator.tessellate_shape(shape.clone(), &mut mesh);
                let ink = egui::Rect::from_points(&mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>());
                Some((egui::Rect::from_points(&path.points), ink, path.stroke.width))
            }
            _ => None,
        })
        .collect()
}

/// #18994: the rollover outline is 1 px in Line Color on the layer's first and last pixel row and
/// column - for a 200x150 layer at 400,300 the pixels x 400 and 599, y 300 and 449 - and nothing of it
/// lies outside the layer. The layer's own edge on the screen comes from a path outline, which the
/// framework strokes centred on the path it is given.
#[test]
fn the_rollover_strokes_line_color_on_the_layers_edge_pixels() {
    use craft::behavior::kurbo::{Rect as DocRect, Shape as _};
    use craft::ui::canvas_controls::{HoverOutline, HoverShape};
    use craft::ui::contract::Show as _;
    let mut app = app_with_hover_target();
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    let rgb = hover_line_rgb(&app);
    let [x0, y0, x1, y1] = LAYER;
    let layer = DocRect::new(x0, y0, x1, y1);
    let marker = egui::Color32::from_rgb(0, 255, 0);
    let edge = canvas_lines(marker, move |ui, at| {
        let path = HoverShape::Path(layer.to_path(0.1));
        let _ = HoverOutline::new("Edge", Some(path)).color(craft::ui::style::DataColor::new(marker)).show_at(ui, at);
    });
    let lines = canvas_lines(egui::Color32::from_rgb(0xff, 0x4a, 0x4a), move |ui, at| {
        let _ = rollover(Some(HoverShape::Rect(layer)), rgb).show_at(ui, at);
    });
    let edge = edge.first().expect("the layer's edge is traced").0;
    assert_eq!(lines.len(), 1, "one Light Red line and no halo: {lines:?}");
    let (traced, ink, width) = lines[0];
    assert_eq!(width, 1.0, "1 px wide, not the stored width");
    // Document pixel `n` on this 100 % view spans screen `edge.min + (n - 400)` to one pixel further.
    let doc_x = |x: f32| f64::from(x - edge.min.x) + x0;
    let doc_y = |y: f32| f64::from(y - edge.min.y) + y0;
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-3, "{what}: {got} against {want}");
    near(doc_x(ink.min.x), 400.0, "the left ink starts on pixel column 400");
    near(doc_x(traced.min.x + 0.5), 401.0, "and covers column 400 alone");
    near(doc_x(ink.max.x), 600.0, "the right ink ends after pixel column 599");
    near(doc_x(traced.max.x - 0.5), 599.0, "and covers column 599 alone");
    near(doc_y(ink.min.y), 300.0, "the top ink starts on pixel row 300");
    near(doc_y(traced.min.y + 0.5), 301.0, "and covers row 300 alone");
    near(doc_y(ink.max.y), 450.0, "the bottom ink ends after pixel row 449");
    near(doc_y(traced.max.y - 0.5), 449.0, "and covers row 449 alone");
}

/// The tint `tint` composited over an opaque row of grey `grey`.
fn over_grey(tint: egui::Color32, grey: u8) -> [u8; 3] {
    let a = f32::from(tint.a()) / 255.0;
    // `Color32` keeps premultiplied channels, so the tint's share is already in them.
    let mix = |c: u8| (f32::from(c) + f32::from(grey) * (1.0 - a)).round() as u8;
    [mix(tint.r()), mix(tint.g()), mix(tint.b())]
}

/// #18994: Panel Color is the hovered Layers row's tint, both from the row and from the canvas
/// rollover (the panel paints both with it). Yellow over the reference's dark panel grey gives the
/// measured (148, 148, 76); Line Color never reaches the row.
#[test]
fn panel_color_yellow_tints_the_hovered_row_as_measured_and_line_color_does_not() {
    let mut app = app_with_hover_target();
    let light_blue = super::hover_panel_tint(&app);
    assert!(set_pref(&mut app, PANEL, json!("#ffff4a")), "Panel Color Yellow is accepted");
    let yellow = super::hover_panel_tint(&app);
    assert_ne!(yellow, light_blue, "the row tint follows Panel Color");
    // The reference's dark panel grey under the row: (148 - 0.4 * 255) / 0.6.
    let got = over_grey(yellow, 77);
    for (channel, (got, want)) in got.iter().zip([148u8, 148, 76]).enumerate() {
        assert!(got.abs_diff(want) <= 1, "channel {channel}: {got:?} against the measured (148, 148, 76)");
    }
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Line Color Light Red is accepted");
    assert_eq!(super::hover_panel_tint(&app), yellow, "Line Color does not change the row tint");
}

// The Preferences window harness, as the grid row tests drive it.

/// The Guides, Grid & Slices page open on an English, unedited session: the dialogs alone, without the window behind.
fn hover_window() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
    open_preferences(&mut app, "guidesGridAndSlices");
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

/// The width the open window would save.
fn drafted(h: &H) -> f64 {
    let open = h.state().framework.dialogs.open_dialogs();
    let values = open.iter().find_map(|dialog| dialog.fields.as_ref()?.get("values")).expect("the Preferences draft");
    values["guidesGridAndSlices"]["hoverLineWidth"].as_f64().expect("a number")
}

fn named<'a>(h: &'a H, role: Role, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(role).into_iter().find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case(label)))
}

fn combo<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    named(h, Role::ComboBox, label)
}

fn field<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    named(h, Role::SpinButton, label)
}

/// Types `text` over the width field's value, then presses `key`.
fn type_number(h: &mut H, label: &str, text: &str, key: egui::Key) {
    // A pointer click, as a user gives it: the page's search box keeps the keyboard focus against a click action. The
    // rows sit below the window's fold on the page, so the field is scrolled to first, as a user scrolls to it.
    field(h, label).unwrap_or_else(|| panic!("missing number field {label}")).scroll_to_me();
    h.run_steps(30);
    let at = field(h, label).unwrap_or_else(|| panic!("missing number field {label}")).rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(4);
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn dismiss_alert(h: &mut H) {
    h.get_by_role_and_label(Role::AlertDialog, "Preferences").get_by_label("OK").click();
    h.run_steps(4);
}

/// A number as this machine's locale writes it, as the alert words it.
fn local(number: &str) -> String {
    let mark = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    number.replace('.', &mark.to_string())
}
