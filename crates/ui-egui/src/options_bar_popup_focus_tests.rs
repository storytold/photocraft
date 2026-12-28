//! #31209: once the tool preset picker, the tool icon's right-click menu or the workspace switcher closes, the keys are
//! the canvas's again (or the edited text's), not the button's the popup opened from. Driven with pointer and key events.

use craft::ui::canvas::MomentaryCommands;
use craft::ui::runtime::overlay;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const SWITCHER: &str = "Choose a Workspace";

fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool (the toolbar's button for it is lower).
fn tool_icon(h: &H, tool: Tool) -> Pos2 {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon").center()
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn key(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn popup_open(h: &H) -> bool {
    h.state().ui.tool_preset_picker || !overlay::open_popups(&h.ctx).is_empty()
}

/// A popup of the bar that hands its keys back.
#[derive(Clone, Copy, Debug)]
enum Popup {
    Picker,
    ToolMenu,
    Switcher,
}

/// How a popup is closed.
#[derive(Clone, Copy, Debug)]
enum Close {
    Escape,
    Enter,
    Button,
}

fn press_opener(h: &mut H, popup: Popup, tool: Tool) {
    let (at, button) = match popup {
        Popup::Picker => (tool_icon(h, tool), PointerButton::Primary),
        Popup::ToolMenu => (tool_icon(h, tool), PointerButton::Secondary),
        Popup::Switcher => (h.get_by_role_and_label(Role::Button, SWITCHER).rect().center(), PointerButton::Primary),
    };
    click(h, at, button);
}

/// Opens `popup` with the pointer and closes it.
fn open_and_close(h: &mut H, popup: Popup, close: Close, tool: Tool) {
    press_opener(h, popup, tool);
    assert!(popup_open(h), "{popup:?} opens");
    match close {
        Close::Escape => key(h, Key::Escape),
        Close::Enter => key(h, Key::Enter),
        Close::Button => press_opener(h, popup, tool),
    }
    assert!(!popup_open(h), "{popup:?} closes by {close:?}");
}

const CLOSINGS: [(Popup, Close); 6] = [
    (Popup::Picker, Close::Escape),
    (Popup::Picker, Close::Enter),
    (Popup::Picker, Close::Button),
    (Popup::ToolMenu, Close::Escape),
    (Popup::Switcher, Close::Escape),
    (Popup::Switcher, Close::Button),
];

/// The Crop tool with a crop started by a ratio and not committed. A frame drawn on the canvas would grey the bar's
/// buttons (#31225), so no popup of the bar could be opened over it; a ratio, as a tool preset picks it, leaves them live.
fn cropping() -> H {
    let mut h = harness(Tool::Crop);
    let ratio = "1:1";
    let settings = json!({"toolOptions": {"crop_ratio": ratio}});
    h.state_mut().session.presets_mut().tool_presets = vec![ToolPreset { name: ratio.into(), tool: "crop".into(), options: settings }];
    crate::panels::preset_panels::tool_presets::pick(h.state_mut(), ratio);
    h.run_steps(6);
    assert!(crop_live(&h), "the ratio starts a crop");
    h
}

fn crop_live(h: &H) -> bool {
    crate::crop_ui::bar::commits_shown(h.state())
}

fn width(h: &H) -> u32 {
    h.state().session.active().unwrap().doc.size.width
}

#[test]
fn enter_commits_the_crop_after_a_popup_closes() {
    for (popup, close) in CLOSINGS {
        let mut h = cropping();
        let before = width(&h);
        open_and_close(&mut h, popup, close, Tool::Crop);
        assert!(crop_live(&h), "{popup:?} {close:?} leaves the crop live");
        key(&mut h, Key::Enter);
        assert!(!popup_open(&h) && !crop_live(&h), "{popup:?} {close:?}: Enter ends the crop");
        assert!(width(&h) < before, "{popup:?} {close:?}: and commits it");
    }
}

#[test]
fn escape_cancels_the_crop_after_a_popup_closes() {
    for popup in [Popup::Picker, Popup::ToolMenu, Popup::Switcher] {
        let mut h = cropping();
        let before = width(&h);
        open_and_close(&mut h, popup, Close::Escape, Tool::Crop);
        assert!(crop_live(&h), "{popup:?}: closing it leaves the crop live");
        key(&mut h, Key::Escape);
        assert!(!crop_live(&h), "{popup:?}: Escape cancels the crop");
        assert_eq!(width(&h), before);
    }
}

#[test]
fn space_holds_the_hand_after_a_popup_closes() {
    for (popup, close) in CLOSINGS {
        let mut h = harness(Tool::Brush);
        open_and_close(&mut h, popup, close, Tool::Brush);
        // The pointer stays where it closed the popup: over the canvas Space is the hand's whatever has the focus.
        h.key_down(Key::Space);
        h.run_steps(4);
        assert_eq!(h.state().canvas_tools.momentary.held(), Some(MomentaryCommands::Hand), "{popup:?} {close:?}");
        h.key_up(Key::Space);
        h.run_steps(4);
        assert!(!popup_open(&h), "{popup:?} {close:?}: Space opens nothing");
    }
}

/// Text being typed greys the bar's buttons (#31225), so a popup is open only when the edit starts under it (a command,
/// not a press on the canvas, which would close it): the edit closes it with its greyed button, and the keys go to the
/// text.
#[test]
fn typing_goes_on_in_the_edited_text_after_a_popup_closes() {
    use crate::canvas::{ToolEvent, tool_event};
    let _ = photocraft_text::shared();
    for popup in [Popup::Picker, Popup::ToolMenu, Popup::Switcher] {
        let mut h = harness(Tool::Type);
        press_opener(&mut h, popup, Tool::Type);
        assert!(popup_open(&h), "{popup:?} opens");
        tool_event(h.state_mut(), ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(h.state_mut(), ToolEvent::Up { x: 60.0, y: 60.0 }, Modifiers::NONE);
        h.run_steps(6);
        assert!(h.state().ui.text_edit.is_some(), "{popup:?}: the edit starts");
        assert!(!popup_open(&h), "{popup:?}: the edit closes it");
        h.event(Event::Text("ab".into()));
        h.run_steps(4);
        assert_eq!(edited_text(&h).as_deref(), Some("ab"), "{popup:?}: typed text goes to the edit");
        key(&mut h, Key::ArrowLeft);
        h.event(Event::Text("XY".into()));
        h.run_steps(4);
        assert_eq!(edited_text(&h).as_deref(), Some("aXYb"), "{popup:?}: at the caret");
    }
}

fn edited_text(h: &H) -> Option<String> {
    let layer = LayerId(h.state().ui.text_edit.as_ref()?.layer);
    match &h.state().session.active()?.doc.layer(layer)?.content {
        LayerContent::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

/// Gives the bar's button `name` the key focus without the pointer.
fn focus_button(h: &mut H, name: &str) {
    h.query_all_by_label(name).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the bar's button").focus();
    h.run_steps(4);
    assert!(button_focused(h, name), "{name} takes the focus");
}

fn button_focused(h: &H, name: &str) -> bool {
    h.query_all_by_label(name).any(|n| n.accesskit_node().is_focused() && n.rect().top() < 100.0)
}

/// The dialog a row opens returns the focus to the button too. A row clicked in a menu the keyboard opened counts as
/// the pointer's.
#[test]
fn enter_does_not_reopen_the_switcher_after_its_dialog_is_cancelled() {
    for by_key in [false, true] {
        let mut h = harness(Tool::Brush);
        if by_key {
            focus_button(&mut h, SWITCHER);
            key(&mut h, Key::Enter);
        } else {
            press_opener(&mut h, Popup::Switcher, Tool::Brush);
        }
        let row = h.get_by_label("New Workspace…").rect().center();
        click(&mut h, row, PointerButton::Primary);
        assert!(h.state().dialog_open(), "the row opens its dialog");
        key(&mut h, Key::Escape);
        assert!(!h.state().dialog_open());
        key(&mut h, Key::Enter);
        assert!(!popup_open(&h), "Enter opens nothing (menu opened by key: {by_key})");
    }
}

/// A button focused without the pointer keeps the focus when its popup closes, so the bar stays usable by keyboard.
#[test]
fn a_popup_opened_with_the_keyboard_returns_the_focus_to_its_button() {
    for name in [Tool::Brush.label(), SWITCHER] {
        for open in [Key::Enter, Key::Space] {
            let mut h = harness(Tool::Brush);
            focus_button(&mut h, name);
            for _ in 0..2 {
                key(&mut h, open);
                assert!(popup_open(&h), "{open:?} opens {name}");
                key(&mut h, Key::Escape);
                assert!(!popup_open(&h) && button_focused(&h, name), "Escape closes it and leaves the focus on {name}");
            }
        }
    }
}

/// A dialog that is not the button's takes the focus from it and gives it back, whatever the pointer did before.
#[test]
fn an_unrelated_dialog_returns_the_focus_to_the_button() {
    let mut h = harness(Tool::Hand);
    let canvas = h.ctx.content_rect().center();
    click(&mut h, canvas, PointerButton::Primary);
    focus_button(&mut h, SWITCHER);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().dialog_open());
    key(&mut h, Key::Escape);
    assert!(!h.state().dialog_open() && button_focused(&h, SWITCHER));
}

/// A dock column collapsed to icons shows its panel in a flyout, which is a popup to the overlay runtime and stays open
/// on presses outside it. It is no popup of the bar: the keys still go back to the canvas when the bar's own popup
/// closes.
#[test]
fn enter_commits_the_crop_after_a_popup_closes_while_a_panel_flyout_stays_open() {
    for popup in [Popup::Picker, Popup::Switcher] {
        let mut h = cropping();
        let before = width(&h);
        let rail = h.query_by_label("Navigator").expect("the icon rail shows the Navigator icon").rect().center();
        click(&mut h, rail, PointerButton::Primary);
        assert_eq!(h.state().ui.flyout.as_deref(), Some("navigator"), "the icon opens its panel's flyout");
        assert!(!overlay::open_popups(&h.ctx).is_empty(), "the flyout is a popup to the overlay runtime");
        assert!(crop_live(&h), "the flyout leaves the crop live");
        for close in [Close::Escape, Close::Button] {
            press_opener(&mut h, popup, Tool::Crop);
            assert!(popup_shown(&h, popup), "{popup:?} opens");
            match close {
                Close::Escape => key(&mut h, Key::Escape),
                _ => press_opener(&mut h, popup, Tool::Crop),
            }
            assert!(!popup_shown(&h, popup), "{popup:?} closes by {close:?}");
            assert_eq!(h.state().ui.flyout.as_deref(), Some("navigator"), "{popup:?} {close:?}: the flyout stays open");
            assert!(crop_live(&h), "{popup:?} {close:?} leaves the crop live");
        }
        key(&mut h, Key::Enter);
        assert!(!popup_shown(&h, popup) && !crop_live(&h), "{popup:?}: Enter ends the crop");
        assert!(width(&h) < before, "{popup:?}: and commits it");
        assert_eq!(h.state().ui.flyout.as_deref(), Some("navigator"), "{popup:?}: the flyout is still open");
    }
}

/// The pen's barrel button right-clicked in the air has no press event of its own before the app turns it into one: the
/// click still counts as the pointer's, so the menu's close hands the keys back.
#[test]
fn enter_commits_the_crop_after_the_tool_menu_a_pens_air_click_opened_closes() {
    let click = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut h = cropping();
    let before = width(&h);
    let read = click.clone();
    h.state_mut().services.pen_barrel = Some(Box::new(move || {
        let now = read.replace(false);
        crate::pen_barrel::BarrelInput { held: false, pressed: now, clicked: now, tipless: false }
    }));
    let icon = tool_icon(&h, Tool::Crop);
    h.event(Event::PointerMoved(icon));
    h.run_steps(2);
    click.set(true);
    h.run_steps(4);
    assert!(!overlay::open_popups(&h.ctx).is_empty(), "the pen's right click opens the tool icon's menu");
    key(&mut h, Key::Escape);
    assert!(overlay::open_popups(&h.ctx).is_empty(), "Escape closes it");
    assert!(crop_live(&h), "and leaves the crop live");
    key(&mut h, Key::Enter);
    assert!(overlay::open_popups(&h.ctx).is_empty() && !crop_live(&h), "Enter ends the crop");
    assert!(width(&h) < before, "and commits it");
}

/// Whether the picker or the switcher is shown, not any popup: a panel flyout is one too. The tool menu is not told
/// apart here (the flyout test opens neither it nor anything else).
fn popup_shown(h: &H, popup: Popup) -> bool {
    match popup {
        Popup::Picker => h.state().ui.tool_preset_picker,
        Popup::Switcher => h.query_by_label("New Workspace…").is_some(),
        Popup::ToolMenu => false,
    }
}
