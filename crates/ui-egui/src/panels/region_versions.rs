//! The versions of what the shell's slots, the docked panels and the document area show (#16118). The shell replays
//! a slot, and PhotoCraft's views a panel body or the document area, while its version holds and no input reaches it:
//! the frame adds its last run again instead of running every control in it. The title and options bars are the shell's
//! versioned slots ([`title_bar`], [`options_bar`]); the status bar ([`status_bar`]) is a `MemoView` at the bottom of
//! the document area, or part of the canvas in n-up layouts, where each pane has its own; each panel body and the document area is a `MemoView`
//! whose key is its version. A version covers the app data its region shows that
//! can change while no input reaches the region: the preferences and the active document in every version
//! (`settings`); the active layer, the targets and the tool in the versions of the regions that may show them
//! (`chrome`); what a command changes (the commands run and the active document's revision) in the versions of the
//! regions that show the document, which `version` builds on `chrome`. The toolbar and its footer follow `chrome`; the
//! title bar (`version` while one of its menus is open), the status bar, a hidden panel and the panels that show a
//! library follow `settings` with what each shows of the rest. A version also holds what the region shows of the
//! canvas view, a job or the brush and colours, and what an edit elsewhere changes without a command, such as a box or
//! pin dragged on the canvas. Input inside a region runs it whatever its version, and so does a repaint it asks for
//! itself.

use std::hash::{Hash, Hasher};

use craft::ui::contract::{MemoKey, MemoProps, MemoView};
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::jobs::JobId;

use super::PhotocraftApp;
use crate::color_picker_ui::PickWindow;
use crate::state::Tool;

/// A docked panel's body: the panel and the app it reads, which its version stands for.
#[derive(MemoProps)]
struct PanelBody<'a> {
    id: &'a str,
    version: u64,
    #[memo_props(covered_by = "version", reason = "the panel's version holds everything its body shows of the app")]
    app: &'a mut PhotocraftApp,
}

/// Panel `id`'s body, replaying while [`panel`]'s version holds.
pub(crate) fn show_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: &str) {
    // A press in a floating panel's own window is seen in that window's pass only (#18645).
    super::layer_props_ui::sync_transform_panel_focus(app, ui.ctx());
    let version = panel(app, id);
    let body = PanelBody { id, version, app };
    let fields = MemoView::new(("photocraft.panel", id), body, |body: &mut PanelBody<'_>, ui: &mut egui::Ui| {
        // The replay audit runs a view that replays to compare the two; that run is the replay, not a run.
        #[cfg(test)]
        if !craft::ui::testing::in_audit_run(ui.ctx()) {
            PANEL_RUNS.with_borrow_mut(|runs| runs.push(body.id.to_owned()));
        }
        // Properties returns where its Transform fields stand while a transform box is open, which a replay returns
        // moved with the panel; a rect saved from inside the run would stay where the fields were (#18645).
        let tracked = body.id == "properties" && real_pass(ui);
        if tracked {
            body.app.properties_transform_rect = None;
        }
        super::panel_docking::body(body.app, ui, body.id);
        if tracked { body.app.properties_transform_rect.map(|(_, rect, _)| rect) } else { None }
    })
    .show(ui);
    if id == "properties" && real_pass(ui) {
        let (viewport, layer) = (ui.ctx().viewport_id(), ui.layer_id());
        app.properties_transform_rect = fields.flatten().map(|rect| (viewport, rect, layer));
    }
}

/// Whether `ui` is in a pass that shows the panel as it stands, not one that only measures it.
pub(crate) fn real_pass(ui: &egui::Ui) -> bool {
    !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx())
}

#[cfg(test)]
thread_local! {
    /// The panel bodies that ran on this thread, by id, since [`take_panel_runs`] last took them.
    static PANEL_RUNS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The ids of the panel bodies that ran on this thread since the last call, in order.
#[cfg(test)]
pub(crate) fn take_panel_runs() -> Vec<String> {
    PANEL_RUNS.take()
}

/// The version of the options bar: every tool option (`app.ui.tool_options`, all of which the bar shows; keys, the
/// canvas menu, the canvas and its task bars, panels and presets write them without a command), the commit and cancel
/// cells and hints of an edit the canvas opens or ends ([`options_bar::edit_key`](super::options_bar::edit_key)), the
/// Zoom and Rotate View tools' zoom and rotation ([`bar_view`]), an open Free Transform, Puppet Warp or Perspective Warp, which shows its own members in place
/// of the tool's, with what a drag on the canvas changes (the box, the picked pin, the planes; Escape ends them without
/// a command, #15547), the Crop tool's frame state, the Frame tool's stroke, the type members' caret or selection and
/// the font families they list ([`families_key`](crate::type_tool::families_key)), the brush and its presets, the colours,
/// and the vector bar's "Make" row's own two ingredients: the Pen draft's anchor count and the Work Path the
/// app hides (#12892), which a Pen drawing click by click changes with no History step (#12890). Which path is
/// selected is already in [`version`]; the hidden path is held as its document's place, since its content can only
/// change with the document's revision, which `version` holds too.
pub(crate) fn options_bar(app: &PhotocraftApp) -> u64 {
    options_bar_of(app, crate::transform_tool::bar_key(app))
}

/// The layout version of the options bar ([`options_bar`] with the open Free Transform's [`bar_layout_key`] in place of
/// its live box): a Free Transform drag changes the values of the bar's fields in every frame and not what the bar
/// shows, so the bar keeps its layout through the drag instead of measuring itself again in every frame (#21698).
///
/// [`bar_layout_key`]: crate::transform_tool::bar_layout_key
pub(crate) fn options_bar_layout(app: &PhotocraftApp) -> u64 {
    options_bar_of(app, crate::transform_tool::bar_layout_key(app))
}

/// [`options_bar`] with `transform` as the open Free Transform's key.
fn options_bar_of(app: &PhotocraftApp, transform: Option<u64>) -> u64 {
    let panels = (
        super::panel_docking::is_shown(app, "brushSettings"),
        super::panel_docking::window_menu_checked(app, "cloneSource"),
        app.ui.tool == Tool::Note && super::panel_docking::is_checked(app, "notes"),
        app.ui.tool_preset_picker,
    );
    // The Note tool's Author and Color show the selected note's, or the defaults with none: a click on the canvas that
    // selects or clears the selection runs no command, and with a press and release in one pass no gesture shows either.
    let note = (app.ui.tool == Tool::Note).then(|| crate::analysis::selected_note(app));
    let sessions = (panels, transform, crate::puppet_ui::bar_key(app), crate::perspective_ui::bar_key(app), crate::crop_ui::bar::bar_key(app), note);
    // Confirming a color already first in Recents changes the Frame stroke without changing preferences.
    let frame_stroke = (app.ui.tool == Tool::Frame).then(|| serialized(&app.ui.frame_tool.stroke));
    let shown = (app.ui.tool_options.revision(), super::options_bar::edit_key(app), text_target(app), crate::type_tool::families_key(), frame_stroke);
    // A canvas gesture's start and end change what the bar enables (the symmetry menu's Transform entry), and ⇧ held
    // over the canvas the mode a marquee shows (#18124): a key held there is no input to the bar. The Selection
    // Brush's and the Brush's Enter ask the bar's Opacity field to take the keyboard (#20341, #17611).
    let focus = (app.ui.focus_selection_brush_opacity, app.ui.focus_brush_opacity);
    let gesture = (crate::canvas::tools::in_gesture(app), super::options_bar::selection::shift_adds(app), focus, app.held_erase);
    let hidden =
        app.session.active().map(|st| (st.doc.id.0, app.ui.hidden_work_path.as_ref().map(|(id, _)| *id), crate::direct_select::work_path_put_away(app)));
    let paths = (app.ui.pen.as_ref().map(|p| p.draft.knots.len()), hidden);
    // The bar's right end: the Search button shows whether the search is open (Escape closes it without a command), and
    // the workspace switcher's menu the workspaces and the current one (the New and Delete dialogs change them without
    // a command).
    let set = &app.workspaces.set;
    let saved = set.saved.iter().map(|w| (&w.id, &w.name)).collect::<Vec<_>>();
    let right_end = (app.ui.palette.open, &set.current, saved, &app.workspaces.deleted_builtin);
    // The grip at its left end: Lock Workspace disables it on a docked bar, and floating the bar enables it again.
    let right_end = (right_end, super::options_bar::grip_enabled(app));
    // A Layer Style page that a drag on the image edits puts its hint in the bar: the Gradient Overlay and Drop Shadow
    // one, or the Satin one. A page change runs no command, so each hint is in the version.
    let compare = crate::canvas::compare_split::view(app);
    let hint = (crate::layer_style::canvas_drag_hint(app), crate::dialogs::canvas_input::drag_hint(app), compare);
    let view = (bar_view(app), new_type_size(app));
    version(app, (view, sessions, shown, brush(app), colours(app), gesture, paths, right_end, app.session.prefs().workspace.narrow_options_bar(), hint))
}

/// The version of the docked Search panel: the query, the row the arrows reached and the commands last run; the rows'
/// labels and enabled states follow what a command changes.
pub(crate) fn search_panel(app: &PhotocraftApp) -> u64 {
    version(app, crate::palette::shown(app))
}

/// The version of the status bar: the readout's values (the active document's, cached by its revision, and the tool's
/// name), its item and the zoom of the active canvas, the status message, the render-path note, and the background
/// redraw's and the job's progress. A command that changes none of them, such as one step of an opacity scrub, runs no
/// status bar. The language its labels are in reaches the slot's view through its place.
pub(crate) fn status_bar(app: &PhotocraftApp) -> u64 {
    let values = MemoKey::of(&super::chrome_ui::status_values(app));
    let item = MemoKey::of(&super::chrome_ui::status_item(&app.ui.chrome, app.session.active().map(|st| st.doc.id)));
    let zoom = crate::canvas::active_view(app).map(|view| view.zoom.to_bits());
    let message = (&app.ui.status, app.ui.status_error);
    let progress = MemoKey::of(&(crate::background_redraw::progress(app), crate::jobs_ui::status_job(app).map(|(_, progress)| progress)));
    let file_size = app.session.active().and_then(|st| app.document_file_size(st));
    settings(app, (values, item, zoom, message, super::chrome_ui::render_path_label(app), progress, file_size))
}

/// The version of the toolbar's footer: the colour chips, the active document's Quick Mask state and the screen mode.
/// A shortcut changed in the keymap reaches the buttons' tooltips through the framework, which tracks the keymap a
/// view reads. The footer's "Add or generate images" flyout greys its entry exactly while File > Place Embedded... is
/// greyed, which the active document and the file service decide (#16880): a document closed or a service released
/// runs no command, so those two inputs are in the version and not only in the footer's own read. So are the Show flags,
/// which the open Customize Toolbar dialog changes without a write to the preferences (#28257).
pub(crate) fn toolbar_footer(app: &PhotocraftApp) -> u64 {
    let quick_mask = super::toolbar::QuickMaskState::of(app);
    let place = (app.session.active().is_some(), app.services.files.is_some(), crate::menus::is_enabled(app, super::toolbar::PLACE_IMAGE));
    // The chips show `chip_colors`, which also follows the document mode and the channel targeted, none of which runs a command.
    let chips = super::toolbar::chip_colors(app).map(|c| c.map(f32::to_bits));
    chrome(app, (colours(app), chips, quick_mask, app.ui.view.screen_mode, place, super::toolbar::shown(app)))
}

/// The version of the toolbar's group view, which the dock keys the toolbar's column by: the rail's slots (in the
/// preferences, which [`chrome`] holds with the tool), the tool each slot remembers, and what the
/// footer shows ([`toolbar_footer`]).
pub(crate) fn toolbar(app: &PhotocraftApp) -> u64 {
    chrome(app, (toolbar_footer(app), serialized(&super::toolbar::remembered(app))))
}

/// The version of the title bar: the title it shows (the active document's name and its unsaved mark), the language
/// its menu titles are in, whether the menus are in the bar (not in the macOS menu bar) and whether the bar takes the
/// menu keys (F10, Alt, Alt+letter), which a dialog or the shortcut recorder holds back: a dialog closed with Escape
/// runs no command, and the bar registers for the keys again only when it runs. An open menu is an overlay, so the
/// view runs for pointer contact, a press or a key while one is shown, but not on every frame. View › Zoom Out changes
/// state at the document's minimum. A closed menu shows only its title, and registers the commands it holds
/// ([`holdings`](crate::menus::holdings)), so while none is open a command that edits the document, a tool switch, a
/// layer click or a new target runs no title bar unless it changes those: the menus' rows follow them when one opens.
/// While a menu is open its rows (enabled states, labels) come from the menu model, which is built only when the bar
/// runs, so everything [`version`] holds joins the version then: a command that arrives with no input at the bar
/// (the control channel, action playback, a finishing job) runs the bar and refreshes the rows.
pub(crate) fn title_bar(app: &PhotocraftApp) -> u64 {
    let (gate, _) = crate::menus::menu_gate(app);
    let keys = (gate.modal, gate.recording_shortcut);
    let rows = craft::ui::menu::bar::is_open(app.ctx()).then(|| version(app, ()));
    settings(
        app,
        (
            super::title_bar::title_text(app),
            crate::i18n::current().code(),
            app.services.native_menu.is_none().then(|| crate::menus::holdings(app)),
            keys,
            (crate::menus::zoom_out_at_minimum(app), crate::menus::zoom_in_at_maximum(app)),
            rows,
            // A menu shown whole, and its reopen after Show All Menu Items (#14333).
            (app.menu_show_all.full.as_deref(), app.menu_show_all.reopen.is_some()),
        ),
    )
}

/// The version of panel `id`'s body. The Navigator shows the active view and the adjustment preview its picture
/// shows, and the picture of a Move drag that is drawn over it, the Layers panel the layer the Move tool's
/// rollover outlines on the canvas, which effects lists and groups are open (view state off the document's revision,
/// the active document's `Tracked` revision, #15709), a pending crop's rows and the background colour they show, the Smart Filter row picked on its own and what it is asked to do in its next
/// pass (open a row for renaming, end the open rename, focus its Name filter, reveal a layer, follow the Move tool's pick) and whether Remove
/// strokes wait, which shuts the panel (#12545), the Info panel the pointer's document pixel, the zoom and the Eyedropper's Sample
/// Size it samples at, the Crop tool's frame size, Gradient drag readings, the Zoom and Hand hint inputs and whether the Type tool has a text edit open;
/// the Clone Source panel the pairing at the last hover point, the
/// Modifier Keys panel the latched keys, which their use releases, the Properties panel the colour its well's open
/// Color Picker previews, the answer that picker left and whether a job holds the active document, the Histogram the adjustment preview it counts and the
/// histograms its worker lands (`histogram_panel::update`, with no command). Brush
/// Settings and Brushes show the brush and its presets; Color, Swatches, Gradients and the Gradient Editor show the
/// colours, and so do Properties (a shape layer's fill and stroke swatches, a gradient fill's Foreground and
/// Background stops, the adjustment editors' swatches) and Character (the colour of new type is the foreground, unless a tool preset set it).
/// The Plugins panel shows the installed plug-ins and what greys them.
/// Character and Paragraph show the type defaults, and they and Properties the values at the caret or selection of the
/// type being edited, which Glyphs inserts at; Character, Properties and Glyphs list the font families
/// ([`families_key`](crate::type_tool::families_key)). Properties also shows whether a transform box is open: its
/// Transform fields only read while one is (#17887), and a box applied or cancelled without a change runs no command.
///
/// Modifier Keys, Brush Settings, Brushes, Color, Swatches, Gradients, Patterns, Styles, Shapes, Tool Presets and
/// Glyphs show no document state beyond what their own keys name (Color the targeted alpha channel, Glyphs the active
/// type layer's font and whether its Free Transform box is open), so a command, a layer click or a target runs none of
/// them, and a tool switch only those that show the tool (Brush Settings' Transfer section, Brushes' size field, Tool
/// Presets' list). Each holds the state of its own that its panel menu, a picker in the options bar or the control
/// channel changes without running the panel. Every other panel shows only what [`version`] holds.
pub(crate) fn panel(app: &PhotocraftApp, id: &str) -> u64 {
    match id {
        // The thumbnail composites the same display document as the canvas, so it follows the previews of `previews`: the
        // dialogs' and panels' (a canvas drag's preview is not in them). The open Free Transform box too: its drag moves
        // the pixels the Navigator draws over its picture (#17186), and a finished Content-Aware Scale preview replaces them.
        // A Move drag's picture, which the canvas shows with the moving layers hidden in the shared texture, is drawn over
        // it at the pointer: its texture and offset are in the version for as long as one is shown, and a drag with none
        // or a plain hover leaves it as it is.
        "navigator" => {
            let content_aware = app.transform_preview.as_ref().and_then(|pv| pv.content_aware.as_ref()).and_then(crate::cas_transform::Live::shown_serial);
            version(app, (view(app), previews(app), serialized(&app.ui.transform), content_aware, crate::move_ui::picture_key(app)))
        }
        "layers" => {
            let filter_pick = app.session.active().and_then(|st| app.smart_filter_picks.get(&st.doc.id).copied());
            let requests = (
                super::panel_docking::renamed_layer(app),
                app.dock_model.layers_name.commit,
                app.find_layers_focus,
                app.pending_reveal.as_ref().map(|(layer, _)| *layer),
                app.move_pick,
                filter_pick,
            );
            // A pending crop's rows, and the background colour its Background row shows (#17661).
            let crop = crate::layer_row_ui::CropRows::of(app).map(|rows| (rows, app.session.tools.background.map(f32::to_bits)));
            // The platform can report a new monitor profile without running an editor command.
            let monitor =
                app.session.active().filter(|st| super::layers_tree::uses_thumbnail_display(&st.doc)).map(|_| app.session.color().monitor().content_hash());
            // The missing-font badges need the scan's result (#18326).
            let fonts = crate::type_tool::families_key();
            // Remove strokes (#12545) and a Type Mask's editing lifetime disable the panel without a command.
            let shut = crate::retouch_ui::bar::strokes_wait(app) || crate::type_tool::mask_editing(app) || crate::canvas::compare_split::on(app);
            // A transform box opens, changes and closes without a document edit; what it holds in the header still
            // changes (#17889, #20038).
            let transform_hold = super::layers::transform_hold(app);
            // The new Pattern Fill layer an open dialog lists follows its values and leaves at Cancel (#25825). A new
            // Solid Color fill's picker lists its layer while it is open (#26629).
            let holds = (transform_hold, crate::pattern_fill_ui::panel_key(app), crate::solid_fill_ui::listed_key(app));
            version(app, (app.canvas_hover_layer, fonts, shown_edits(app).tracked, requests, crop, monitor, shut, holds, refusals(app)))
        }
        "info" => {
            let crop = crate::crop_ui::info_size(app).map(|size| size.map(f64::to_bits));
            // The Move tool's layer box ends without moving the pointer or editing the document (#28548).
            let layer_box = crate::move_box::size(app).map(|size| size.map(f64::to_bits));
            let pointer = app.hover_doc.map(|at| at.map(f64::to_bits));
            let sample = (app.current_zoom().to_bits(), app.ui.tool_options.eyedropper.size.pixels());
            let drag = &app.canvas_tools.gradient;
            // A drag can stop supplying readings without moving the pointer or editing the document.
            let gradient = (app.ui.tool == Tool::Gradient && drag.started).then(|| {
                (drag.from.map(|from| from.map(f32::to_bits)), drag.to.map(f32::to_bits), drag.redraw.is_some(), app.ui.tool_options.gradient_classic)
            });
            // The Zoom and Hand tools' hints read the options bar's direction and a drag's end (#17963), and the Hand's
            // whether the canvas has turned it off and whether a button is pressed in this frame; the Type tool's
            // whether a text edit is open (#17908). Only the Type tool's hint shows the edit, so the key is
            // Type-tool scoped: a text edit opened by another tool (Vertical Type, a Type Mask session, the Move
            // tool's double-click, the paragraph dialog) leaves the Info body alone.
            let hints = (
                super::info::zoom_hint_inputs(app),
                app.ui.tool == Tool::Type && app.ui.text_edit.is_some(),
                super::info::tool_color_picker_open(app),
                super::info::rotate_view_hint_blocked_by_canvas_tool(app),
                // An open transform box has its own hint, which follows its drag (#25382), and the tool's hint returns
                // on cancel, even if the pointer and document revision have not changed (#25469).
                super::info::open_transform_hint(app),
                // The Perspective Crop quad is drawn, reshaped and dropped without a command (#27203).
                crate::perspective_crop_ui::info_hint(app),
                crate::perspective_crop_ui::info_values(app).map(|values| (values.angle.to_bits(), values.size.map(|size| size.map(f64::to_bits)))),
                // The colour cells empty at an Eyedropper press and fill at its release, without a move (#27175).
                super::info::eyedropper_samples(app),
            );
            // A drag that carries a colour sampler moves its row without a document edit.
            let samplers: Vec<_> = crate::analysis::canvas::live_samplers(app).iter().flatten().map(|v| v.to_bits()).collect();
            version(app, (pointer, sample, crop, layer_box, gradient, (app.ui.analysis.hide_color_samplers, samplers), hints))
        }
        "cloneSource" => version(app, app.ui.presets_ui.clone_cursor.map(|(document, at)| (document, at.map(f64::to_bits)))),
        "modifierKeys" => settings(app, app.ui.shell.latched),
        // The agent's answers stream in without a command.
        crate::agent_panel::PANEL => settings(app, crate::agent_panel::version(app, app.ctx())),
        // A job on the active document greys the commands it would conflict with, and Quick Actions lists only the
        // enabled ones; the job starts and ends without a command.
        "properties" => version(
            app,
            (
                crate::color_picker_ui::window_picker_state(app, PickWindow::Properties),
                colours(app),
                text_target(app),
                crate::type_tool::families_key(),
                app.session.active_job().is_some(),
                // Its Transform fields only read while a transform box is open (#17887). The flip buttons also
                // grey while several colour channels are targeted.
                (app.ui.transform.is_some(), crate::canvas::multiple_color_target(app)),
                // A changed box greys the menu's closing rows (#25389), and the Mask tab of a new Invert or Posterize
                // layer adds its vector-mask entries.
                (super::properties::masks_flyout::close_held(app), super::properties::masks_flyout::lists_vector_mask(app)),
                // Over several layers they follow the box, also while it is dragged (#19064).
                app.ui.transform.as_ref().filter(|t| !t.layers.is_empty()).and_then(|_| crate::transform_tool::bar_key(app)),
                // The Transform fields show a changed Free Transform box's bounds: a type layer's, greyed (#20037), and
                // a pixel layer's or smart object's as it is dragged (#17888). The flip buttons read pixel and mask
                // bounds, which can change on a scratch read failure or recovery without a document revision. A smart
                // object's Reset Transform button greys with its command, also while Remove strokes wait or the compare
                // mode is on (#31366).
                (crate::layer_props_ui::changed_box_key(app), crate::scratch_reads::generation(), crate::layer_props_ui::reset_transform_key(app)),
                // A unit picked from a Transform field's menu runs no command (#25388).
                app.ui.properties_field_units,
                // The Character size of several type layers follows their changed box (#25390, #26497), and the header
                // the new Pattern Fill layer an open dialog lists (#25825).
                (crate::type_tool::box_size_key(app), crate::pattern_fill_ui::panel_key(app)),
                (
                    // Its type values follow the pending style of the Character Style Options dialog (#28051).
                    crate::type_panels_ui::color_picker::pending_key(app),
                    // Its Align To drop-down shows the Move tool's option, which the options bar's Align To also sets.
                    app.ui.tool_options.move_align_to_canvas,
                ),
            ),
        ),
        // Brush Settings' Transfer section follows the tool, its pages the Eraser's Mode and whether the document is in
        // Bitmap mode, and its Texture section picks from the library's patterns. Its stroke strip is drawn anew when a
        // pen appears (#27465).
        "brushSettings" => {
            let eraser_mode = app.ui.tool_options.eraser_mode.as_str();
            let bitmap = super::brush_panel::bitmap_document(app);
            let patterns = super::preset_browser::pattern_picker_key(app);
            settings(app, (brush(app), app.ui.tool, eraser_mode, bitmap, app.ui.brush_section, patterns, app.stylus.pen_seen()))
        }
        "brushes" => {
            let tool = (crate::paint_mouse::has_brush_picker(app.ui.tool), crate::paint_mouse::has_brush_preset(app));
            settings(app, (brush(app), tool, app.ui.brushes_panel.revision()))
        }
        // Its buttons grey with their commands.
        "adjustments" => version(app, refusals(app)),
        // Its rows are the installed plug-ins, which grey with their command.
        super::plugins_panel::PANEL => version(app, (photocraft_plugins::registry::revision(), refusals(app))),
        // A type style's size shows in the type unit, which a document's resolution can change.
        super::libraries_panel::PANEL => version(app, super::libraries_panel::panel_key(app)),
        "histogram" => version(app, (adjustment_preview(app), histograms(app))),
        "character" => version(
            app,
            (colours(app), type_defaults(app), new_type_size(app), text_target(app), crate::type_tool::families_key(), crate::type_tool::box_size_key(app)),
        ),
        "paragraph" => version(app, (type_defaults(app), text_target(app))),
        "glyphs" => settings(app, (text_target(app), crate::type_tool::families_key(), super::type_panels_ui::glyphs::panel_key(app))),
        "color" => settings(app, (colours(app), super::color::panel_key(app))),
        "swatches" => settings(app, (colours(app), super::swatches_ui::panel_key(app))),
        "gradients" => settings(app, (colours(app), super::preset_browser::panel_key(app, id))),
        "patterns" | "styles" | "shapes" => settings(app, super::preset_browser::panel_key(app, id)),
        // The panel menu lists the saved sets, which follow the files on disk without a command (#28404). Asked for in
        // every pass that shows the panel, they also keep the frame scheduled in which they are read again.
        "toolPresets" => settings(app, (super::preset_browser::panel_key(app, id), super::preset_panels::tool_preset_sets::listed(app))),
        // With a gradient fill layer selected, the editor shows that layer's Properties.
        "gradientEditor" => version(app, colours(app)),
        // Clicking a note on the canvas selects it without a command, and so does switching documents (#31271).
        "notes" => version(app, (app.session.active_generation(), crate::analysis::selected_note(app))),
        _ => version(app, ()),
    }
}

/// What greys the new-adjustment commands (the Adjustments panel's buttons, the Layers panel's menu) and the plug-ins of the Plugins panel, and can start or
/// end without a command or a document edit: an open transform box, a pending crop, a job on the active document, Remove strokes
/// waiting for their answer (#33029).
/// Which job: the reason names it, and a failed queued place starts the next one in the same frame.
fn refusals(app: &PhotocraftApp) -> (bool, bool, Option<JobId>, bool) {
    (app.ui.transform.is_some(), crate::crop_ui::pending(app), app.session.active_job().map(|job| job.id), crate::retouch_ui::bar::strokes_wait(app))
}

/// The version of a panel in the dock whose body does not show: its title, in the UI language, and its icon.
pub(crate) fn hidden_panel(app: &PhotocraftApp) -> u64 {
    settings(app, crate::i18n::current().code())
}

/// Whether running command `id` leaves every settling region's version as it is: a view command (zoom, fit, print size,
/// rotate) changes only the canvas view, which every region that shows it holds in its version (the Navigator, the Info
/// panel and the options bar through [`view`] and [`bar_view`], the status bar in its own props), so it need not count as a command run
/// and run every panel body in the next frame (#15493). While an action is recorded it counts: the Actions panel lists
/// the step it records.
pub(crate) fn changes_only_the_view(app: &PhotocraftApp, id: &str) -> bool {
    crate::shortcut_dispatch::is_view_command(id) && app.session.recording.target.is_none()
}

/// What every slot that shows the document may show, joined with `extra`: the commands run (any of them may change
/// anything), the active document, its revision, its active layers and which part of them is targeted (the layer mask,
/// the vector mask, a filter mask, the selected path; the Layers, Channels, Paths and Properties panels and the canvas
/// set it without a command), the tool and the preferences (Preferences' Apply and OK and other writers change them
/// through the engine or `prefs.edit`, not as a counted command: units, the language, toolbar slots).
fn version(app: &PhotocraftApp, extra: impl Hash) -> u64 {
    version_at(app, shown_edits(app), extra)
}

/// [`version`] with the document at `edits`.
fn version_at(app: &PhotocraftApp, edits: Edits, extra: impl Hash) -> u64 {
    chrome(app, (edits.commands, edits.revision, extra))
}

/// Seconds the panels keep their picture after a brush stroke, so that they don't run while the next one begins.
const STROKE_REST: f64 = 0.3;
/// Seconds after which they show the strokes even if more keep coming.
const LONGEST_WAIT: f64 = 1.0;

/// What moves with every edit: the commands run, the active document's revision and its `Tracked` one.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Edits {
    commands: u64,
    revision: Option<u64>,
    tracked: Option<u64>,
}

/// Brush strokes the panels don't show yet: they show `shown` while the app is at `now`, so any other edit ends the
/// wait. Times are egui's.
#[derive(Clone, Copy)]
pub(crate) struct WaitingEdit {
    shown: Edits,
    now: Edits,
    rested: f64,
    end: f64,
}

fn edits(app: &PhotocraftApp) -> Edits {
    Edits {
        commands: app.commands_run,
        revision: app.session.active().map(|st| st.revision),
        tracked: app.session.active_tracked().map(|st| st.revision().count),
    }
}

/// [`edits`] as the bars and panels show them: without the last strokes while those wait.
fn shown_edits(app: &PhotocraftApp) -> Edits {
    let now = edits(app);
    let time = app.ctx().input(|i| i.time);
    let Some(wait) = app.waiting_edit.filter(|w| w.now == now && time < w.end) else { return now };
    if time >= wait.rested && app.live_stroke.is_none() {
        return now;
    }
    let until = if time < wait.rested { wait.rested.min(wait.end) } else { wait.end };
    app.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until - time));
    wait.shown
}

/// A stroke begins. Once the brush rested the panels show the last strokes and the wait is over: kept, it would bring
/// their older picture back for this stroke and run them in its first frame.
pub(crate) fn stroke_begins(app: &mut PhotocraftApp) {
    let time = app.ctx().input(|i| i.time);
    app.waiting_edit = app.waiting_edit.filter(|w| time < w.rested);
}

/// Ends `stroke` as [`strokes::finish`](crate::canvas::strokes::finish) does. The panels show a live-drawn stroke only
/// once the brush rests ([`STROKE_REST`]): running them all in the frame after it delays the next stroke's first paint
/// on a slow machine. Automation reads the panels right after its strokes, so those don't wait.
pub(crate) fn finish_stroke(app: &mut PhotocraftApp, stroke: crate::canvas::paint_tool::PaintStroke) {
    let waits = app.live_stroke.is_some() && !app.automation_input;
    let before = edits(app);
    let time = app.ctx().input(|i| i.time);
    let (shown, end) = app.waiting_edit.filter(|w| w.now == before && time < w.end).map_or((before, time + LONGEST_WAIT), |w| (w.shown, w.end));
    crate::canvas::strokes::finish(app, stroke);
    app.waiting_edit = waits.then(|| WaitingEdit { shown, now: edits(app), rested: time + STROKE_REST, end });
}

/// What [`version`] holds less the commands run and the active document's revision, joined with `extra`: the version of
/// a region that shows nothing a command changes in the document but may show the tool, the active layer or a target
/// (the toolbar and its footer: the chips draw in grey on a targeted layer mask), so it replays while commands edit the
/// document, such as one per step of an opacity scrub.
fn chrome(app: &PhotocraftApp, extra: impl Hash) -> u64 {
    let targets = (app.ui.mask_target, app.ui.vector_mask_target, app.ui.filter_mask_target, &app.ui.selected_path);
    settings(app, (app.session.active_layer_changes(), targets, app.ui.tool, extra))
}

/// The preferences and which document is active, joined with `extra`: the version of a region that shows neither the
/// tool, the active layer, the targets nor what a command changes in the document (the title bar with its menus
/// closed, the status bar, a hidden panel, the panels that show a library), so it replays through a tool switch, a
/// layer click and an opacity scrub. `extra` holds what the region shows of those, if anything.
fn settings(app: &PhotocraftApp, extra: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    app.session.prefs.settings_rev().hash(&mut hasher);
    app.session.active_generation().hash(&mut hasher);
    extra.hash(&mut hasher);
    hasher.finish()
}

/// A hash of `value` through its serialized form, which holds every stored field: for app state whose type has no
/// `Hash` (floats, framework types).
pub(crate) fn serialized(value: &impl serde::Serialize) -> u64 {
    struct HashWriter<'a>(&'a mut std::collections::hash_map::DefaultHasher);
    impl std::io::Write for HashWriter<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.write(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // Writing to a hasher cannot fail, and the state it hashes serializes (it is saved).
    let _ = serde_json::to_writer(HashWriter(&mut hasher), value);
    hasher.finish()
}

/// The brush and its presets, for the options bar: their revisions move with every change of either.
fn brush(app: &PhotocraftApp) -> (u64, u64) {
    (app.session.tools.brush_rev, app.session.tools.presets_rev)
}

/// The Type tool's defaults for new type, for the panels that show them with no type target: an edit in one of them
/// with nothing targeted changes the defaults and runs no command.
fn type_defaults(app: &PhotocraftApp) -> impl Hash + '_ {
    let o = &app.ui.tool_options;
    let color = crate::type_tool::new_type_color(app, o).map(f32::to_bits);
    (&o.type_font, &o.type_style, o.type_size.to_bits(), &o.type_aa, &o.type_align, &o.type_direction, &o.type_style_defaults, color)
}

/// The Type tool's computed size for new type, which the options bar and the Character panel show in place of the
/// stored size. It follows the view's zoom, and a view command is no counted command.
fn new_type_size(app: &PhotocraftApp) -> Option<u32> {
    crate::type_tool::new_type_size(app).map(f32::to_bits)
}

/// The adjustment preview the Histogram counts while it shows: an adjustment layer's Properties drag (its proposed
/// values) or an Image › Adjustments dialog's preview. Both change on every move with no command until the release.
fn adjustment_preview(app: &PhotocraftApp) -> impl Hash + '_ {
    (app.live_adjust.as_ref(), crate::adjust_preview::shown_key(app))
}

/// The histograms the Histogram panel shows, by when each landed: a worker lands one with no command or revision.
fn histograms(app: &PhotocraftApp) -> [Option<u64>; 2] {
    [app.doc_hist.as_ref().map(|h| h.at.to_bits()), app.doc_hist_preview.as_ref().map(|h| h.at.to_bits())]
}

/// The caret and selection of the type being edited: the type members show the values there, and a click, a drag or an
/// arrow key on the canvas moves them without a command.
/// A type tool preset in force takes the values over from the selected type (#31404).
/// The style waiting at a bare caret for the next letters is what the caret shows (#34075), and sets no revision.
fn text_target(app: &PhotocraftApp) -> impl Hash + '_ {
    let edit = app.ui.text_edit.as_ref().map(|edit| (edit.layer, edit.document, edit.caret, edit.anchor));
    (edit, crate::type_tool::chosen_preset::in_force(app), serialized(&app.ui.type_insertion_style))
}

/// The foreground and background colours, for the bars and panels that show them.
fn colours(app: &PhotocraftApp) -> [u32; 8] {
    let tools = &app.session.tools;
    let mut bits = [0; 8];
    for (bit, channel) in bits.iter_mut().zip(tools.foreground.iter().chain(&tools.background)) {
        *bit = channel.to_bits();
    }
    bits
}

/// The previews the canvas shows in place of the document (a dialog's, a panel's or a list's), which no input to the
/// canvas changes: in the canvas version and the Navigator's, whose thumbnail composites the same display document.
fn previews(app: &PhotocraftApp) -> u64 {
    let shown = (
        (
            crate::transform_tool::preview_ready(app),
            crate::transform_tool::preview_texels(app),
            crate::transform_tool::vacated_colour(app),
            crate::transform_tool::live_mask_key(app),
        ),
        adjustment_preview(app),
        crate::adjustment_bottom_row::canvas_key(app),
        crate::canvas::filter_preview::canvas_key(app),
        crate::levels_clipping::canvas_key(app),
        crate::color_range_ui::canvas_key(app),
        crate::prefs_ui::overlay_preview_key(app),
        crate::filter_dialog::convert_profile_previewing(app),
        crate::blend_preview::canvas_key(app),
        // Previews that no input reaches the canvas for: a dialog's guides, a panel's gradient stop drag, a layer drag
        // over the Layers panel and a Content-Aware Move box's result.
        (
            crate::new_guide_ui::canvas_key(app),
            crate::guide_layout_ui::canvas_key(app),
            crate::gradient_ui::canvas_key(app),
            crate::layers_panel_ui::reorder_canvas_key(app),
            crate::cam_preview::canvas_key(app),
            crate::canvas::compare_split::canvas_key(app),
        ),
    );
    let followed = (
        crate::layer_style::canvas_key(app),
        crate::solid_fill_ui::canvas_key(app),
        crate::shape_fill_ui::canvas_key(app),
        crate::color_picker_preview::canvas_key(app),
        crate::type_panels_ui::color_picker::canvas_key(app),
        crate::pattern_fill_ui::canvas_key(app),
        crate::type_font_preview::canvas_key(app),
    );
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (shown, followed).hash(&mut hasher);
    hasher.finish()
}

/// The part of the active document's view the options bar shows: the Zoom tool's bar the zoom, the Rotate View tool's
/// the rotation, every other tool's none (the Hand tool's bar has no view field).
fn bar_view(app: &PhotocraftApp) -> Option<u64> {
    let view = crate::canvas::active_view(app)?;
    match app.ui.tool {
        Tool::Zoom => Some(view.zoom.to_bits()),
        Tool::RotateView => Some(view.rotation.to_bits()),
        _ => None,
    }
}

/// The active document's view as the canvas showed it: its zoom, centre and turn.
fn view(app: &PhotocraftApp) -> Option<[u64; 5]> {
    crate::canvas::active_view(app)
        .map(|view| [view.zoom.to_bits(), view.center.x.to_bits(), view.center.y.to_bits(), view.rotation.to_bits(), u64::from(view.flip_x)])
}

/// The document area's props: the app it reads, which [`canvas`] stands for.
#[derive(MemoProps)]
struct CanvasSlot<'a> {
    version: u64,
    #[memo_props(covered_by = "version", reason = "the canvas version holds everything the document area shows of the app")]
    app: &'a mut PhotocraftApp,
    #[memo_props(covered_by = "version", reason = "the document area's one drawing function, the same in every pass")]
    show: fn(&mut PhotocraftApp, &mut egui::Ui),
}

/// The document area's tabs and documents in `ui`, replaying while [`canvas`] holds. `show` draws them; the per-pass
/// work around them runs before, outside the view (`canvas::document_area`).
pub(crate) fn show_canvas(app: &mut PhotocraftApp, ui: &mut egui::Ui, show: fn(&mut PhotocraftApp, &mut egui::Ui)) {
    let version = canvas(app);
    let _ = MemoView::new("photocraft.canvas", CanvasSlot { version, app, show }, |slot: &mut CanvasSlot<'_>, ui: &mut egui::Ui| (slot.show)(slot.app, ui))
        .show(ui);
}

/// The dock's document group holds the version of the single status bar, which shows only where no panes do. In the
/// n-up and Tile layouts the panes' bars are inside the memoized tabs and canvas, so their version is part of
/// [`canvas`] instead.
pub(crate) fn canvas_dock(app: &PhotocraftApp) -> u64 {
    let status = (super::status_bar::shown(app) && !crate::canvas::document_area::panes_show(app)).then(|| status_bar(app));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (canvas(app), status).hash(&mut hasher);
    hasher.finish()
}

/// Hash a borrowed projection with the same length-prefixed item sequence as a `Vec`.
struct ProjectedSequence<I> {
    len: usize,
    items: I,
}

impl<I, T> Hash for ProjectedSequence<I>
where
    I: Clone + Iterator<Item = T>,
    T: Hash,
{
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len.hash(state);
        for item in self.items.clone() {
            item.hash(state);
        }
    }
}

/// The version of the tabs and document canvas, which keys their view and contributes to the dock group's version.
/// It holds what the tabs and every shown canvas draw that can change while no input reaches the area and its run
/// asked for no pass: what every slot holds ([`version`]); each document's revision and unsaved mark (the tabs, the
/// arranged panes); each view as stored, with the view commands queued for its next pass and its requested zoom motion (an ease or a direct jump); the
/// document windows, the arrangement and its dividers, and the status item the arranged panes' status bars show; the View menu's options and the panels shown (the scroll bars
/// go with the screen mode); the tool options and the on-canvas state of the tools (a transform box, a crop frame and whether its crop is pending, a pen draft, the
/// type caret, a picked guide, the samplers, slices, frames and artboards), whose drags and keys change them without a
/// command; the canvas menu and where the Brush Preset picker is open; whether a dialog is open (it holds back the tools and the task bars); the Layers panel's hovered layer, which the Move tool outlines; the previews a dialog or a panel drag shows
/// on the canvas (an adjustment's live values or its held previous state, a filter's or Levels' preview, Color Range's mask, the blend mode
/// the Layers panel's list previews); the previews that follow a dialog's fields or a list's hover (Layer Style's
/// effects, the Color Picker's colour on a fill, a shape, a text style or the type, Pattern Fill's options, a font
/// hovered in the type bar); the opening files
/// and their progress; the Batch input shown in place of the documents; the display the window is on; and the blocks a background redraw has landed
/// (`background_redraw::poll`). A run that waits for work of its own (a preview worker, a tile stream) asks for its
/// next pass through the framework, which runs the view then.
pub(crate) fn canvas(app: &PhotocraftApp) -> u64 {
    let ui = &app.ui;
    let session_documents = app.session.documents();
    let documents = ProjectedSequence { len: session_documents.len(), items: session_documents.iter().map(|st| (st.doc.id.0, st.revision, st.is_dirty())) };
    let extra_views = ui.extra_views.iter();
    let view_count = ui.views.len() + extra_views.len();
    let views = ProjectedSequence { len: view_count, items: ui.views.iter().chain(extra_views.map(|(_, view)| view)).map(view_key) };
    let windows = serialized(&(&ui.view, &ui.panels, &ui.windows, &ui.document_windows, &ui.split_at, &ui.extra_views));
    let tools = serialized(&(
        &ui.brush_tool,
        &ui.cam_transform,
        &ui.transform,
        &ui.symmetry_transform,
        &ui.layer_picker,
        (&ui.clone_source, &ui.clone_offset, &ui.pattern_stamp_phase),
        (&ui.canvas_tool_menu, &ui.brush_picker),
        (&ui.selected_guide, crate::vector_ui::shape_path_unselected(app)),
        &ui.direct_selection,
        (&ui.hidden_work_path, ui.put_away_work.as_ref().map(|(doc, _)| doc.0), ui.put_away_shape.as_ref().map(|(doc, layer, _, _)| (doc.0, *layer))),
        (&ui.analysis, ui.analysis.hide_color_samplers, ui.analysis.samplers_over_extras.len(), &ui.slices, &ui.frame_tool, &ui.artboard_tool),
        // The selected note decides what Delete does on the canvas, and its map is not in `ui.analysis`'s serial form.
        crate::analysis::selected_note(app),
    ));
    let sessions = (
        crate::transform_tool::bar_key(app),
        crate::puppet_ui::bar_key(app),
        crate::perspective_ui::bar_key(app),
        crate::crop_ui::bar::bar_key(app),
        // The options bar asks for the key focus with nothing else changed, and only a run of the canvas takes it (#27757).
        ui.transform.as_ref().is_some_and(|t| t.canvas_focus_pending) || app.canvas_tools.crop.canvas_focus_pending,
    );
    let crop = app.canvas_tools.crop.tool.frame().map(|frame| [frame.rect.x0, frame.rect.y0, frame.rect.x1, frame.rect.y1, frame.angle].map(f64::to_bits));
    let task_bars = (
        crate::transform_task_bar::eligible(app),
        crate::crop_task_bar::eligible(app),
        crate::crop_ui::pending(app),
        app.canvas_tools.crop.tool.straighten_armed(),
    );
    // A Zoom tool held by its key zooms in whatever its direction; a tap's release ends that and changes no tool.
    let zoom_held = crate::spring_tools::holds(app, Tool::Zoom);
    // The words Ignore All took change which words the type edit underlines.
    let editing = (
        text_target(app),
        ui.pen.as_ref().map(|p| p.draft.knots.len()),
        crate::canvas::tools::in_gesture(app),
        crop,
        task_bars,
        zoom_held,
        crate::type_tool::ignored_words(app),
        crate::direct_select::work_anchors_hidden(app),
    );
    let opening = crate::jobs_ui::open_tabs(app);
    let opening = ProjectedSequence { len: opening.len(), items: opening.iter().map(|(job, _, fraction)| (*job, (*fraction).map(f32::to_bits))) };
    let display = crate::monitor_status::view_display(app, app.ctx());
    // The open Brush Preset picker lists the presets and shows the brush.
    let picker = ui.brush_picker.map(|_| brush(app));
    // The canvas hosts this transient picker inside its cached view. Keep the live popup's
    // accessibility and keyboard input in the running pass, rather than replaying its old overlay.
    let shape_picker_frame = super::preset_browser::shape_popover_at(app).map(|_| app.ctx().cumulative_frame_nr());
    let gpu = app.gpu.as_ref().map(|gpu| gpu.canvas_budget());
    // The arranged panes' status bars show their documents' own items (#27867): every shown document's counts.
    let status_item = MemoKey::of(&app.session.documents().iter().map(|st| super::chrome_ui::status_item(&ui.chrome, Some(st.doc.id))).collect::<Vec<_>>());
    // One of those bars also shows the status message and the running jobs, as the window's single bar does.
    let pane_status = (super::status_bar::shown(app) && crate::canvas::document_area::panes_show(app)).then(|| status_bar(app));
    // The canvas shows a stroke at once, so its version never waits with the panels' (`finish_stroke`).
    version_at(
        app,
        edits(app),
        (
            documents,
            views,
            (windows, ui.tool_options.revision(), tools, picker, shape_picker_frame, app.session.prefs().artboard_names_hidden, status_item, pane_status),
            sessions,
            editing,
            previews(app),
            (app.hover_layer, app.dialog_open(), app.jobs.focus, opening, crate::jobs_ui::batch_preview_key(app), display, gpu, app.redraw_landed),
        ),
    )
}

/// A view as its canvas shows it next: the camera, the document size it last showed, how many view commands wait for
/// its next pass (only that pass drains them) and its requested zoom motion.
fn view_key(view: &crate::state::View) -> impl Hash + '_ {
    let bits = |[x, y]: [f32; 2]| [x.to_bits(), y.to_bits()];
    (
        [view.zoom.to_bits(), view.rotation.to_bits(), u32::from(view.flip_horizontal)],
        bits(view.center),
        view.doc_size,
        view.pending.len(),
        (view.zoom_animating, view.zoom_jumping),
        view.zoom_anchor.map(|(doc, screen)| (doc.map(f64::to_bits), bits(screen))),
        view.zoom_from.map(|(zoom, center)| (zoom.to_bits(), bits(center))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Layers and Glyphs versions hold the font families ([`crate::type_tool::families_key`]), which move when the
    /// system font scan ends (a plain `cargo test` starts it in any test that reaches the shared engine) and when other
    /// tests serve families. Waits for the scan, then holds off the tests that add families while a test compares versions.
    fn steady_fonts() -> std::sync::RwLockReadGuard<'static, ()> {
        let _ = photocraft_text::shared();
        crate::served_fonts::steady_catalog()
    }

    fn hash_default<T: Hash>(value: &T) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn projected_canvas_sequences_preserve_vec_hash_framing_and_order() {
        let documents = vec![(1_u64, 2_u64, false), (3, 4, true)];
        let projected_documents = ProjectedSequence { len: documents.len(), items: documents.iter().map(|(id, revision, dirty)| (*id, *revision, *dirty)) };

        // This is the production view shape: Chain is Clone + Iterator, but not
        // ExactSizeIterator. Its length is the sum of these two source Vecs.
        let docked_views = [10_u64, 20];
        let extra_views = [30_u64];
        let views: Vec<_> = docked_views.iter().chain(extra_views.iter()).map(|view| (*view, view.wrapping_add(1))).collect();
        let projected_views = ProjectedSequence {
            len: docked_views.len().checked_add(extra_views.len()).unwrap(),
            items: docked_views.iter().chain(extra_views.iter()).map(|view| (*view, view.wrapping_add(1))),
        };

        // open_tabs returns owned Copy JobIds; projecting by value retains the
        // original item type while avoiding the projected Vec allocation.
        #[derive(Clone, Copy, Hash)]
        struct TestJobId(u64);

        let opening_source = [(TestJobId(40), String::from("label"), Some(0.25_f32))];
        let opening: Vec<_> = opening_source.iter().map(|(job, _, fraction)| (*job, (*fraction).map(f32::to_bits))).collect();
        let projected_opening =
            ProjectedSequence { len: opening_source.len(), items: opening_source.iter().map(|(job, _, fraction)| (*job, (*fraction).map(f32::to_bits))) };

        let document_hash = hash_default(&documents);
        let view_hash = hash_default(&views);
        let opening_hash = hash_default(&opening);
        assert_eq!(document_hash, hash_default(&projected_documents));
        assert_eq!(view_hash, hash_default(&projected_views));
        assert_eq!(opening_hash, hash_default(&projected_opening));
        assert_eq!(
            hash_default(&(documents.clone(), views.clone(), opening.clone(), 50_u64)),
            hash_default(&(projected_documents, projected_views, projected_opening, 50_u64)),
        );
    }

    /// The brush, the colours, the type defaults, the tool options, the type caret, the Move tool's rollover, an
    /// adjustment's live preview and the status message move the versions of the bars and panels that show them and of no other, so a drag that
    /// edits one leaves the rest replaying; a version that missed one would replay a stale bar or panel.
    #[test]
    fn what_a_region_shows_moves_only_its_version() {
        let _catalog = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let regions = |app: &PhotocraftApp| -> Vec<(&'static str, u64)> {
            let mut all: Vec<(&'static str, u64)> = [
                "layers",
                "history",
                "navigator",
                "info",
                "histogram",
                "properties",
                "character",
                "paragraph",
                "glyphs",
                "brushSettings",
                "brushes",
                "color",
                "swatches",
                "gradients",
                "gradientEditor",
            ]
            .into_iter()
            .map(|id| (id, panel(app, id)))
            .collect();
            all.extend([("optionsBar", options_bar(app)), ("titleBar", title_bar(app)), ("statusBar", status_bar(app))]);
            all
        };
        let moved = |app: &mut PhotocraftApp, change: &dyn Fn(&mut PhotocraftApp)| -> Vec<&'static str> {
            let before = regions(app);
            change(app);
            regions(app).into_iter().zip(before).filter(|((_, now), (_, was))| now != was).map(|((id, _), _)| id).collect()
        };
        assert_eq!(regions(&app), regions(&app), "the same state settles");
        let brush = moved(&mut app, &|app| {
            app.session.tools.brush.size += 1.0;
            app.session.tools.brush_changed();
        });
        assert_eq!(brush, ["brushSettings", "brushes", "optionsBar"], "the brush");
        assert_eq!(moved(&mut app, &|app| app.session.tools.presets_rev += 1), ["brushSettings", "brushes", "optionsBar"], "the brush presets");
        let colours = moved(&mut app, &|app| app.session.tools.background[2] = 0.5);
        assert_eq!(colours, ["properties", "character", "color", "swatches", "gradients", "gradientEditor", "optionsBar"], "the colours");
        assert_eq!(moved(&mut app, &|app| app.ui.tool_options.type_size += 1.0), ["character", "paragraph", "optionsBar"], "the type defaults");
        let align_to = moved(&mut app, &|app| app.ui.tool_options.move_align_to_canvas = true);
        assert_eq!(align_to, ["properties", "optionsBar"], "Align To, which Properties shows too");
        app.ui.tool = Tool::Crop;
        let ratio = moved(&mut app, &|app| app.ui.tool_options.crop.ratio = craft::draw::ui::crop::CROP_RATIOS[1]);
        assert_eq!(ratio, ["optionsBar"], "a crop ratio picked in the task bar");
        assert_eq!(moved(&mut app, &|app| crate::crop_ui::toggle_straighten(app)), ["optionsBar"], "Straighten pressed in the task bar");
        assert_eq!(moved(&mut app, &|app| app.ui.tool_options.fill_opacity = 50.0), ["optionsBar"], "a tool option a key sets");
        let sample = moved(&mut app, &|app| app.ui.tool_options.eyedropper.size = craft::color_ui::ui::SampleSize::Avg5);
        assert_eq!(sample, ["info", "optionsBar"], "the Sample Size the canvas menu picks");
        app.ui.tool = Tool::Eraser;
        let mode = moved(&mut app, &|app| crate::canvas::strokes::set_eraser_mode(app, "block"));
        assert_eq!(mode, ["brushSettings", "brushes", "optionsBar"], "the Eraser's Mode, which greys Brush Settings pages and New Brush Preset");
        app.ui.tool = Tool::Type;
        let edit = |caret| crate::state::TextEdit {
            layer: 1,
            document: None,
            caret,
            anchor: 0,
            session: String::new(),
            created: false,
            mask: false,
            mask_start_mode: None,
        };
        app.ui.text_edit = Some(edit(0));
        let caret = moved(&mut app, &|app| app.ui.text_edit = Some(edit(2)));
        assert_eq!(caret, ["properties", "character", "paragraph", "glyphs", "optionsBar"], "the caret moved in the type being edited");
        assert_eq!(moved(&mut app, &|app| app.canvas_hover_layer = Some(photocraft_doc::LayerId(1))), ["layers"], "the Move tool's rollover on the canvas");
        let preview = moved(&mut app, &|app| app.live_adjust = Some((photocraft_doc::LayerId(1), serde_json::json!({"brightness": 10}))));
        assert_eq!(preview, ["navigator", "histogram"], "an adjustment layer's live preview");
        let landed = moved(&mut app, &|app| {
            let key = crate::histogram_panel::HistKey { doc: photocraft_doc::DocId(1), revision: 0, source: 0, preview: 0, max_level: 0 };
            app.doc_hist = Some(crate::histogram_panel::PanelHist { key, at: 30.0, hist: Default::default() });
        });
        assert_eq!(landed, ["histogram"], "a histogram the worker landed");
        assert_eq!(moved(&mut app, &|app| app.ui.status = "Saved".into()), ["statusBar"], "a status message");
    }

    /// #34075: a size entered at a bare caret waits there for the next letters and runs no command, so the revision
    /// holds. Properties and the Character panel show it at the caret, so it moves their versions.
    #[test]
    fn a_size_waiting_at_a_caret_moves_the_properties_and_character_versions() {
        let _catalog = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", serde_json::json!({"width": 600, "height": 400})).unwrap();
        let layer = app.run("type.create", serde_json::json!({"x": 100, "y": 100, "text": "Alpha", "size": 50})).unwrap()["layer"].as_u64().unwrap();
        app.ui.tool = Tool::Type;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            document: None,
            caret: 2,
            anchor: 2,
            session: "s".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
        });
        let (properties, character) = (panel(&app, "properties"), panel(&app, "character"));
        let (document, revision) = {
            let st = app.session.active().unwrap();
            (st.doc.id.0, st.revision)
        };
        let shown = crate::type_tool::styles_at(&app).unwrap().0.size_pt;
        app.ui.type_insertion_style = Some(crate::state::TypeInsertionStyle {
            document,
            layer,
            session: "s".into(),
            revision,
            caret: 2,
            style: photocraft_doc::text::CharStyle { size_pt: 30.0, ..Default::default() },
            show_run_font: false,
            size_explicit: true,
            baseline_shift_explicit: false,
            toggles: Default::default(),
        });
        assert_eq!(app.session.active().unwrap().revision, revision, "no command ran");
        assert_eq!(shown, 50.0, "the caret showed the layer's size");
        assert_eq!(crate::type_tool::styles_at(&app).unwrap().0.size_pt, 30.0, "the waiting size is in effect at the caret");
        assert_ne!(panel(&app, "properties"), properties, "Properties shows the waiting size");
        assert_ne!(panel(&app, "character"), character, "the Character panel shows the waiting size");
    }

    /// #26497: a Free Transform box over several type layers changed without a command (a skew typed into the options
    /// bar, a handle drag) changes the size the Character panel shows, so it moves that panel's version as it moves
    /// Properties'.
    #[test]
    fn a_changed_box_over_type_layers_moves_the_character_version() {
        let _catalog = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", serde_json::json!({"width": 600, "height": 400})).unwrap();
        let mut layers = Vec::new();
        for (text, y) in [("Alpha", 100), ("Beta", 250)] {
            layers.push(app.run("type.create", serde_json::json!({"x": 100, "y": y, "text": text, "size": 40})).unwrap()["layer"].as_u64().unwrap());
        }
        app.run("layer.select", serde_json::json!({"layer": layers[0]})).unwrap();
        app.run("layer.select", serde_json::json!({"layer": layers[1], "mode": "add"})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", serde_json::json!({})).unwrap();
        assert_eq!(app.ui.transform.as_ref().map(|t| t.layers.len()), Some(2), "one box over both layers");
        let (character, properties) = (panel(&app, "character"), panel(&app, "properties"));
        // A horizontal skew keeps the box a parallelogram and slants its vertical side, which the size follows.
        app.ui.transform.as_mut().unwrap().edit_box(|b| {
            b.quad[0].x += 60.0;
            b.quad[1].x += 60.0;
        });
        assert!(crate::type_tool::box_size_key(&app).is_some(), "the skewed box maps the layers' size");
        assert_ne!(panel(&app, "character"), character, "the Character panel shows the box's size");
        assert_ne!(panel(&app, "properties"), properties, "Properties shows the box's size");
    }

    /// Opening or closing a layer's effects list or a group is view state off the document's revision, and a command
    /// the engine runs directly is no counted command: the Layers panel's version still moves, so it shows the new rows.
    #[test]
    fn a_disclosure_toggle_moves_the_layers_version() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 100, "height": 100})).unwrap();
        let layer = app.session.execute("layer.new.layer", serde_json::json!({})).unwrap()["layer"].as_u64().unwrap();
        app.session.execute("layer.layerStyle.dropShadow", serde_json::json!({"layer": layer})).unwrap();
        let before = panel(&app, "layers");
        app.session.execute("layer.setEffectsExpanded", serde_json::json!({"layer": layer, "expanded": false})).unwrap();
        assert_ne!(panel(&app, "layers"), before, "closing the effects list moves the Layers version");
    }

    /// The closed menus register the commands they hold for the command palette, so a layer click that swaps a row moves
    /// the title bar (Create Clipping Mask reads Release Clipping Mask on a clipped layer) and one that swaps none holds it.
    #[test]
    fn a_layer_click_moves_the_title_bar_only_when_it_swaps_a_menu_row() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        let new_layer = |app: &mut PhotocraftApp| app.session.execute("layer.new.layer", serde_json::json!({})).unwrap()["layer"].as_u64().unwrap();
        let (base, free, clipped) = (new_layer(&mut app), new_layer(&mut app), new_layer(&mut app));
        app.session.execute("layer.createClippingMask", serde_json::json!({})).unwrap();
        let click = |app: &mut PhotocraftApp, layer: u64| {
            app.session.execute("layer.select", serde_json::json!({"layer": layer})).unwrap();
            title_bar(app)
        };
        let on_base = click(&mut app, base);
        assert_eq!(click(&mut app, free), on_base, "a click between two unclipped layers");
        assert_ne!(click(&mut app, clipped), on_base, "a click on the clipped layer");
    }

    /// A job on the active document greys the commands it conflicts with, which Properties' Quick Actions leave out; it
    /// starts and ends with no command run.
    #[test]
    fn a_job_on_the_active_document_moves_the_properties_version() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        let before = panel(&app, "properties");
        let open = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&open);
        app.session
            .start_job(
                "test.slow",
                serde_json::json!({}),
                "Slow",
                true,
                move |ctx| {
                    while !gate.load(Ordering::Relaxed) {
                        ctx.check()?;
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Ok(())
                },
                |_, ()| Ok(serde_json::json!({})),
            )
            .unwrap();
        let during = panel(&app, "properties");
        open.store(true, Ordering::Relaxed);
        assert_ne!(during, before, "a job on the active document");
    }

    /// Waiting Remove strokes grey the options bar's answer cells and shut the Layers panel, and the
    /// state runs no command of its own: both versions must move when a stroke starts waiting and
    /// when the answer clears it, or the bar replays its greyed cells and the panel its last run
    /// (#12545).
    #[test]
    fn a_waiting_remove_stroke_moves_the_layers_and_bar_version() {
        let _fonts = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 100, "height": 100})).unwrap();
        app.ui.tool = Tool::Remove;
        app.ui.tool_options.remove_after_each_stroke = false;
        let (free_layers, free_bar) = (panel(&app, "layers"), options_bar(&app));
        crate::retouch_ui::remove_pending_add(&mut app, &[[30.0, 30.0, 1.0], [60.0, 60.0, 1.0]]);
        assert!(!app.remove_pending.is_empty(), "the stroke waits");
        let (waiting_layers, waiting_bar) = (panel(&app, "layers"), options_bar(&app));
        assert_ne!(waiting_layers, free_layers, "a stroke waiting moves the Layers version");
        assert_ne!(waiting_bar, free_bar, "and the options bar's, whose answer cells change");
        crate::retouch_ui::remove_pending_cancel(&mut app);
        assert!(app.remove_pending.is_empty(), "the answer cleared the strokes");
        assert_ne!(panel(&app, "layers"), waiting_layers, "the Layers version moves back when nothing waits");
        assert_ne!(options_bar(&app), waiting_bar, "and the options bar's");
    }

    /// Waiting Remove strokes grey the Adjustments panel's buttons and every plug-in of the Plugins panel without a
    /// command, so both versions move when a stroke starts waiting and when the answer clears it (#33029).
    #[test]
    fn a_waiting_remove_stroke_moves_the_adjustments_and_plugins_version() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 100, "height": 100})).unwrap();
        app.ui.tool = Tool::Remove;
        app.ui.tool_options.remove_after_each_stroke = false;
        let free = (panel(&app, "adjustments"), panel(&app, "plugins"));
        crate::retouch_ui::remove_pending_add(&mut app, &[[30.0, 30.0, 1.0], [60.0, 60.0, 1.0]]);
        assert!(!app.remove_pending.is_empty(), "the stroke waits");
        let waiting = (panel(&app, "adjustments"), panel(&app, "plugins"));
        assert_ne!(waiting.0, free.0, "a stroke waiting moves the Adjustments version");
        assert_ne!(waiting.1, free.1, "and the Plugins version");
        crate::retouch_ui::remove_pending_cancel(&mut app);
        assert_ne!(panel(&app, "adjustments"), waiting.0, "the Adjustments version moves back when nothing waits");
        assert_ne!(panel(&app, "plugins"), waiting.1, "and the Plugins version");
    }

    /// Waiting Remove strokes grey a smart object's Reset Transform button in Properties without a command, so the
    /// version moves when a stroke starts waiting and when the answer clears it (#31366).
    #[test]
    fn a_waiting_remove_stroke_moves_the_properties_version_of_a_smart_object() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 100, "height": 100})).unwrap();
        app.session.execute("paint.stroke", serde_json::json!({"points": [[20, 20]], "size": 8})).unwrap();
        app.session.execute("layer.smartObjects.convertToSmartObject", serde_json::json!({})).unwrap();
        app.ui.tool = Tool::Remove;
        app.ui.tool_options.remove_after_each_stroke = false;
        assert_eq!(crate::layer_props_ui::reset_transform_key(&app), Some(true), "the button is enabled");
        let free = panel(&app, "properties");
        crate::retouch_ui::remove_pending_add(&mut app, &[[30.0, 30.0, 1.0], [60.0, 60.0, 1.0]]);
        assert!(!app.remove_pending.is_empty(), "the stroke waits");
        assert_eq!(crate::layer_props_ui::reset_transform_key(&app), Some(false), "the button is greyed");
        let waiting = panel(&app, "properties");
        assert_ne!(waiting, free, "a stroke waiting moves the Properties version");
        crate::retouch_ui::remove_pending_cancel(&mut app);
        assert_ne!(panel(&app, "properties"), waiting, "the Properties version moves back when nothing waits");
    }

    /// The tool, a targeted layer mask or a selected path (panels and the canvas set them without a command) move the
    /// version of every region that shows the document.
    #[test]
    fn the_tool_and_the_target_move_every_version() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let all = |app: &PhotocraftApp| (options_bar(app), panel(app, "layers"), toolbar(app));
        let every = |app: &mut PhotocraftApp, name: &str, change: &dyn Fn(&mut PhotocraftApp)| {
            let before = all(app);
            change(app);
            let after = all(app);
            assert!(after.0 != before.0 && after.1 != before.1 && after.2 != before.2, "{name} moves every version");
        };
        every(&mut app, "the tool", &|app| app.ui.tool = Tool::Brush);
        every(&mut app, "the layer mask targeted", &|app| app.ui.mask_target = true);
        every(&mut app, "a path selected", &|app| app.ui.selected_path = Some("work".into()));
        every(&mut app, "a preference written", &|app| {
            app.session.prefs.edit(|p| p.general.image_interpolation = photocraft_engine::prefs::Interpolation::Nearest)
        });
    }

    /// A tool switch, a layer click, a new target and a command that edits the document (one step of an opacity scrub)
    /// leave the versions of the regions that show none of them, so those replay; what each of them shows still moves
    /// its version. A version that held through a change it shows would replay a stale region.
    #[test]
    fn a_tool_switch_a_layer_click_and_a_command_hold_the_regions_that_show_none_of_them() {
        use photocraft_engine::presets::PresetsExt;
        let _catalog = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        let first = app.session.execute("layer.new.layer", serde_json::json!({})).unwrap()["layer"].as_u64().unwrap();
        app.session.execute("layer.new.layer", serde_json::json!({})).unwrap();
        app.ui.tool = Tool::Brush;
        const PANELS: [&str; 11] =
            ["modifierKeys", "brushSettings", "brushes", "color", "swatches", "gradients", "patterns", "styles", "shapes", "toolPresets", "glyphs"];
        let regions = |app: &PhotocraftApp| -> Vec<(&'static str, u64)> {
            let mut all: Vec<(&'static str, u64)> = PANELS.into_iter().map(|id| (id, panel(app, id))).collect();
            all.extend([("titleBar", title_bar(app)), ("statusBar", status_bar(app)), ("hiddenPanel", hidden_panel(app))]);
            all
        };
        let moved = |app: &mut PhotocraftApp, change: &dyn Fn(&mut PhotocraftApp)| -> Vec<&'static str> {
            let before = regions(app);
            change(app);
            regions(app).into_iter().zip(before).filter(|((_, now), (_, was))| now != was).map(|((id, _), _)| id).collect()
        };
        let click = moved(&mut app, &|app| {
            app.session.execute("layer.select", serde_json::json!({"layer": first})).unwrap();
        });
        assert_eq!(click, Vec::<&str>::new(), "a layer click");
        assert_eq!(moved(&mut app, &|app| app.ui.mask_target = true), Vec::<&str>::new(), "a layer mask targeted");
        assert_eq!(moved(&mut app, &|app| app.ui.selected_path = Some("work".into())), Vec::<&str>::new(), "a path selected");
        let step = moved(&mut app, &|app| {
            app.session.execute("layer.setProps", serde_json::json!({"opacity": 0.5})).unwrap();
            app.commands_run += 1;
        });
        assert_eq!(step, Vec::<&str>::new(), "an opacity step");
        let tool = moved(&mut app, &|app| app.ui.tool = Tool::Move);
        assert_eq!(tool, ["brushSettings", "brushes", "toolPresets", "statusBar"], "a tool switch moves the regions that show the tool");

        let library = moved(&mut app, &|app| app.session.presets_mut().edit(|_| ()));
        assert_eq!(library, ["swatches", "gradients", "patterns", "styles", "shapes", "toolPresets"], "a preset library change");
        assert_eq!(moved(&mut app, &|app| app.session.tools.foreground[0] = 0.25), ["color", "swatches", "gradients"], "the colours");
        assert_eq!(moved(&mut app, &|app| app.ui.shell.latched.shift = true), ["modifierKeys"], "a latched key");
        let picked = moved(&mut app, &|app| {
            app.ui.presets_ui.selected.insert("gradients".into(), "Custom".into());
        });
        assert_eq!(picked, ["gradients"], "a gradient picked in the options bar's picker");
        let saved = moved(&mut app, &|app| {
            let st = app.session.active_mut().unwrap();
            st.saved_revision = st.revision;
        });
        assert_eq!(saved, ["titleBar"], "the document saved: the unsaved mark goes");
        let layers = moved(&mut app, &|app| {
            app.session.execute("layer.new.layer", serde_json::json!({})).unwrap();
        });
        assert_eq!(layers, ["titleBar", "statusBar"], "a new layer: the unsaved mark and the layer count");
        let preference = moved(&mut app, &|app| app.session.prefs.edit(|p| p.general.image_interpolation = photocraft_engine::prefs::Interpolation::Nearest));
        assert_eq!(preference.len(), PANELS.len() + 3, "a preference moves every version: {preference:?}");
    }

    /// The UI language moves the title bar's version (its menu titles).
    /// A view command from a key or a menu changes only the view: it is no command run, so the panel bodies keep their
    /// versions (#15493). While an action is recorded it is one, because the Actions panel lists the step.
    #[test]
    fn a_view_command_is_no_command_run_unless_an_action_is_recorded() {
        let _catalog = steady_fonts();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = egui::Context::default();
        let before = (app.commands_run, panel(&app, "layers"), panel(&app, "history"));
        let fired = crate::blend_keys::test_fired(craft::ui::canvas::ViewCommands::ZoomIn.into());
        crate::shortcut_dispatch::run_fired(&mut app, &ctx, &[fired]);
        let _ = crate::menus::invoke(&mut app, &ctx, "view.fitOnScreen", serde_json::json!({}));
        assert_eq!((app.commands_run, panel(&app, "layers"), panel(&app, "history")), before, "a zoom key and Fit on Screen run no panel");
        app.session.recording.target = Some((0, 0));
        let _ = crate::menus::invoke(&mut app, &ctx, "view.fitOnScreen", serde_json::json!({}));
        assert_eq!(app.commands_run, before.0 + 1, "recorded, Fit on Screen is a command run");
        let fired = crate::blend_keys::test_fired(craft::ui::canvas::ViewCommands::ZoomIn.into());
        crate::shortcut_dispatch::run_fired(&mut app, &ctx, &[fired]);
        assert_eq!(app.commands_run, before.0 + 2, "recorded, a zoom key is a command run");
    }

    #[test]
    fn the_language_moves_the_title_bar() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        if crate::i18n::needs_catalogs() {
            let before = title_bar(&app);
            let fr = crate::i18n::Lang::from_code("fr").expect("registered language");
            let _lang = crate::i18n::language_scope(fr);
            assert_ne!(title_bar(&app), before, "a new UI language");
        }
    }

    /// A command a key fires is a command run, as one from a menu is: the opacity and blend keys and the Artboard,
    /// Slice and panel commands change what a slot shows without going through `menus::invoke`. The title bar and the
    /// toolbar show none of what a command changes in the document, so they keep their versions.
    #[test]
    fn a_fired_command_moves_every_version_that_shows_the_document() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let before = (options_bar(&app), panel(&app, "layers"), title_bar(&app), toolbar(&app));
        let fired = crate::blend_keys::test_fired(craft::draw::ui::artboard::ArtboardCommand::AddNew.into());
        crate::shortcut_dispatch::run_fired(&mut app, &egui::Context::default(), &[fired]);
        assert!(app.ui.artboard_tool.adding, "Add New Artboard ran");
        let after = (options_bar(&app), panel(&app, "layers"), title_bar(&app), toolbar(&app));
        assert!(after.0 != before.0 && after.1 != before.1, "the options bar and the panels moved");
        assert_eq!((after.2, after.3), (before.2, before.3), "the title bar and the toolbar held");
    }
}
