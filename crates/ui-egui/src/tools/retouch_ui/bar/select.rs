//! The Retouch options bar's selection family: Quick Selection and Object Selection.

use craft::behavior::IconId;
use craft::behavior::geometry::SelectionOperation;
use craft::imaging::ui::select::{SelectionOpWords, selection_operations};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, Trigger, bind_tracked, clicked};
use craft::ui::display::Divider;
use craft::ui::menu::Menu;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::Env;
use craft::ui::text::RangeAlert;
use serde_json::json;

use super::heal::check;
use crate::PhotocraftApp;
use crate::option_cells::hint;
use crate::state::{ObjectFinderMode, QuickSelectionMode};

/// The Select Subject button both selection tools carry; `empty` is the message when nothing is found.
fn select_subject(ui: &mut egui::Ui, app: &mut PhotocraftApp, empty: &str) {
    if clicked(&Button::new(tl!("Select Subject")).show(ui)) {
        let r = app.run("select.subject", json!({}));
        crate::retouch_ui::report_smart_result(app, r, empty);
    }
}

/// Quick Selection's New / Add / Subtract segments (#12925), after the preset picker: its own
/// mode in the tool options, without Intersect, so it never shares or moves the mode the other
/// selection tools' bars keep in `app.ui.selection_mode`.
fn quick_mode(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let words = Env::of(ui).words::<SelectionOpWords>();
    let entries: Vec<Entry<SelectionOperation>> = selection_operations(&words).into_iter().take(3).collect();
    let current = match app.ui.tool_options.quick_selection_mode {
        QuickSelectionMode::New => SelectionOperation::New,
        QuickSelectionMode::Add => SelectionOperation::Add,
        QuickSelectionMode::Subtract => SelectionOperation::Subtract,
    };
    let picked = Segmented::new(tl!("Selection mode").to_owned(), Bind::given(current), &entries).show(ui).value().copied();
    if let Some(op) = picked {
        app.ui.tool_options.quick_selection_mode = match op {
            SelectionOperation::Add => QuickSelectionMode::Add,
            SelectionOperation::Subtract => QuickSelectionMode::Subtract,
            _ => QuickSelectionMode::New,
        };
    }
}

/// Quick Selection's options: the New / Add / Subtract mode (#12925), Sample All Layers,
/// Enhance Edge and Select Subject.
pub(super) fn quick_selection(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    quick_mode(app, ui);
    Divider::vertical().show(ui);
    let (sample_all, enhance_edge) = bind_tracked!(app.ui.tool_options => sample_all.quick_selection, enhance_edge);
    check(ui, tl!("Sample All Layers"), sample_all, true, None);
    check(ui, tl!("Enhance Edge"), enhance_edge, true, None);
    hint(ui, crate::i18n::fmt(tl!("{key} to subtract"), &[("key", &crate::shortcuts::pretty("Alt"))]));
    Divider::vertical().show(ui);
    select_subject(ui, app, tl!("No subject found — try Object Selection or the Lasso"));
    None
}

/// A row of the Object Selection gear menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GearOption {
    Finder,
    Subtract,
    Auto,
    Manual,
}

/// The Refresh button and the gear menu after the operation segments (#12857): Object Finder,
/// Object Subtract (stored only) and Object Finder Mode (Auto or Manual Refresh).
fn finder_buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let refresh = IconButton::new(IconId::new("rotate_cw")).label(tl!("Refresh").to_string()).tooltip(tl!("Click to refresh object finder.")).show(ui);
    let label = tl!("Set additional options").to_string();
    let button = IconButton::new(IconId::new("settings")).label(label.clone()).tooltip(tl!("Set additional options")).popup(PopupKind::Menu).show(ui);
    let o = &app.ui.tool_options;
    let auto = o.object_finder_mode == ObjectFinderMode::Auto;
    let entries = [
        Entry::new(GearOption::Finder, tl!("Object Finder").to_string()).checked(o.object_finder),
        Entry::new(GearOption::Subtract, tl!("Object Subtract").to_string()).checked(o.object_subtract),
        Entry::new(GearOption::Auto, tl!("Auto Refresh").to_string()).checked(auto),
        Entry::new(GearOption::Manual, tl!("Manual Refresh").to_string()).checked(!auto),
    ];
    let picked = Menu::new(label).opened_by(&button, Trigger::Press).pick(ui, &entries).picked;
    if let Some(picked) = picked {
        let o = &mut app.ui.tool_options;
        match picked {
            GearOption::Finder => o.object_finder = !o.object_finder,
            GearOption::Subtract => o.object_subtract = !o.object_subtract,
            GearOption::Auto => o.object_finder_mode = ObjectFinderMode::Auto,
            GearOption::Manual => o.object_finder_mode = ObjectFinderMode::Manual,
        }
    }
    if clicked(&refresh) {
        crate::object_finder::refresh(app);
    }
}

/// Object Selection's options: the selection operation (#12853), Refresh and the gear menu,
/// Sample All Layers and Hard Edge.
pub(super) fn object_selection(ui: &mut egui::Ui, app: &mut PhotocraftApp) -> Option<RangeAlert> {
    crate::panels::options_bar::selection::operation_segments(app, ui, true);
    Divider::vertical().show(ui);
    finder_buttons(app, ui);
    let (sample_all, hard_edge) = bind_tracked!(app.ui.tool_options => sample_all.object_selection, object_hard_edge);
    check(ui, tl!("Sample All Layers"), sample_all, true, None);
    check(ui, tl!("Hard Edge"), hard_edge, true, None);
    Divider::vertical().show(ui);
    select_subject(ui, app, tl!("No subject found — try a rectangle around the object"));
    None
}
