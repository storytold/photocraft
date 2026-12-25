//! Each marquee and lasso keeps its own Feather and Anti-alias (#31179): set through the real options bar, read from
//! what the tool's selection command gets.
use craft::behavior::geometry::SelectionOperation;
use craft::behavior::kurbo::{Point, Rect};
use craft::imaging::ui::select::SelectionShape;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{Tool, ToolOptions};

type Bar = Harness<'static, Box<PhotocraftApp>>;

const TOOLS: [Tool; 5] = [Tool::RectMarquee, Tool::EllipseMarquee, Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app
}

fn bar(tool: Tool) -> Bar {
    let mut app = app();
    app.ui.tool = tool;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn pick(h: &mut Bar, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
}

fn control<'a>(h: &'a Bar, role: Role, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("{name} in the options bar"))
}

fn click(h: &mut Bar, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
}

fn type_feather(h: &mut Bar, text: &str) {
    let at = control(h, Role::SpinButton, "Feather").rect().center();
    click(h, at);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
}

/// Feather and Anti-alias as the bar shows them.
fn shown(h: &Bar) -> (Option<f64>, bool) {
    let feather = control(h, Role::SpinButton, "Feather").accesskit_node().numeric_value();
    (feather, control(h, Role::CheckBox, "Anti-alias").accesskit_node().toggled() == Some(Toggled::True))
}

/// The Feather and Anti-alias a selection made with `tool` hands to its command.
fn selects_with(app: &mut PhotocraftApp, tool: Tool) -> (f64, bool) {
    let rect = Rect::new(20.0, 20.0, 60.0, 50.0);
    let corners = [Point::new(20.0, 20.0), Point::new(60.0, 20.0), Point::new(60.0, 50.0)];
    let shape = match tool {
        Tool::RectMarquee => SelectionShape::Rectangle(rect),
        Tool::EllipseMarquee => SelectionShape::Ellipse(rect),
        _ => SelectionShape::Polygon(corners.to_vec()),
    };
    if tool == Tool::MagneticLasso {
        crate::magnetic_lasso_ui::commit(app, &corners, "replace");
    } else {
        crate::canvas::tools::selection::run_commit(app, tool, shape, SelectionOperation::New);
    }
    let (_, params) = app.session.journal.last().unwrap();
    (params["feather"].as_f64().unwrap(), params["antiAlias"].as_bool().unwrap())
}

#[test]
fn one_tools_feather_and_anti_alias_stay_its_own() {
    for setter in TOOLS {
        let mut h = bar(setter);
        type_feather(&mut h, "9");
        h.key_press(Key::Enter);
        h.run_steps(3);
        // The Rectangular Marquee's Anti-alias is greyed.
        let anti_alias = setter == Tool::RectMarquee;
        if !anti_alias {
            let at = control(&h, Role::CheckBox, "Anti-alias").rect().center();
            click(&mut h, at);
            h.run_steps(3);
        }
        for tool in TOOLS.into_iter().chain([setter]) {
            pick(&mut h, tool);
            let want = if tool == setter { (9.0, anti_alias) } else { (0.0, true) };
            assert_eq!(shown(&h), (Some(want.0), want.1), "{tool:?}'s bar after setting {setter:?}");
            assert_eq!(selects_with(h.state_mut(), tool), want, "{tool:?}'s selection after setting {setter:?}");
        }
    }
}

/// The report's steps: the marquee's rectangle is hard-edged and exactly as dragged.
#[test]
fn a_marquee_after_a_feathered_lasso_has_hard_edges() {
    let mut app = app();
    app.ui.tool_options.set_feather(Tool::Lasso, 9.0);
    app.ui.tool_options.set_selection_anti_alias(Tool::Lasso, false);
    selects_with(&mut app, Tool::RectMarquee);
    let selection = app.session.active().unwrap().doc.selection.clone().unwrap();
    for (x, y) in (0..80).flat_map(|x| (0..80).map(move |y| (x, y))) {
        let inside = (20..60).contains(&x) && (20..50).contains(&y);
        assert_eq!(selection.sample_channel(x, y, 0), f32::from(u8::from(inside)), "pixel {x},{y}");
    }
}

/// A value still being typed when the tool changes does not land on the next tool.
#[test]
fn an_open_feather_edit_does_not_reach_the_next_tool() {
    let mut h = bar(Tool::Lasso);
    type_feather(&mut h, "9");
    pick(&mut h, Tool::RectMarquee);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let options = &h.state().ui.tool_options;
    assert_eq!((options.feather(Tool::Lasso), options.feather(Tool::RectMarquee)), (9.0, 0.0));
}

#[test]
fn reset_tool_and_an_older_preset_change_only_their_own_tool() {
    let mut app = app();
    for tool in TOOLS {
        app.ui.tool_options.set_feather(tool, 3.0);
        app.ui.tool_options.set_selection_anti_alias(tool, false);
    }
    app.ui.tool = Tool::Lasso;
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    // Saved when all these tools shared the two options; it has no Anti-alias, so that stays.
    app.run("tool.presets.new", json!({"name": "Old", "tool": Tool::EllipseMarquee.id(), "options": {"toolOptions": {"feather": 5.0}}})).unwrap();
    assert!(crate::panels::preset_panels::tool_presets::select(&mut app, "Old"));
    for tool in TOOLS {
        let want = match tool {
            Tool::Lasso => (0.0, true),
            Tool::EllipseMarquee => (5.0, false),
            _ => (3.0, false),
        };
        assert_eq!((app.ui.tool_options.feather(tool), app.ui.tool_options.selection_anti_alias(tool)), want, "{tool:?}");
    }
}

fn load(prefs: &str) -> ToolOptions {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(prefs).unwrap();
    (*PhotocraftApp::new(session, crate::Services::default()).ui.tool_options).clone()
}

#[test]
fn older_settings_reach_every_tool_and_saved_ones_come_back_per_tool() {
    let old = load(&json!({"toolOptions": {"feather": 4.0, "anti_alias": false}}).to_string());
    for tool in TOOLS {
        assert_eq!((old.feather(tool), old.selection_anti_alias(tool)), (4.0, false), "{tool:?} from older settings");
    }
    assert!(!old.anti_alias, "the Magic Wand and the fill tools keep the older value");

    let mut app = app();
    app.ui.tool_options.set_feather(Tool::Lasso, 9.0);
    app.ui.tool_options.set_selection_anti_alias(Tool::EllipseMarquee, false);
    // The Magic Wand's Anti-alias is no older shared one: a restart must not hand it to the selection tools.
    app.ui.tool_options.anti_alias = false;
    let ctx = app.ctx().clone();
    crate::tool_memory::persist(&mut app, &ctx);
    let saved: Value = serde_json::from_str(&app.session.prefs_to_json()).unwrap();
    assert_eq!(load(&saved.to_string()), *app.ui.tool_options);
}

/// The defaults are not stored: neither an upgrade nor a preset leaves an entry for a tool that has them.
#[test]
fn default_values_leave_no_entries() {
    assert_eq!(load(&json!({"toolOptions": {"feather": 0.0, "anti_alias": true}}).to_string()), ToolOptions::default());

    let mut app = app();
    let preset = crate::panels::preset_panels::tool_presets::new_params(&app, Tool::Lasso);
    app.run("tool.presets.new", preset).unwrap();
    app.ui.tool_options.set_feather(Tool::Lasso, 9.0);
    app.ui.tool_options.set_selection_anti_alias(Tool::Lasso, false);
    assert!(crate::panels::preset_panels::tool_presets::select(&mut app, Tool::Lasso.label()));
    assert!(app.ui.tool_options.selection_feather.is_empty(), "{:?}", app.ui.tool_options.selection_feather);
    assert!(app.ui.tool_options.selection_anti_aliases.is_empty(), "{:?}", app.ui.tool_options.selection_anti_aliases);
}

#[test]
fn an_unreadable_entry_does_not_discard_the_other_tools() {
    let options = json!({
        "selection_feather": {"rectMarquee": 1e300, "lasso": 9.0},
        "selection_anti_aliases": {"ellipseMarquee": "no", "lasso": false},
    });
    let saved = load(&json!({"toolOptions": options}).to_string());
    assert_eq!((saved.feather(Tool::RectMarquee), saved.feather(Tool::Lasso)), (0.0, 9.0));
    assert_eq!((saved.selection_anti_alias(Tool::EllipseMarquee), saved.selection_anti_alias(Tool::Lasso)), (true, false));

    // A preset's entry that doesn't read leaves its tool's value as it is.
    let mut app = app();
    app.ui.tool_options.set_feather(Tool::Lasso, 9.0);
    let options = json!({"selection_feather": {"lasso": 1e300}, "selection_anti_aliases": {"lasso": false}});
    app.run("tool.presets.new", json!({"name": "Bad", "tool": Tool::Lasso.id(), "options": {"toolOptions": options}})).unwrap();
    assert!(crate::panels::preset_panels::tool_presets::select(&mut app, "Bad"));
    assert_eq!((app.ui.tool_options.feather(Tool::Lasso), app.ui.tool_options.selection_anti_alias(Tool::Lasso)), (9.0, false));
}
