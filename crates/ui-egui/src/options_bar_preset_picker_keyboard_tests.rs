//! #19790: with the tool preset picker open, Up and Down select and apply the previous and next preset without
//! wrapping, Enter and Escape close it (Enter commits nothing), Space and digits do nothing in it, Home, End and Page
//! Down are not the list's, a tool letter picks its tool and closes it, it opens on the preset last applied, and Tab
//! reaches its list, gear, New and Current Tool Only.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";

/// Three Crop presets of different ratios, in this order.
const PRESETS: [(&str, &str); 3] = [("Keys first", "1:1"), ("Keys second", "4:3"), ("Keys third", "16:9")];

/// The app with a new document, the Crop tool and three Crop presets.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Crop;
    app.session.presets_mut().tool_presets = PRESETS
        .iter()
        .map(|(name, ratio)| ToolPreset { name: (*name).into(), tool: "crop".into(), options: json!({"toolOptions": {"crop_ratio": ratio}}) })
        .collect::<Vec<_>>()
        .into();
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool (the toolbar's button for it is lower).
fn tool_icon(h: &H, tool: Tool) -> Rect {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon")
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The picker opened by a click on the tool icon, the pointer then resting outside it, over the canvas.
fn open(h: &mut H) {
    let icon = tool_icon(h, Tool::Crop);
    click(h, icon.center());
    assert!(picker(h).is_some(), "a click on the tool icon opens the picker");
    let outside = h.ctx.content_rect().center();
    h.hover_at(outside);
    h.run_steps(2);
}

fn opened() -> H {
    let mut h = harness();
    open(&mut h);
    h
}

fn key(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("toolPresets").cloned()
}

/// The Crop tool's options, as the presets set them.
fn crop(h: &H) -> String {
    serde_json::to_string(&h.state().ui.tool_options.crop).unwrap_or_default()
}

fn is_open(h: &H) -> bool {
    h.state().ui.tool_preset_picker && picker(h).is_some()
}

#[test]
fn down_and_up_select_and_apply_the_next_and_previous_preset_without_wrapping() {
    let mut h = opened();
    let start = crop(&h);
    key(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[0].0), "Down from no selection selects the first preset");
    let first = crop(&h);
    assert_ne!(first, start, "and applies it");
    key(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[1].0), "Down selects the next preset");
    let second = crop(&h);
    assert_ne!(second, first, "and applies it");
    key(&mut h, Key::ArrowDown);
    let third = crop(&h);
    let ran = h.state().session.journal.len();
    key(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[2].0), "Down on the last row stays there");
    assert!(!h.state().session.journal[ran..].iter().any(|(id, _)| id == "tool.presets.select"), "and applies nothing again");
    assert_eq!(crop(&h), third);
    key(&mut h, Key::ArrowUp);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[1].0), "Up selects the previous preset");
    assert_eq!(crop(&h), second, "and applies it");
    assert!(is_open(&h), "the picker stays open");
}

#[test]
fn up_with_no_row_selected_selects_the_first_row() {
    let mut h = opened();
    let before = crop(&h);
    key(&mut h, Key::ArrowUp);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[0].0), "Up from no selection selects the first preset");
    assert_eq!(crop(&h), before, "without applying it");
    assert!(is_open(&h));
}

#[test]
fn enter_closes_the_picker_keeping_the_preset_and_commits_no_crop() {
    let mut h = opened();
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowDown);
    let applied = crop(&h);
    let size = |h: &H| h.state().session.active().map(|st| (st.doc.width, st.doc.height));
    let before = size(&h);
    key(&mut h, Key::Enter);
    h.run_steps(3);
    assert!(!is_open(&h), "Enter closes the picker");
    assert_eq!(crop(&h), applied, "the selected preset stays applied");
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[1].0));
    assert_eq!(size(&h), before, "no crop is committed");

    open(&mut h);
    key(&mut h, Key::Escape);
    assert!(!is_open(&h), "Escape closes it");
}

#[test]
fn space_and_digits_do_nothing_in_the_picker() {
    let mut h = opened();
    key(&mut h, Key::ArrowDown);
    let ran = h.state().session.journal.len();
    let only = crate::panels::preset_panels::tool_presets::inspect_picker(h.state())["currentToolOnly"].clone();
    for k in [Key::Space, Key::Num2, Key::Num3] {
        key(&mut h, k);
    }
    h.event(egui::Event::Text("3".into()));
    h.run_steps(3);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[0].0), "the selection stays");
    assert!(!h.state().session.journal[ran..].iter().any(|(id, _)| id == "tool.presets.select"), "nothing applied");
    assert_eq!(crate::panels::preset_panels::tool_presets::inspect_picker(h.state())["currentToolOnly"], only, "Current Tool Only unchanged");
    assert!(is_open(&h), "the picker stays open");
}

#[test]
fn home_end_and_page_down_do_not_move_in_the_list() {
    let mut h = opened();
    key(&mut h, Key::ArrowDown);
    let ran = h.state().session.journal.len();
    for k in [Key::End, Key::PageDown, Key::Home] {
        key(&mut h, k);
        assert_eq!(selected(&h).as_deref(), Some(PRESETS[0].0), "{k:?} leaves the list's selection");
    }
    assert!(!h.state().session.journal[ran..].iter().any(|(id, _)| id == "tool.presets.select"), "nothing applied");
    // The arrows still step from where the selection is.
    key(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[1].0));
}

#[test]
fn a_tool_letter_picks_its_tool_and_closes_the_picker() {
    let mut h = opened();
    key(&mut h, Key::B);
    h.run_steps(3);
    assert_eq!(h.state().ui.tool, Tool::Brush, "B goes on to the app");
    assert!(!is_open(&h), "and closes the picker");
}

#[test]
fn the_picker_opens_on_the_preset_last_applied() {
    let mut h = opened();
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::Escape);
    assert!(!is_open(&h));
    open(&mut h);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[1].0), "the last preset applied is selected on opening");
    key(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h).as_deref(), Some(PRESETS[2].0), "Down steps on from it");
}

#[test]
fn tab_reaches_the_list_the_gear_new_and_current_tool_only() {
    let mut h = opened();
    let popover = picker(&h).expect("the picker is open");
    let mut reached = std::collections::BTreeSet::new();
    for _ in 0..12 {
        key(&mut h, Key::Tab);
        let focused = h
            .query_all(egui_kittest::kittest::by())
            .find(|n| n.accesskit_node().is_focused())
            .map(|n| (n.rect(), n.accesskit_node().label().unwrap_or_default().to_string()));
        if let Some((rect, label)) = focused
            && popover.contains(rect.center())
        {
            reached.insert(label);
        }
        assert!(is_open(&h), "Tab keeps the picker open");
    }
    for name in ["Tool Presets", "Tool Preset Options", "Create new tool preset", "Current Tool Only"] {
        assert!(
            reached.iter().any(|label| label.starts_with(name) || label.contains(PRESETS[0].0) && name == "Tool Presets"),
            "Tab reaches {name}: {reached:?}"
        );
    }
    key(&mut h, Key::Escape);
    assert!(!is_open(&h), "Escape leaves the picker: no trap");
}
