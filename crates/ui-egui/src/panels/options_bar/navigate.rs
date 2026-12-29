//! The options bar's members of the Move, Eyedropper, Zoom, Rotate View and Hand tools.

use craft::behavior::IconId;
use craft::ui::buttons::ToggleButton;
use craft::ui::canvas::{NavigateBar, NavigationOptions};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, bind_tracked};
use craft::ui::display::Divider;
use craft::ui::pickers::Select;

use super::check;
use crate::PhotocraftApp;
use crate::state::Tool;

/// The members of the shown `tool` when it is one of the navigation tools.
pub(super) fn members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    match tool {
        Tool::Move => move_members(app, ui),
        Tool::Eyedropper => crate::eyedropper_ui::options(app, ui),
        Tool::Zoom | Tool::RotateView | Tool::Hand => view_members(app, ui, tool),
        _ => {}
    }
}

/// Auto-Select, its target, Show Transform Controls, then the align strip.
fn move_members(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let compact = app.session.prefs().workspace.narrow_options_bar();
    let (auto_select, target, transform) = bind_tracked!(app.ui.tool_options => move_auto_select, move_target, move_show_transform);
    if compact {
        ToggleButton::new(tl!("Auto-Select:"), auto_select).icon(IconId::new("layers")).icon_only().tooltip(tl!("Auto-Select:")).show(ui);
    } else {
        check(ui, tl!("Auto-Select:"), auto_select);
    }
    let targets = [Entry::new("group".to_owned(), tl!("Group").to_owned()), Entry::new("layer".to_owned(), tl!("Layer").to_owned())];
    Select::new(tl!("Auto-Select:").to_owned(), target, &targets).show(ui);
    Divider::vertical().show(ui);
    if compact {
        ToggleButton::new(tl!("Show Transform Controls"), transform)
            .icon(IconId::new("bounding_box"))
            .icon_only()
            .tooltip(tl!("Show Transform Controls"))
            .show(ui);
    } else {
        check(ui, tl!("Show Transform Controls"), transform);
    }
    Divider::vertical().show(ui);
    crate::align_bar::show(app, ui);
}

/// The navigation choices the bar edits: the preferences and the tools' own options, as the framework's
/// [`NavigationOptions`].
fn navigation_options(app: &PhotocraftApp) -> NavigationOptions {
    let general = &app.session.prefs().general;
    let mut options = NavigationOptions::default();
    options.zoom_resizes_windows = general.zoom_resizes_windows;
    options.animated_zoom = general.animated_zoom;
    options.scrubby_zoom = app.ui.tool_options.zoom_scrubby;
    options.scroll_all_windows = app.ui.tool_options.hand_scroll_all;
    options.rotate_all_windows = app.ui.tool_options.rotate_all_windows;
    options
}

/// Zoom, Rotate View and Hand on the framework's `NavigateBar`. The bar edits a copy of the active document's view,
/// which goes back to the document when a field changed it. Its 100 %, Fit Screen and Fill Screen buttons are view
/// commands the canvas runs.
fn view_members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    let mut options = navigation_options(app);
    let before = options;
    if tool == Tool::Hand {
        NavigateBar::hand(&mut options).show(ui);
    } else if let Some(index) = app.session.active_index()
        && let Some(mut view) = crate::canvas::document_display::active_view(app)
    {
        if tool == Tool::Zoom {
            let target = crate::canvas::view_target(app, index, ui.ctx().pixels_per_point(), crate::canvas::scroll_bar_thickness(app, ui));
            // Zoom Out is the bar's `out`; the tool keeps the direction as `zoom_in`.
            let mut out = !app.ui.tool_options.zoom_in;
            // Zoom All Windows is PhotoCraft's own Zoom tool option, not a `NavigationOptions` field.
            let mut all_windows = app.ui.tool_options.zoom_all_windows;
            let shown =
                NavigateBar::zoom(Bind::bound(&mut view), target, &mut options, Bind::bound(&mut out)).zoom_all_windows(Bind::bound(&mut all_windows)).show(ui);
            if app.ui.tool_options.zoom_in == out {
                app.ui.tool_options.zoom_in = !out;
            }
            if app.ui.tool_options.zoom_all_windows != all_windows {
                app.ui.tool_options.zoom_all_windows = all_windows;
            }
            crate::chrome_ui::zoom_alert(app, shown.invalid_zoom);
            write_view(app, index, &view, !shown.view.is_empty());
        } else {
            let shown = NavigateBar::rotate_view(Bind::bound(&mut view)).rotation_options(&mut options).show(ui);
            if !shown.view.is_empty()
                && let Some(stored) = app.ui.views.get_mut(index)
            {
                // The bar only turns the view and already bounds the angle; normalizing would fold -180 to +180.
                stored.rotation = view.rotation as f32;
            }
        }
    }
    if options != before {
        app.ui.tool_options.zoom_scrubby = options.scrubby_zoom;
        app.ui.tool_options.hand_scroll_all = options.scroll_all_windows;
        app.ui.tool_options.rotate_all_windows = options.rotate_all_windows;
        // Resize Windows to Fit is Preferences › Zoom Resizes Windows itself, as in Photoshop: one setting, shown in
        // both places and applied by `canvas/document_windows.rs`.
        if options.zoom_resizes_windows != before.zoom_resizes_windows {
            app.session.prefs.edit(|p| p.general.zoom_resizes_windows = options.zoom_resizes_windows);
        }
    }
}

/// Gives document `index` the bar's `view` when a field edited it this pass.
fn write_view(app: &mut PhotocraftApp, index: usize, view: &craft::behavior::CanvasView, edited: bool) {
    if !edited {
        return;
    }
    let ppp = app.canvas_ppp();
    if let Some(v) = app.ui.views.get_mut(index) {
        v.set_from(view, ppp);
    }
}

#[cfg(test)]
#[path = "../../rotate_view_dial_input_tests.rs"]
mod rotate_view_dial_input_tests;
