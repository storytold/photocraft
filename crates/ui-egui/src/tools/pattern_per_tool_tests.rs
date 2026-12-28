//! #31097: the Paint Bucket, the Pattern Stamp, the Healing Brush and Patch each keep their own pattern.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::options_bar::fill::{bucket_pattern, tool_pattern};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const TOOLS: [Tool; 4] = [Tool::PaintBucket, Tool::PatternStamp, Tool::Healing, Tool::Patch];
const SWATCH: &str = "Patterns";

/// The options bar over a document with a selection, every tool's pattern control live.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("pattern.presets.select", json!({"pattern": id(&app, "Checkerboard")})).unwrap();
    app.ui.tool_options.bucket_fill_pattern = true;
    app.ui.tool_options.healing_source = "pattern".into();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(2400.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app)
}

fn id(app: &PhotocraftApp, name: &str) -> String {
    app.session.patterns.items.iter().find(|p| p.name == name).unwrap().id.clone()
}

/// The name of the pattern `tool` paints with.
fn pattern_of(app: &PhotocraftApp, tool: Tool) -> String {
    let options = &app.ui.tool_options;
    let id = match tool {
        Tool::PaintBucket => bucket_pattern(app).map(|p| p.id.clone()),
        Tool::PatternStamp => crate::retouch_ui::pattern_stamp_pattern_id(app),
        Tool::Healing => tool_pattern(app, Some(&options.healing_pattern)).map(|p| p.id.clone()),
        _ => tool_pattern(app, options.patch_pattern.as_deref()).map(|p| p.id.clone()),
    };
    app.session.patterns.items.iter().find(|p| Some(&p.id) == id.as_ref()).unwrap().name.clone()
}

fn patterns(h: &H) -> [String; 4] {
    TOOLS.map(|tool| pattern_of(h.state(), tool))
}

fn shared(h: &H) -> String {
    photocraft_engine::presets::patterns::current(&h.state().session).unwrap().name.clone()
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Picks the pattern `name` in the options bar of `tool`.
fn pick(h: &mut H, tool: Tool, name: &str) {
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
    let swatch = h.query_all_by_label(SWATCH).find(|n| n.accesskit_node().role() != Role::Label).unwrap_or_else(|| panic!("{tool:?} has no swatch")).rect();
    click(h, swatch.center());
    let popup: Rect = h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(SWATCH)).expect("the picker opens").rect();
    let tile = h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| popup.contains(r.center())).unwrap_or_else(|| panic!("no {name:?} tile"));
    click(h, tile.center());
}

#[test]
fn a_pick_in_one_tool_leaves_the_patterns_of_the_others_and_the_shared_one() {
    let mut h = bar();
    assert_eq!(patterns(&h), ["Checkerboard"; 4], "without a pick each tool has the shared pattern");
    let mut expected = ["Checkerboard"; 4];
    for (i, name) in ["Dots", "Bricks", "Grid", "Weave"].into_iter().enumerate() {
        pick(&mut h, TOOLS[i], name);
        expected[i] = name;
        assert_eq!(patterns(&h), expected, "after a pick in {:?}", TOOLS[i]);
        assert_eq!(shared(&h), "Checkerboard", "after a pick in {:?}", TOOLS[i]);
    }
    // `ui.inspect` shows the tool options.
    let options = serde_json::to_value(&*h.state().ui.tool_options).unwrap();
    for (field, name) in [("bucket_pattern", "Dots"), ("pattern_stamp_pattern", "Bricks"), ("healing_pattern", "Grid"), ("patch_pattern", "Weave")] {
        assert_eq!(options[field], json!(id(h.state(), name)), "{field}");
    }
}

/// The fill takes the tool's own pattern, not the shared one, and a pattern that is gone falls back to it.
#[test]
fn the_paint_bucket_fills_with_its_own_pattern() {
    let filled = |own: Option<&str>, current: &str| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
        app.sync_views();
        app.run("pattern.presets.select", json!({"pattern": id(&app, current)})).unwrap();
        app.ui.tool = Tool::PaintBucket;
        app.ui.tool_options.bucket_fill_pattern = true;
        app.ui.tool_options.bucket_pattern = own.map(|name| if name == "gone" { name.to_owned() } else { id(&app, name) });
        for event in [crate::canvas::ToolEvent::Down { x: 5.0, y: 5.0, pressure: 1.0 }, crate::canvas::ToolEvent::Up { x: 5.0, y: 5.0 }] {
            crate::canvas::tool_event(&mut app, event, Modifiers::NONE);
        }
        let st = app.session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(f32::to_bits)).collect::<Vec<_>>()
    };
    let (dots, bricks) = (filled(None, "Dots"), filled(None, "Bricks"));
    assert_ne!(dots, bricks);
    assert_eq!(filled(Some("Dots"), "Bricks"), dots);
    assert_eq!(filled(Some("gone"), "Bricks"), bricks);
}

/// A recorded fill names the pattern only when it is not the shared one: an action file cannot hold a step that names one.
#[test]
fn a_recorded_fill_names_only_a_pattern_of_the_tools_own() {
    let recorded = |own: Option<&str>| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
        app.sync_views();
        app.run("pattern.presets.select", json!({"pattern": id(&app, "Bricks")})).unwrap();
        app.ui.tool = Tool::PaintBucket;
        app.ui.tool_options.bucket_fill_pattern = true;
        app.ui.tool_options.bucket_pattern = own.map(|name| id(&app, name));
        for event in [crate::canvas::ToolEvent::Down { x: 5.0, y: 5.0, pressure: 1.0 }, crate::canvas::ToolEvent::Up { x: 5.0, y: 5.0 }] {
            crate::canvas::tool_event(&mut app, event, Modifiers::NONE);
        }
        let (_, params) = app.session.journal.iter().rev().find(|(command, _)| command == "paint.bucket").expect("a journaled fill").clone();
        (params.get("pattern").cloned(), json!(id(&app, "Dots")))
    };
    for own in [None, Some("Bricks")] {
        assert_eq!(recorded(own).0, None, "{own:?}");
    }
    let (pattern, dots) = recorded(Some("Dots"));
    assert_eq!(pattern, Some(dots));
}

/// Reset Tool keeps the pattern, as it did while the tools shared one.
#[test]
fn reset_tool_keeps_the_pattern() {
    let mut h = bar();
    for (tool, name) in [(Tool::PaintBucket, "Dots"), (Tool::Patch, "Weave")] {
        pick(&mut h, tool, name);
        crate::tool_reset::reset_options(&mut h.state_mut().ui.tool_options, tool);
        assert_eq!(pattern_of(h.state(), tool), name);
    }
}
