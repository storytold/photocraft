use super::{PhotocraftApp, Tool, Value, json};
use crate::app::framework::SourceStates;
use crate::canvas_tool_menu::{CanvasToolMenu, MenuKind};
use craft::ui::contract::Entry;
use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use craft::ui::menu::PanelRow;

/// One row of a menu as `ui.inspect` lists it: a separator, a heading, or an item with its id.
fn entry_json(entry: &Entry<String>) -> Value {
    if entry.is_separator() {
        json!({"separator": true})
    } else if entry.is_heading() {
        json!({"heading": entry.label().as_str()})
    } else {
        json!({"label": entry.label().as_str(), "id": entry.value(), "enabled": entry.is_enabled(), "checked": entry.is_checked()})
    }
}

/// The menu rows of a panel as they show: without the ones the user hid and the separators that would then stand at an
/// end or twice in a row. `ui.menu.invoke` runs a command row's `id`, with its `params` when it has some; its title, check
/// and enabled state come from `states`, which a command run in the same batch has already changed, else from the last
/// frame; a row is also not enabled while the gate, an open dialog's modal rule or its instance's liveness refuses it. A submenu row has `entries`, and the `key` that names it in Edit › Menus when it has one.
fn panel_rows_json(app: &PhotocraftApp, states: &SourceStates, rows: &[PanelRow]) -> Vec<Value> {
    fn row_json(app: &PhotocraftApp, states: &SourceStates, row: &PanelRow) -> Option<Value> {
        let ctx = app.ctx();
        let submenu =
            |label: &str, enabled: bool, rows: &[PanelRow]| json!({"label": label, "enabled": enabled, "entries": panel_rows_json(app, states, rows)});
        match row {
            PanelRow::Hidden(_) => None,
            PanelRow::Tinted(_, row) => row_json(app, states, row),
            PanelRow::Keyed(key, row) => {
                let mut json = row_json(app, states, row)?;
                if let Some(json) = json.as_object_mut().filter(|json| json.contains_key("entries")) {
                    json.insert("key".to_owned(), json!(&**key));
                }
                Some(json)
            }
            PanelRow::Separator => Some(json!({"separator": true})),
            PanelRow::Submenu(label, rows) => Some(submenu(label.as_str(), true, rows)),
            PanelRow::SubmenuEnabled(label, enabled, rows) => Some(submenu(label.as_str(), *enabled, rows)),
            _ => {
                let command = crate::panel_docking::panel_row_command(row)?;
                let shown = craft::ui::runtime::commands::resolve(ctx, command.clone());
                let now = states.iter().find(|(of, _)| of == command).map(|(_, state)| state);
                let title = now.and_then(|state| state.title_ref()).unwrap_or(&shown.label);
                let label = if let PanelRow::Labelled(label, _) = row { label.as_str() } else { &**title };
                // A fresh state's check is shown at once; its enabled flag still answers to what the last frame's resolution
                // refused besides the state (the runtime's modal rule, the instance's liveness: the last published state
                // was enabled and the command resolves disabled) and to the app's gate as it is now, for the commands it
                // judges.
                let (enabled, checked) = now.map_or((shown.enabled, shown.checked), |state| {
                    let published = app.framework.held_states.states.get(command).is_none_or(|published| published.is_enabled());
                    let refused_besides_state = published && !shown.enabled;
                    (state.is_enabled() && !refused_besides_state && crate::menus::allows(app, command), state.is_checked())
                });
                let mut json = json!({"label": label, "id": command.id.as_str(), "enabled": enabled, "checked": checked});
                if command.params.as_object().is_some_and(|params| !params.is_empty()) {
                    json["params"] = command.params.clone();
                }
                Some(json)
            }
        }
    }
    let is_separator = |row: &Value| row.get("separator").is_some();
    let mut shown: Vec<Value> = Vec::new();
    for row in rows.iter().filter_map(|row| row_json(app, states, row)) {
        if !is_separator(&row) || shown.last().is_some_and(|last| !is_separator(last)) {
            shown.push(row);
        }
    }
    if shown.last().is_some_and(is_separator) {
        shown.pop();
    }
    shown
}

/// The panel menu of each panel in front in the dock's layout that has rows of its own, by panel id (#31470), also while
/// Tab hides the panels. The rows the dock adds (Tab Group, Close …, Show All Menu Items) are not listed.
fn panel_menus(app: &PhotocraftApp) -> Value {
    let front = crate::panels::registry::PANELS.iter().filter(|panel| crate::panel_docking::is_front(app, panel.id));
    let menus = front.map(|panel| {
        let states = (panel.states)(app, panel.id);
        (panel.id.to_owned(), Value::Array(panel_rows_json(app, &states, &crate::panel_docking::customized_rows(app, panel.id))))
    });
    Value::Object(menus.filter(|(_, rows)| rows.as_array().is_some_and(|rows| !rows.is_empty())).collect())
}

/// The agent link for `ui.inspect`: its status (`port`, `launchFlags`, `error`), the suite's
/// `AI-MCP` flag (`mcpFlag`) and the ArtCraft Launcher's switch (`launcher`).
fn agent_link_json(app: &PhotocraftApp) -> Value {
    let status = app.services.agent_link_status();
    let switch = app.services.agent_switch.as_ref();
    let mut v = json!(status);
    if let Some(m) = v.as_object_mut() {
        m.insert("mcpFlag".into(), json!(switch.is_some_and(|s| s.mcp_flag())));
        m.insert("launcher".into(), json!(switch.is_some_and(|s| s.launcher())));
    }
    v
}

/// The open canvas context menu's rows for `ui.state`: the spelling suggestions first (type edit
/// menu over a misspelled word), then the menu's own rows, in the order the menu shows them.
fn context_entries(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Vec<Value> {
    crate::canvas_tool_menu::entries(app, menu).iter().map(entry_json).collect()
}

/// The painting tools' Shift+right-click menu: the current mode, the labels `ui.context.choose` takes and the rows.
fn brush_mode_menu(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Value {
    use crate::brush_mode_menu as m;
    let tool = app.ui.tool;
    let plain = matches!(menu.kind, MenuKind::BrushMode { plain: true });
    let current = m::checked(app, tool, plain);
    json!({
        "pos": menu.pos,
        "tool": tool,
        "mode": current.and_then(|item| m::shown_label(app, item)),
        "choices": m::labels(app, tool),
        "items": m::entries(app, tool, plain).iter().map(entry_json).collect::<Vec<_>>(),
    })
}

/// The last pass's rect of each canvas and hosted dialog, as `[x0, y0, x1, y1]` in screen points. An id
/// the framework reports no rect for (absent, behind the modal, no area) is left out.
fn rects(app: &PhotocraftApp, ctx: &egui::Context) -> Value {
    use craft::ui::runtime::access::bounds;
    let rect = |id: egui::Id| bounds(ctx, id).map(|r| json!([r.min.x, r.min.y, r.max.x, r.max.y]));
    let mut out = serde_json::Map::new();
    for idx in 0..app.session.documents().len() {
        if let Some(r) = rect(crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id()) {
            out.insert(format!("canvas.{idx}"), r);
        }
    }
    for dialog in app.framework.dialogs.open_dialogs() {
        if let Some(r) = rect(dialog.id) {
            out.insert(dialog_key(app, dialog.id), r);
        }
    }
    Value::Object(out)
}

/// The open floating document windows (from `ui.window.open`, Float in Window, Float All in Windows): each entry's
/// `id` is accepted by `ui.window.close {window}` and `ui.screenshot {window}` (#28877).
fn floating_windows(app: &PhotocraftApp) -> Value {
    let list: Vec<Value> = app
        .ui
        .document_windows
        .floating
        .iter()
        .map(|(group, rect)| {
            let shown = group.shown.or_else(|| group.documents.first().copied());
            let document = shown.and_then(|key| crate::canvas::tabs::document_index(app, key.doc));
            let view = shown.and_then(|key| crate::canvas::document_windows::view_of(app, key));
            let tabs: Vec<Value> = group
                .documents
                .iter()
                .filter_map(|key| {
                    let doc = crate::canvas::tabs::document_index(app, key.doc)?;
                    Some(json!({"document": doc, "view": key.view}))
                })
                .collect();
            json!({
                "id": group.id,
                "document": document,
                "viewKey": shown.map(|key| key.view),
                "view": view,
                "rect": [rect.min.x, rect.min.y, rect.max.x, rect.max.y],
                "tabs": tabs,
            })
        })
        .collect();
    Value::Array(list)
}

/// The key `rects` stores hosted dialog `id` under: the id `dialogs` lists it by, so the unsaved-changes prompt is
/// [`crate::discard_ui::CONTROL_ID`] there too (#15544), any other dialog its host id.
pub(super) fn dialog_key(app: &PhotocraftApp, id: egui::Id) -> String {
    if crate::discard_ui::host_id(app) == Some(id) { crate::discard_ui::CONTROL_ID.to_string() } else { id.value().to_string() }
}

/// The notices posted since the last pass and the toast cards on screen in every window.
fn notices(app: &PhotocraftApp, ctx: &egui::Context) -> Value {
    let mut all: Vec<Value> = app.ui.notices.iter().map(|notice| serde_json::to_value(notice).unwrap_or_default()).collect();
    all.extend(craft::ui::runtime::toast::snapshot(ctx).into_iter().map(|(window, card)| {
        json!({
            "window": window.as_str(),
            "id": card.id.value(),
            "title": card.toast.title.as_ref().map(|title| title.as_str()),
            "lines": card.toast.lines.iter().map(|line| line.as_str()).collect::<Vec<_>>(),
            "tone": card.toast.tone.name(),
        })
    }));
    Value::Array(all)
}

/// Adds the open prompt's `title`, `message` and `paragraphs`, as it shows them, to its entry in `dialogs`.
fn describe_prompt(app: &PhotocraftApp, dialogs: &mut Value) {
    let Some(prompt) = app.framework.dialogs.get::<StandardPrompt>() else { return };
    let id = prompt.id().value().to_string();
    let Some(entry) = dialogs.as_array_mut().and_then(|list| list.iter_mut().find(|dialog| dialog["id"] == id.as_str())) else { return };
    let host = app.framework.host();
    entry["title"] = json!(prompt.shown_title(host));
    entry["message"] = json!(prompt.shown_message(host));
    entry["paragraphs"] = json!(prompt.shown_paragraphs(host));
}

/// Snapshot of everything on screen, addressable by id.
pub fn inspect(app: &PhotocraftApp, ctx: &egui::Context) -> Value {
    let screen = ctx.content_rect();
    // Snap To and Pattern Preview belong to the active document (#19610, #32397): a document activated in this batch
    // reports its own before the next command or frame syncs them.
    let mut view = app.ui.view.clone();
    view.snap_to = view.snap_to_of(app.session.active().map(|st| st.doc.id));
    view.pattern_preview = crate::view_cmds::pattern_preview_on(app);
    // The framework host's dialogs in their one stack order (top last).
    let mut dialogs = craft::automation::dialogs::inspect(&app.framework.dialogs);
    crate::layer_style::describe_params(app, &mut dialogs);
    crate::layers_panel_ui::describe_locks(&mut dialogs);
    describe_prompt(app, &mut dialogs);
    crate::discard_ui::describe(app, &mut dialogs);
    if let (Some(find), Some(dialogs)) = (crate::dialogs::find_replace_ui::inspect(app), dialogs.as_array_mut()) {
        dialogs.insert(0, find);
    }
    if let (Some(match_font), Some(dialogs)) = (crate::dialogs::match_font_ui::inspect(app), dialogs.as_array_mut()) {
        dialogs.insert(0, match_font);
    }
    // Keyboard Shortcuts and Menus draws beneath the host's dialogs, outside the host (#15544).
    if let (Some(shortcuts), Some(list)) = (crate::prefs_ui::shortcuts::inspect(app), dialogs.as_array_mut()) {
        list.insert(0, shortcuts);
    }
    // Last frame's task bar rect, unless the bar that drew it can't show now (hidden by `ui.set`
    // before the next draw): a Crop bar hidden by another tool is not reported as the image bar
    // that takes its place in the next draw.
    let (crop, text, image) =
        (crate::crop_task_bar::eligible(app), crate::tools::type_tool::task_bar::eligible(app), crate::tools::place_action_bar::eligible(app));
    let comparing = crate::canvas::compare_split::on(app);
    let still = match app.ui.task_bar_track.context {
        crate::state::TaskBarContext::Compare { .. } => crate::tools::compare_task_bar::eligible(app),
        // The comparison has the only bar while it is on.
        _ if comparing => false,
        crate::state::TaskBarContext::Crop { .. } => crop,
        crate::state::TaskBarContext::Text { .. } => text,
        crate::state::TaskBarContext::Image { .. } => image,
        crate::state::TaskBarContext::AdjustmentBrush { .. } => crate::tools::adjustment_brush::task_bar_eligible(app),
        crate::state::TaskBarContext::Mask { .. } => crate::tools::mask_task_bar::eligible(app),
        crate::state::TaskBarContext::Cutout { .. } => crate::tools::cutout_task_bar::eligible(app),
        crate::state::TaskBarContext::Selection { .. } => crate::tools::selection_task_bar::eligible(app),
        _ => crop || text || image || crate::tools::selection_task_bar::eligible(app),
    };
    // The box of a dropped patch has a bar of its own, also while comparing; the comparison's bar is the only other one.
    let dropped_patch = app.ui.transform.is_none() && crate::cam_transform::active(app);
    let task_bar_rect = app
        .ui
        .task_bar_shown
        .filter(|_| still && !(comparing && dropped_patch))
        .or_else(|| crate::transform_task_bar::shown_rect(app, app.ctx()).filter(|_| !comparing || dropped_patch))
        .or_else(|| crate::shape_task_bar::shown_rect(app, app.ctx()).filter(|_| !comparing))
        .or_else(|| crate::tools::gradient_task_bar::shown_rect(app, app.ctx()).filter(|_| !comparing));
    let frame_bar = if task_bar_rect.is_none() && !comparing { crate::frame_tool::task_bar::shown(app, ctx) } else { None };
    let task_bar_rect = task_bar_rect.or_else(|| frame_bar.as_ref().map(|(rect, _)| [rect.min.x, rect.min.y, rect.max.x, rect.max.y]));
    // The contextual task bar's visibility, screen points, and saved location (#10890).
    let mut task_bar = json!({
        "enabled": app.ui.panels.context_task_bar,
        "visible": task_bar_rect.is_some(),
        "rect": task_bar_rect,
        "pinned": app.ui.panels.task_bar.pinned,
        "at": app.ui.panels.task_bar.at,
        "offset": app.ui.panels.task_bar.offset,
    });
    if let Some((_, frame)) = frame_bar {
        task_bar["kind"] = json!("frame");
        task_bar["variant"] = json!(if frame.empty { "empty" } else { "filled" });
        task_bar["buttons"] = json!(frame.buttons);
    }
    // The one open canvas context menu, told apart by its kind.
    let menu = app.ui.canvas_tool_menu.as_ref();
    let kind = menu.map(|menu| &menu.kind);
    // The old `panels` and `dockTabs` words, derived from the workspace for readers that still use them.
    let legacy = crate::panel_docking::legacy_view(app);
    let picker = &app.ui.brush_picker_state;
    // Preserve the tool option in the control response after moving its value to Preferences.
    let mut tool_options = (*app.ui.tool_options).clone();
    tool_options.transform.show_reference_point = app.session.prefs().tools.show_reference_point;
    // The Adjustment Brush's Subtract as its options bar shows it: a mask's black foreground is Subtract (#31172).
    tool_options.adjustment_brush_subtract = crate::adjustment_brush::subtracts(app);
    // ...and its kind as the next stroke has it, before a frame has taken over a layer selected in this drain.
    if let Some(followed) = crate::adjustment_brush::kind_to_follow(app) {
        tool_options.adjustment_brush_kind = followed.into();
    }
    // Window › Options (#16795): whether the options bar is on; where it sits (docked under the menu bar, or floating
    // with its top-left corner `at` in the document area) and whether its grip takes a drag.
    let mut options_bar = crate::workspace_ui::options_place_json(app.workspaces.options_place);
    options_bar["enabled"] = json!(app.ui.panels.options_bar);
    options_bar["gripEnabled"] = json!(crate::panels::options_bar::grip_enabled(app));
    let mut out = json!({

        "window": {"width": screen.width(), "height": screen.height(), "pixelsPerPoint": ctx.pixels_per_point()},
        "scratch": photocraft_raster::spill::stats(),
        "memory": photocraft_raster::memory::stats(),
        "tool": app.ui.tool,
        "compareSplit": crate::canvas::compare_split::report(app),
        "selectionMode": app.ui.selection_mode(),
        "toolOptions": tool_options,
        "artboardTool": app.ui.artboard_tool,
        "perspectiveCrop": crate::perspective_crop_ui::quad(app),
        "strokeOptionsOpen": app.ui.shape_stroke_open,
        "magnetic": crate::magnetic_lasso_ui::inspect(app),
        "textEdit": app.ui.text_edit,
        // The paragraph box's overflow flag (set by the overlay each frame): agents
        // learn the overflow without a screen; never persisted (serde skip). Gated on the
        // session: the flag is a per-frame snapshot, and an `ui.inspect` running between the
        // frame that ended the edit and the one that resets the flag would otherwise report
        // overflow beside `"textEdit": null`.
        "typeBoxOverflow": app.ui.text_edit.is_some() && app.ui.type_box_overflow,
        // Spell check as you type (#8204): the words of the edited text underlined on the canvas, as character ranges.
        "misspelledWords": crate::type_tool::marked_words(app),
        "typeTransform": crate::type_transform::inspect(app),
        "camTransform": app.ui.cam_transform,
        "layerMenu": menu.zip(kind).and_then(|(menu, kind)| match kind {
            MenuKind::Layers { layers, .. } => Some(json!({
                "pos": menu.pos,
                "layers": layers.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
            })),
            _ => None,
        }),
        "layerPicker": app.ui.layer_picker,
        "brushModeMenu": menu.filter(|menu| matches!(menu.kind, MenuKind::BrushMode { .. })).map(|menu| brush_mode_menu(app, menu)),
        // The gradient preset picker a right-click with the Gradient tool opens (#12013): its screen point, or null.
        "gradientPicker": app.ui.gradient_picker.map(|pos| json!({"pos": pos})),
        "brushPicker": app.ui.brush_picker.map(|pos| json!({
            "pos": pos,
            "list": {
                "view": picker.browser.view,
                "filter": picker.browser.filter,
                // The card's parts.
                "showName": picker.parts.name,
                "showStroke": picker.parts.stroke,
                "showTip": picker.parts.tip,
                // The footer slider: the cards' width scale.
                "scale": picker.browser.zoom,
            },
        })),
        // The options bar's tool preset picker (#16796).
        "toolPresetPicker": crate::panels::preset_panels::tool_presets::inspect_picker(app),
        "canvasToolMenu": menu.filter(|menu| !matches!(menu.kind, MenuKind::Layers { .. } | MenuKind::BrushMode { .. })).map(|menu| {
            json!({
                "pos": menu.pos,
                "tool": menu.tool,
                "pasteboard": matches!(menu.kind, MenuKind::Pasteboard),
                "guide": matches!(menu.kind, MenuKind::Guide),
                "crop": matches!(menu.kind, MenuKind::Crop { .. }),
                "entries": context_entries(app, menu)
            })
        }),
        "panels": legacy.get("panels").cloned().unwrap_or_else(|| json!(app.ui.panels)),
        "optionsBar": options_bar,
        "taskBar": task_bar,
        "dockTabs": legacy.get("dockTabs").cloned().unwrap_or(Value::Null),
        "docking": app.ui.docking,
        "statusInfo": crate::chrome_ui::status_key(&app.ui.chrome, app.session.active().map(|st| st.doc.id)),
        "view": view,
        "views": app.ui.views,
        // Read-only transient view state: the document itself and its history are unchanged.
        "birdsEyeView": app.session.active_index().and_then(|idx| crate::canvas::tools::birds_eye_view(app, idx)).map(|overview| {
            let original = overview.original();
            let fitted = overview.fitted();
            json!({ "active": true, "originalZoom": original.zoom, "fitZoom": fitted.zoom,
                "rotation": original.rotation,
                "frame": overview.shows_frame().then(|| overview.frame().map(|point| [point.x, point.y])),
                "center": [overview.center().x, overview.center().y] })
        }),
        "dialogs": dialogs,
        "rects": rects(app, ctx),
        "windows": floating_windows(app),
        "theme": app.ui.theme.id().as_str(),
        "themeDark": app.ui.theme.is_dark(),
        "status": app.ui.status,
        "statusError": app.ui.status_error,
        "notices": notices(app, ctx),
        "updatesOpen": app.ui.updates_open,
        "updates": {
            "supported": cfg!(not(target_arch = "wasm32")),
            "currentVersion": photocraft_engine::build_info::VERSION,
            "status": crate::updates_ui::status_message(app),
        },
        "gpuFallbackNotice": app.ui.gpu_fallback_notice,
        "frame": app.frame,
        "session": photocraft_engine::inspect::session(&app.session),
        "document": app.session.active().map(photocraft_engine::inspect::document),
        "perf": {
            "fps": app.fps,
            "timings": app.perf,
            "strokeTrace": app.stroke_trace.last,
            "renderPath": crate::render_path::inspect(app),
            "slowFrames": app.slow_frames,
        },
        "brush": {"size": app.session.tools.brush.size, "hardness": app.session.tools.brush.hardness, "opacity": app.session.tools.brush.opacity},
        "selectionBrush": selection_brush(app),
        "distort": app.distort.describe(),
        "jobs": crate::jobs_ui::inspect(app),
        "agentLink": agent_link_json(app),
        "histogram": crate::histogram_panel::inspect(app),
        "cameraRaw": crate::camera_raw_ui::describe(app),
    });
    // The active document's Layers panel filter (#10877) and its switch (#18186).
    out["layerFilter"] = json!(app.ui.layer_filter);
    out["layerFilter"]["on"] = json!(!app.ui.layer_filter_off);
    out["panelMenus"] = panel_menus(app);
    out
}

/// The Selection Brush's options bar (#16848): the mode it shows, whether Subtract can be chosen (a
/// selection exists), Opacity, Size and Hardness of the tool's own brush, also while another
/// tool's brush is live, in the bar's units, and the Overlay Option colour's id (#16849).
fn selection_brush(app: &PhotocraftApp) -> Value {
    let brush = if app.ui.brush_tool == Tool::SelectionBrush {
        Some((*app.session.tools.brush).clone())
    } else {
        app.ui.tool_brushes.iter().find(|(t, _)| *t == Tool::SelectionBrush).map(|(_, b)| b.clone())
    };
    let brush = brush.unwrap_or_else(|| crate::paint_mouse::fresh_brush(Tool::SelectionBrush, &app.session.tools.brush));
    json!({
        "mode": if crate::retouch_ui::selection_brush_subtracts(app) { "subtract" } else { "add" },
        "subtractEnabled": crate::tool_feedback::has_selection(app),
        "opacity": (brush.opacity * 100.0).round(),
        "size": brush.size.round(),
        "hardness": (brush.hardness * 100.0).round(),
        "overlayColor": app.ui.tool_options.selection_brush_overlay.id(),
    })
}

#[cfg(test)]
#[path = "inspect_frame_task_bar_tests.rs"]
mod inspect_frame_task_bar_tests;
