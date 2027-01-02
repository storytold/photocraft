//! #27445: Brush Settings greys the rows the active tool, or the Brush in a Bitmap document, cannot use. With the Move
//! tool, Color Replacement and Spot Healing (#28358) the page and its values are empty too, and so is the stroke
//! preview. The stored settings stay.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::paint::Control;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// Pages with an enable box, in the page list's order.
const PANES: [&str; 7] = ["Shape Dynamics", "Scattering", "Texture", "Dual Brush", "Color Dynamics", "Transfer", "Brush Pose"];
/// Switch rows: their one check box is named by the page.
const SWITCHES: [&str; 5] = ["Noise", "Wet Edges", "Build-up", "Smoothing", "Protect Texture"];

fn pages() -> impl Iterator<Item = &'static str> {
    PANES.into_iter().chain(SWITCHES)
}

/// The Brush Settings panel over an RGB document, with every page's stored flag on.
fn panel(tool: Tool) -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = tool;
    app.ui.brush_section = 0;
    let brush = &mut app.session.tools.brush;
    brush.shape_dynamics.enabled = true;
    brush.scattering.enabled = true;
    brush.texture.enabled = true;
    brush.dual_brush.enabled = true;
    brush.color_dynamics.enabled = true;
    brush.transfer.enabled = true;
    brush.pose.enabled = true;
    brush.noise = true;
    brush.wet_edges = true;
    brush.build_up = true;
    brush.smoothing.enabled = true;
    brush.protect_texture = true;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 820.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn pick(h: &mut Panel, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(2);
}

fn convert(h: &mut Panel, modes: &[&str]) {
    for mode in modes {
        h.state_mut().run(mode, json!({})).unwrap();
    }
    h.run_steps(2);
}

/// The page's check box: "Enable {page}" on a pane row, the page's name on a switch row.
fn check_box<'h>(h: &'h Panel, page: &str) -> egui_kittest::Node<'h> {
    let label = if SWITCHES.contains(&page) { page.to_owned() } else { format!("Enable {page}") };
    h.query_all_by_role(Role::CheckBox)
        .find(|node| node.accesskit_node().label().as_deref() == Some(label.as_str()))
        .unwrap_or_else(|| panic!("the {label} check box"))
}

fn greyed(h: &Panel) -> Vec<&'static str> {
    let greyed: Vec<_> = pages().filter(|page| check_box(h, page).accesskit_node().is_disabled()).collect();
    for page in pages() {
        let lock = h.get_by_label(&format!("Lock: {page}")).accesskit_node().is_disabled();
        assert_eq!(lock, greyed.contains(&page), "{page}: the lock follows its row");
    }
    greyed
}

fn ticked(h: &Panel) -> Vec<&'static str> {
    pages().filter(|page| check_box(h, page).accesskit_node().toggled() == Some(Toggled::True)).collect()
}

/// Presses every page's check box and lock.
fn press_all(h: &mut Panel, pages: &[&str]) {
    for page in pages {
        check_box(h, page).click();
        h.run_steps(2);
        h.get_by_label(&format!("Lock: {page}")).click();
        h.run_steps(2);
    }
}

#[test]
fn a_tools_unused_rows_are_greyed_keep_their_tick_and_take_no_input() {
    let mut h = panel(Tool::Brush);
    let stored = h.state().session.tools.brush.clone();
    // Each tool's greyed rows, and the rows among them that show clear instead of the stored tick: the Pencil's strokes
    // ignore Build-up (`section_cleared`).
    for (tool, unused, clear) in [
        (Tool::Eraser, &["Color Dynamics", "Wet Edges"][..], &[][..]),
        (Tool::CloneStamp, &["Color Dynamics", "Smoothing"], &[]),
        (Tool::Pencil, &["Wet Edges", "Build-up"], &["Build-up"]),
        (Tool::ArtHistoryBrush, &["Build-up"], &[]),
        (Tool::BackgroundEraser, &["Build-up"], &[]),
        (Tool::Blur, &["Build-up"], &[]),
        (Tool::Sharpen, &["Build-up"], &[]),
        (Tool::Smudge, &["Build-up"], &[]),
        (Tool::Healing, &["Build-up"], &[]),
    ] {
        pick(&mut h, tool);
        assert_eq!(greyed(&h), unused, "{tool:?}");
        let shown: Vec<_> = pages().filter(|page| !clear.contains(page)).collect();
        assert_eq!(ticked(&h), shown, "{tool:?}: a greyed row keeps showing its stored tick unless it is listed clear");
        press_all(&mut h, unused);
        assert_eq!(h.state().session.tools.brush, stored, "{tool:?}: presses on greyed rows change nothing");
        pick(&mut h, Tool::Brush);
        assert!(greyed(&h).is_empty(), "the Brush in RGB uses every row");
    }
}

#[test]
fn a_bitmap_document_greys_the_brushs_wet_edges_and_32_bit_greys_nothing() {
    let mut h = panel(Tool::Brush);
    let stored = h.state().session.tools.brush.clone();
    let version = |h: &Panel| crate::panels::region_versions::panel(h.state(), "brushSettings");
    convert(&mut h, &["image.mode.bits32"]);
    assert!(greyed(&h).is_empty(), "32-bit RGB");
    convert(&mut h, &["image.mode.bits8", "image.mode.grayscale"]);
    assert!(greyed(&h).is_empty(), "Grayscale");
    let before = version(&h);
    convert(&mut h, &["image.mode.bitmap"]);
    assert_eq!(greyed(&h), ["Wet Edges"], "Bitmap");
    assert_ne!(version(&h), before, "the docked panel redraws when the document becomes a Bitmap");
    press_all(&mut h, &["Wet Edges"]);
    assert_eq!(h.state().session.tools.brush, stored, "presses on the greyed row change nothing");
    convert(&mut h, &["image.mode.grayscale"]);
    assert!(greyed(&h).is_empty(), "back in Grayscale");
    assert_eq!(h.state().session.tools.brush, stored);
}

/// The tools that use none of the settings (#27445, #28358).
const UNUSED: [Tool; 3] = [Tool::Move, Tool::ColorReplacement, Tool::SpotHealing];

#[test]
fn a_tool_without_brush_settings_greys_and_clears_every_row() {
    let mut h = panel(Tool::Brush);
    let stored = h.state().session.tools.brush.clone();
    for tool in UNUSED {
        pick(&mut h, tool);
        assert_eq!(greyed(&h), pages().collect::<Vec<_>>(), "{tool:?}");
        assert!(ticked(&h).is_empty(), "{tool:?}: every check box is clear");
        press_all(&mut h, &pages().collect::<Vec<_>>());
        assert_eq!(h.state().session.tools.brush, stored, "{tool:?}: presses on greyed rows change nothing");
        pick(&mut h, Tool::Brush);
        assert!(greyed(&h).is_empty());
        assert_eq!(ticked(&h), pages().collect::<Vec<_>>(), "the Brush shows the stored settings again");
    }
}

/// Every page, with Fade controls, which add the Fade steps field and the response curve toggle, except on Angle Jitter.
#[test]
fn a_tool_without_brush_settings_shows_every_page_greyed_with_empty_value_fields() {
    let mut h = panel(Tool::Brush);
    let brush = &mut h.state_mut().session.tools.brush;
    brush.spacing_enabled = true;
    brush.shape_dynamics.size.control = Control::Fade;
    brush.shape_dynamics.angle.control = Control::Fade;
    brush.transfer.opacity.control = Control::Fade;
    let stored = h.state().session.tools.brush.clone();
    let fields = |h: &Panel| -> Vec<(bool, Option<f64>)> {
        h.query_all_by_role(Role::SpinButton)
            .map(|node| {
                let node = node.accesskit_node();
                (node.is_disabled(), node.numeric_value())
            })
            .collect()
    };
    let curve_toggles = |h: &Panel| -> Vec<bool> {
        h.query_all_by_role(Role::Button)
            .filter(|node| node.accesskit_node().label().as_deref() == Some("Response curve"))
            .map(|node| node.accesskit_node().is_disabled())
            .collect()
    };
    for page in 0..crate::panels::brush_panel::CHECKBOX_ONLY_START {
        h.state_mut().ui.brush_section = page;
        pick(&mut h, Tool::Brush);
        let live = fields(&h);
        assert!(live.iter().any(|(greyed, value)| !greyed && value.is_some()), "page {page}: the Brush shows its values: {live:?}");
        let toggles = curve_toggles(&h).len();
        // One rule decides for all of them, so the other two tools show it on Brush Tip Shape only.
        for tool in if page == 0 { &UNUSED[..] } else { &UNUSED[..1] } {
            pick(&mut h, *tool);
            assert_eq!(fields(&h), vec![(true, None); live.len()], "page {page}: {tool:?}'s fields are greyed and empty");
            assert_eq!(curve_toggles(&h), vec![true; toggles], "page {page}: {tool:?} keeps the curve toggles, greyed");
            if page == 0 {
                let tip = h.get_all_by_label_contains("Hard Round").next().expect("a tip in the grid");
                assert!(tip.accesskit_node().is_disabled(), "{tool:?}: the tip grid is greyed");
                tip.click();
                h.run_steps(2);
                assert_eq!(h.state().session.tools.brush, stored, "{tool:?}: a press on a greyed tip picks nothing");
            }
        }
    }
    assert_eq!(h.state().session.tools.brush, stored, "a greyed page keeps the stored settings");
}

/// The strip keeps its picture as a texture of its own, uploaded when the picture changes. The frames run without the
/// harness, which takes the uploads out of its output.
#[test]
fn the_move_tool_empties_the_stroke_preview() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, AppTheme::pro_medium());
    // The fonts are there from the second frame on.
    ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    let mut drawn = |tool: Tool| {
        app.ui.tool = tool;
        let mut picture = None;
        for _ in 0..4 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 820.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(&mut app, ui));
            let textures = ctx.tex_manager();
            for (id, deltas) in &out.textures_delta.set {
                if !textures.read().meta(*id).is_some_and(|meta| meta.name.contains("brush-stroke-strip")) {
                    continue;
                }
                for delta in deltas {
                    let egui::ImageData::Color(image) = &delta.image;
                    picture = Some(image.pixels.iter().any(|pixel| pixel.a() > 0));
                }
            }
            out.textures_delta.clear();
        }
        picture.unwrap_or_else(|| panic!("{tool:?}: a new stroke preview"))
    };
    assert!(drawn(Tool::Brush), "the Brush shows its stroke");
    assert!(!drawn(Tool::Move), "the Move tool has no stroke to show");
    assert!(drawn(Tool::Pencil), "a painting tool shows its stroke again");
}
