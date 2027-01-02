//! #27099: the Magic Wand, the Paint Bucket and the Magic Eraser each keep their own Tolerance,
//! Contiguous and Anti-alias: in the bar, for a click, through Reset Tool and across a restart.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;
/// Tolerance, Contiguous, Anti-alias.
type Trio = (f64, bool, bool);

const TOOLS: [Tool; 3] = [Tool::MagicWand, Tool::PaintBucket, Tool::MagicEraser];
const CHANGED: Trio = (5.0, false, false);

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.sync_views();
    app
}

fn bar(app: Box<PhotocraftApp>) -> H {
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Sets [`CHANGED`] in `tool`'s options bar, as a user does.
fn change_in_bar(h: &mut H, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Tolerance"))
        .expect("the Tolerance field")
        .click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    for name in ["Contiguous", "Anti-alias"] {
        h.get_by_role_and_label(Role::CheckBox, name).click();
        h.run_steps(3);
    }
}

/// What a click with `tool` hands its command.
fn clicked(app: &mut PhotocraftApp, tool: Tool) -> Trio {
    // Refused when nothing is selected, which is as good: the wand would only deselect inside a selection.
    let _ = app.run("select.deselect", json!({}));
    app.ui.tool = tool;
    let before = app.session.journal.len();
    tool_event(app, ToolEvent::Down { x: 40.0, y: 40.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 40.0, y: 40.0 }, Modifiers::NONE);
    let (_, p) = app.session.journal.iter().skip(before).find(|(_, p)| p.get("tolerance").is_some()).unwrap_or_else(|| panic!("{tool:?} ran no command"));
    (p["tolerance"].as_f64().unwrap(), p["contiguous"].as_bool().unwrap(), p["antiAlias"].as_bool().unwrap())
}

fn all_clicked(app: &mut PhotocraftApp) -> [Trio; 3] {
    TOOLS.map(|tool| clicked(app, tool))
}

/// A new app that starts from the tool options `saved`.
fn restarted(saved: Value) -> Box<PhotocraftApp> {
    let mut app = app();
    app.session.prefs.edit(|p| p.tool_options = saved);
    crate::tool_memory::restore(&mut app);
    app
}

#[test]
fn a_change_in_one_tools_bar_reaches_only_its_own_clicks_reset_and_restart() {
    let defaults = all_clicked(&mut app());
    for (i, tool) in TOOLS.into_iter().enumerate() {
        let mut h = bar(app());
        change_in_bar(&mut h, tool);
        let app = h.state_mut();
        let mut want = defaults;
        want[i] = CHANGED;
        assert_eq!(all_clicked(app), want, "{tool:?} changed");
        assert!(app.ui.tool_options.selection_anti_alias(Tool::Lasso), "{tool:?}: the marquees and lassos keep their Anti-alias");

        let ctx = app.ctx().clone();
        crate::tool_memory::persist(app, &ctx);
        let saved = app.session.prefs().tool_options.clone();
        assert_eq!(all_clicked(&mut restarted(saved)), want, "{tool:?} changed, after a restart");

        for other in TOOLS.into_iter().filter(|t| *t != tool) {
            crate::tool_reset::reset_options(&mut app.ui.tool_options, other);
        }
        assert_eq!(all_clicked(app), want, "{tool:?} is not reset with the others");
        crate::tool_reset::reset_options(&mut app.ui.tool_options, tool);
        assert_eq!(all_clicked(app), defaults, "Reset Tool on {tool:?}");
    }
}

/// Settings saved while the values were shared give every tool that used them the saved value.
#[test]
fn older_shared_settings_load_into_every_tool() {
    let mut app = restarted(json!({"tolerance": 5.0, "contiguous": false, "anti_alias": false}));
    assert!(!app.ui.tool_options.selection_anti_alias(Tool::Lasso), "the marquees and lassos");
    assert_eq!(all_clicked(&mut app), [CHANGED; 3]);
}

/// A tool preset saved with the shared keys, as the built-in Paint Bucket ones are, sets its own tool only.
#[test]
fn an_older_tool_preset_changes_only_its_own_tool() {
    let mut app = app();
    let mut want = all_clicked(&mut app);
    want[1] = CHANGED;
    let options = json!({"toolOptions": {"tolerance": 5.0, "contiguous": false, "anti_alias": false}});
    app.run("tool.presets.new", json!({"name": "Old Bucket", "tool": Tool::PaintBucket.id(), "options": options})).unwrap();
    crate::preset_panels::tool_presets::select(&mut app, "Old Bucket");
    assert_eq!(all_clicked(&mut app), want);
    assert!(app.ui.tool_options.selection_anti_alias(Tool::Lasso), "the marquees and lassos keep their Anti-alias");
}
