//! #31225: while a drawn crop is pending, text is being typed or Free Transform is open, the options bar's Home button, tool
//! icon with its preset picker, Share and workspace switcher are greyed and a click on them does nothing; Search stays
//! live. They answer again once the edit is committed or cancelled.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const SWITCHER: &str = "Choose a Workspace";
const SEARCH: &str = "Search for tools, help, and more";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Crop,
    Type,
    FreeTransform,
}

const EDITS: [Edit; 3] = [Edit::Crop, Edit::Type, Edit::FreeTransform];

impl Edit {
    fn tool(self) -> Tool {
        match self {
            Edit::Crop => Tool::Crop,
            Edit::Type => Tool::Type,
            Edit::FreeTransform => Tool::Move,
        }
    }

    /// Starts the edit as the user does: a drag or a click on the canvas, or the Edit menu's command.
    fn start(self, h: &mut H) {
        use crate::canvas::{ToolEvent, tool_event};
        let app = h.state_mut();
        match self {
            Edit::Crop => {
                tool_event(app, ToolEvent::Down { x: 40.0, y: 40.0, pressure: 1.0 }, Modifiers::NONE);
                tool_event(app, ToolEvent::Move { x: 100.0, y: 90.0, pressure: 1.0 }, Modifiers::NONE);
                tool_event(app, ToolEvent::Move { x: 200.0, y: 150.0, pressure: 1.0 }, Modifiers::NONE);
                tool_event(app, ToolEvent::Up { x: 200.0, y: 150.0 }, Modifiers::NONE);
            }
            Edit::Type => {
                tool_event(app, ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, Modifiers::NONE);
                tool_event(app, ToolEvent::Up { x: 60.0, y: 60.0 }, Modifiers::NONE);
            }
            Edit::FreeTransform => {
                app.run("select.all", json!({})).unwrap();
                let ctx = h.ctx.clone();
                crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
            }
        }
        h.run_steps(6);
        assert!(self.live(h), "{self:?} is open");
    }

    fn live(self, h: &H) -> bool {
        let app = h.state();
        match self {
            Edit::Crop => crate::crop_ui::pending(app),
            Edit::Type => app.ui.text_edit.is_some(),
            Edit::FreeTransform => app.ui.transform.is_some(),
        }
    }

    fn end(self, h: &mut H, commit: bool) {
        let app = h.state_mut();
        match self {
            Edit::Crop => crate::crop_ui::bar::committed(app, commit),
            Edit::Type if commit => crate::type_tool::commit(app),
            Edit::Type => crate::type_tool::cancel(app),
            Edit::FreeTransform if commit => crate::transform_tool::commit(app),
            Edit::FreeTransform => crate::transform_tool::cancel(app),
        }
        h.run_steps(6);
        assert!(!self.live(h), "{self:?} has ended");
    }
}

/// The app with a new 400 x 300 document and `tool` chosen.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The topmost node named `label` (the bar is above the toolbar and the panels): its rect and whether it is disabled.
fn top_node(h: &H, label: &str) -> (Rect, bool) {
    h.query_all_by_label(label)
        .map(|n| (n.rect(), n.accesskit_node().is_disabled()))
        .min_by(|a, b| a.0.top().total_cmp(&b.0.top()))
        .unwrap_or_else(|| panic!("the options bar has {label}"))
}

/// The bar's greyable buttons for `tool`: Share only where the system can share.
fn frame(tool: Tool) -> Vec<&'static str> {
    let mut names = vec!["Home", tool.label(), SWITCHER];
    if crate::export_dialog::share_supported() {
        names.push("Share");
    }
    names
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

fn assert_frame_enabled(h: &H, tool: Tool, when: &str) {
    for name in frame(tool) {
        assert!(!top_node(h, name).1, "{name} is live {when}");
    }
}

#[test]
fn an_edit_greys_the_bars_buttons_but_search_until_it_ends() {
    for edit in EDITS {
        let mut h = harness(edit.tool());
        // Cancelled first: a committed crop makes the document smaller.
        for commit in [false, true] {
            assert_frame_enabled(&h, edit.tool(), &format!("before {edit:?}"));
            edit.start(&mut h);
            for name in frame(edit.tool()) {
                assert!(top_node(&h, name).1, "{name} is greyed during {edit:?}");
            }
            assert!(!top_node(&h, SEARCH).1, "Search stays live during {edit:?}");
            edit.end(&mut h, commit);
            assert_frame_enabled(&h, edit.tool(), &format!("after {edit:?}, commit {commit}"));
        }
    }
}

#[test]
fn a_click_on_a_greyed_button_does_nothing_and_search_opens() {
    for edit in EDITS {
        let mut h = harness(edit.tool());
        edit.start(&mut h);
        for name in frame(edit.tool()) {
            let at = top_node(&h, name).0.center();
            click(&mut h, at);
            assert!(edit.live(&h), "{edit:?} goes on after a click on {name}");
            assert!(!h.state_mut().home_screen_up(), "{name} during {edit:?} shows no Home");
            assert!(!h.state().ui.tool_preset_picker, "{name} during {edit:?} opens no preset picker");
            assert_eq!(h.query_all_by_role(Role::Menu).count(), 0, "{name} during {edit:?} opens no menu");
            assert!(!h.state().dialog_open(), "{name} during {edit:?} opens no dialog");
        }
        let at = top_node(&h, SEARCH).0.center();
        click(&mut h, at);
        assert!(h.state().ui.palette.open, "Search opens during {edit:?}");
    }
}

/// A ratio, as a tool preset picks it, starts a crop of its own: the picker stays usable to try the next preset
/// (#19790). A frame drawn after it greys the bar, and a ratio picked for that frame keeps it grey.
#[test]
fn a_ratio_alone_greys_nothing_until_the_frame_is_drawn() {
    let ratio = |h: &mut H, ratio: &str| {
        let settings = json!({"toolOptions": {"crop_ratio": ratio}});
        h.state_mut().session.presets_mut().tool_presets = vec![ToolPreset { name: ratio.into(), tool: "crop".into(), options: settings }];
        crate::panels::preset_panels::tool_presets::pick(h.state_mut(), ratio);
        h.run_steps(6);
    };
    let mut h = harness(Tool::Crop);
    for picked in ["1:1", "16:9"] {
        ratio(&mut h, picked);
        assert!(Edit::Crop.live(&h), "{picked} starts a crop");
        assert_frame_enabled(&h, Tool::Crop, &format!("after {picked}"));
    }
    // The box's Undo and Redo bring back frames the ratios made, not drawn ones.
    for command in ["edit.undo", "edit.redo"] {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(6);
        assert!(Edit::Crop.live(&h), "the crop goes on after {command}");
        assert_frame_enabled(&h, Tool::Crop, &format!("after {command}"));
    }
    Edit::Crop.start(&mut h);
    assert!(top_node(&h, "Home").1, "a drawn frame greys Home");
    ratio(&mut h, "4:3");
    assert!(top_node(&h, "Home").1, "the drawn frame fitted to a ratio is still the user's");
}

/// The control channel says that the picker cannot open during an edit instead of reporting success.
#[test]
fn ui_set_refuses_the_preset_picker_during_an_edit() {
    let mut h = harness(Tool::Crop);
    Edit::Crop.start(&mut h);
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"toolPresetPicker": true}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
        panic!("ui.set: expected an immediate reply");
    };
    assert_eq!(reply["ok"], false, "refused during a crop: {reply}");
    assert!(!h.state().ui.tool_preset_picker);
}

/// An edit can start with the picker open, from a shortcut or the menu bar: the picker does not stay under a greyed icon.
#[test]
fn an_edit_closes_the_open_preset_picker() {
    let mut h = harness(Tool::Move);
    let at = top_node(&h, Tool::Move.label()).0.center();
    click(&mut h, at);
    assert!(h.state().ui.tool_preset_picker, "a click on the tool icon opens the picker");
    Edit::FreeTransform.start(&mut h);
    assert!(!h.state().ui.tool_preset_picker, "Free Transform closes it");
}
