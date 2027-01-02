use super::services::{ExportSettings, FormatChoices, SAVE_OPTIONS_OPEN, SaveKind, Services, plain_raster, saved_revision_after_write};
use super::{
    DocId, Document, HashMap, PhotocraftApp, Session, UiState, Value, actions, canvas, delete_layer_prompt, discard_ui, file_open, gpu_canvas, gpu_status,
    histogram_panel, i18n, jobs_ui, json, kys_import, last_brush, layers_panel_ui, mask_thumbs_ui, mask_trash_prompt, monitor_status, native_menu, notices,
    open_prompt, paint_mouse, panel_docking, panels, prefs_ui, preset_files_ui, screen_picker, shortcuts, smart_svg_ui, state, stroke_trace, stylus, theme,
    tool_memory, transform_tool, type_tool, type_transform, updates_ui, vector_ui, view_cmds,
};

mod clipboard;
mod commands;
pub(crate) use commands::{empty_area_refusal, refusal_status, translated_refusal};
#[cfg(not(target_arch = "wasm32"))]
mod control;
pub(crate) mod doc_queries;
pub(crate) mod files;
pub(crate) use files::ensure_memory_to_save;
mod frame;
pub(crate) mod framework;
mod gpu;
pub(crate) mod other_files;
mod prefs;
mod targets;
pub(crate) mod thumbs;
mod view;

pub(crate) use targets::{adjustment_layer_active, mixer_refuses_adjustment_content, mixer_refuses_layer};
pub(crate) use thumbs::{layer_thumb_area, layer_thumb_frame, thumb_aspect_of};

impl PhotocraftApp {
    /// Creates the application state without a window: it makes the one context it runs on,
    /// installs the framework on it ([`Self::setup_context`], the default theme) and keeps it. The
    /// desktop and web apps build theirs with [`Self::with_context`].
    pub fn new(session: Session, services: Services) -> Box<Self> {
        let ctx = egui::Context::default();
        Self::setup_context(&ctx, theme::AppTheme::default());
        Self::with_context(ctx, session, services)
    }

    /// Creates the application state on `ctx`, the window's context (eframe's `cc.egui_ctx`),
    /// managing the engine session and UI services. It installs nothing: the caller has run
    /// [`Self::setup_window`] on `ctx`. The app keeps `ctx` for its whole life. The
    /// session keeps the services' automation policy as the gate actions automation wrote play
    /// under.
    pub fn with_context(ctx: egui::Context, mut session: Session, services: Services) -> Box<Self> {
        // Actions automation wrote keep this gate when the user plays them. Batch and droplets
        // copy steps instead of the action, so they do not keep the gate yet.
        session.automation_gate = session.automation_gate.or(services.automation_authorize);
        // Package names its folder in the interface language (#13098). `run` replaces this with a
        // name that keeps the language for a Batch run's worker thread.
        session.package_folder_name.get_or_insert_with(|| std::sync::Arc::new(crate::dialogs::file_ui::package_folder_name_now));
        // PLAN: dialogs-w59 adds `Services::files` (assumed `Option<Arc<dyn craft::host::Files>>`).
        let framework = framework::Framework::new(services.files.clone());
        let pen_feed = stylus::StylusFeed::of(&ctx);
        let mut app = Self {
            session,
            ui: UiState::default(),
            shown_scratch_error: None,
            blocked_scratch_status: None,
            services,
            printer_discovery: None,
            canvases: HashMap::new(),
            raster_logs: HashMap::new(),
            navigator_textures: HashMap::new(),
            display_memo: HashMap::new(),
            active_only_memo: HashMap::new(),
            navigator_gpu: HashMap::new(),
            navigator_plain: std::collections::HashSet::new(),
            streams: HashMap::new(),
            info_samplers: None,
            monitors: Default::default(),
            thumbnail_cache: std::sync::Arc::new(std::sync::Mutex::new(crate::home_recent_ui::ThumbnailCache::default())),
            canvas_tools: Default::default(),
            live_stroke: None,
            waiting_edit: None,
            committed_stroke: None,
            retouch_from_live: false,
            transform_controls_ignore_press: false,
            trail: None,
            selection_brush_preview: None,
            remove_pending: Vec::new(),
            remove_pending_target: None,
            remove_trail: None,
            texture_serials: Default::default(),
            menu_model: None,
            menu_show_all: Default::default(),
            toolbar_slots: Default::default(),
            dock_model: Default::default(),
            preset_art: Default::default(),
            move_preview: None,
            move_spare: None,
            move_drop: None,
            move_hover: None,
            move_boundary: None,
            move_distance: None,
            object_finder: None,
            object_finder_kept: None,
            blend_preview: None,
            adjust_previous: None,
            reorder_preview: None,
            reorder_preview_hit: false,
            haptics_shown: Default::default(),
            patch_preview: None,
            cam_preview: None,
            cam_drag: None,
            data_set_preview: Default::default(),
            held_erase: false,
            standard_maximized: false,
            last_stroke_history: None,
            full_screen_bars: false,
            last_pencil_auto_erase: None,
            last_stroke_end: None,
            layers_since_stroke: None,
            brush_added_layer: None,
            block_eraser_history: None,
            block_eraser_history_changed: false,
            block_eraser_alt: false,
            block_eraser_keyboard_alt: false,
            pencil_auto_erase_chain: None,
            history_stroke_ends: Default::default(),
            brush_resize: Default::default(),
            move_pick: None,
            caps_lock: false,
            opacity_keys: craft::behavior::DigitKeys::default(),
            #[cfg(not(target_arch = "wasm32"))]
            control: None,
            agent: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            perf_report: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            full_screen_wait_reply: None,
            live_adjust: None,
            #[cfg(test)]
            preview_test_area_multiplier: 1,
            frame: 0,
            notices_live: notices::Live::default(),
            low_memory: crate::memory_warning::Watch::default(),
            last_canvas_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
            last_canvas_layer: egui::LayerId::background(),
            document_arrange_area: None,
            pending_float_placement: Vec::new(),
            ppp: 1.0,
            drop_canvas_rect: None,
            dock_drop_rect: None,
            ctx,
            frame_preview: None,
            drop_places: Default::default(),
            drag_keys: Default::default(),
            view_docs: Vec::new(),
            path_document: None,
            fps: 0.0,
            last_frame_time: 0.0,
            bounds_cache: HashMap::new(),
            proxy: None,
            proxy_uploaded: None,
            guide_edit: None,
            filter_preview: None,
            filter_live: craft::imaging::ui::LivePreview::new(craft::imaging::ui::PreviewLane::Dialog),
            adjust_open: None,
            adjust_session: None,
            properties_hidden: 0,
            properties_transform_rect: None,
            properties_transform_holds_enter: false,
            warp_apply_waits: None,
            dialog_dropper: None,
            dialog_dropper_tool: None,
            layer_style_child: None,
            color_targets: HashMap::new(),
            tool_picker_converters: HashMap::new(),
            tool_ink_converters: Vec::new(),
            color_answers: Vec::new(),
            system_picks: Default::default(),
            screen_pick: Default::default(),
            caf: None,
            liquify: None,
            gallery: None,
            vanishing: None,
            opened_on_satin: false,
            vanishing_committing: Vec::new(),
            vanishing_settings: Default::default(),
            layer_style_target: None,
            layer_style_loaded: Vec::new(),
            layer_style_pattern_edits: Default::default(),
            layer_style_opened_name: String::new(),
            select_mask_target: None,
            guide_layout_doc: None,
            export_open: None,
            pending_reveal: None,
            pattern_fill: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            filter_preview_worker: Default::default(),
            redraws: Default::default(),
            redraw_landed: 0,
            drag_picture: None,
            kept: Default::default(),
            color_range: None,
            adjust_preview: None,
            adjust_cpu_job: None,
            live_adjust_preview: None,
            levels_clipping: None,
            #[cfg(not(target_arch = "wasm32"))]
            input_queued_for: None,
            automation_input: false,
            automation_dialogs: Vec::new(),
            automation_pass_dialogs: None,
            programmatic_playback: false,
            control_invoked: false,
            run_depth: 0,
            paused_playbacks: Default::default(),
            layer_filter_settled: Default::default(),
            type_layout: None,
            recorded_type_edit: None,
            type_edit_origin: None,
            type_path_preview: None,
            type_transform_preview: None,
            type_path_damage: None,
            type_box_preview: None,
            type_font_preview: None,
            match_font: Default::default(),
            color_picker_preview: None,
            layer_box: None,
            finished_pens: Vec::new(),
            interrupted_pens: Vec::new(),
            hover_doc: None,
            commands_run: 0,
            hover_layer: None,
            layers_rename: None,
            layers_rows_clicked: false,
            layers_rows_focus: None,
            layers_held_arrows: Default::default(),
            smart_filter_picks: HashMap::new(),
            find_layers_focus: false,
            canvas_hover_layer: None,
            clone_preview: None,
            info_sample: None,
            alt_hover_sample: None,
            info_cmyk_sample: None,
            os_clip_sig: None,
            os_clip_ours: None,
            os_clip_purged: None,
            os_clip_svg: None,
            os_clip_svg_unknown: false,
            clip_unmirrored: true,
            os_clip_export: None,
            os_clip_export_source: None,
            os_clip_export_again: false,
            clip_external: false,
            clip_read_for_paste: false,
            smart_svg: Default::default(),
            transform_preview: None,
            transform_area: None,
            transform_preparing: None,
            held_notice: None,
            placed_box_memo: None,
            point_box_memo: Default::default(),
            move_mods: Default::default(),
            selection_inside_handoff: None,
            nudge_bundle: Default::default(),
            style_preview: None,
            text_style_preview: None,
            solid_fill_preview: None,
            shape_fill_preview: None,
            distort: Default::default(),
            gradient: Default::default(),
            raw: None,
            raw_reply: None,
            raw_shelf: Vec::new(),
            raw_redevelop: Vec::new(),
            svg_measures: Vec::new(),
            svg_waiting: Default::default(),
            svg_remeasure: Vec::new(),
            raw_save: None,
            wide_angle: None,
            color_picker_live: Vec::new(),
            after_transform_commit: None,
            raw_options_check: None,
            raw_options_last: None,
            tone_hist: None,
            tone_hist_job: None,
            doc_hist: None,
            doc_hist_preview: None,
            hist_job: None,
            hist_uncached: None,
            hist_sel_key: None,
            hist_layer: None,
            gpu: None,
            window_device: None,
            window_lost: false,
            window_recovery_retry: None,
            gpu_panic_recovery: None,
            gpu_panic_attempts: 0,
            gpu_render_state: None,
            gpu_fault: None,
            gpu_oom_retries: 0,
            started: None,
            perf: Default::default(),
            stroke_trace: stroke_trace::StrokeTrace::from_env(),
            render_path: Default::default(),
            slow_frames: Default::default(),
            prefs_rt: Default::default(),
            updates_rt: Default::default(),
            discard: None,
            close_request_active: None,
            close_from_tab_menu: false,
            save_all: None,
            parked_save: None,
            save_dirs: HashMap::new(),
            disk_stamps: HashMap::new(),
            other_files: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            doc_watch: Default::default(),
            held_opens: Default::default(),
            held_memory_prompts: Default::default(),
            prompt_order: Default::default(),
            held_record_again: None,
            convert_smart_reply: None,
            held_insert_menu: None,
            allow_close: false,
            framework,
            file_dialog: None,
            tiff_remembered: Default::default(),
            brush_tip: None,
            tip_cell: None,
            aliased_outline: None,
            ring_backdrop: Default::default(),
            snap_cache: Default::default(),
            guide_dragging: false,
            doc_queries: Default::default(),
            workspaces: Default::default(),
            // Off until `prefs_ui::load` sets the saved interval.
            autosave: craft::platform::autosave::Autosave::new(None),
            // The feed the runtime was installed with: each pointer the canvas takes carries the pen's reading.
            stylus: stylus::Stylus::over(pen_feed),
            background_jobs: false,
            min_frame_ms: None,
            last_frame_start_ms: 0.0,
            jobs: Default::default(),
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            live_tokens: theme::live::LiveTokens::from_env(),
        };
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            photocraft_raster::spill::use_test_volume_space();
            // A slow runner must not pause spilling and put the disk warning into `ui.status`.
            photocraft_raster::spill::use_test_setup_wait(true);
        }
        // Saved preferences are in place before the first frame; recovery starts in upkeep.
        prefs_ui::load(&mut app);
        paint_mouse::initialize_new_brush(&mut app);
        // The workspace set reads the loaded preferences (and moves the earlier saves into it).
        crate::workspace_ui::load(&mut app);
        layers_panel_ui::restore_options(&mut app);
        histogram_panel::restore_options(&mut app);
        crate::brush_panel::brushes::restore_view(&mut app);
        // The dialogs' last-used values the preferences still hold move to the framework's saved
        // memory before the first frame.
        app.framework.move_memories(&mut app.session);
        // Window › Timeline › Enable Timeline Shortcut Keys: read once here, so the per-frame panel states do not.
        panels::timeline_ui::restore_shortcut_keys(&mut app);
        // After the saved preferences, which say whether the set was already offered.
        kys_import::offer(&mut app);
        // File › Scripts › Script Events Manager: "Start Application".
        photocraft_engine::automate_cmds::fire_event(&mut app.session, "startApplication");
        app.apply_picked_preset_captures();
        Box::new(app)
    }

    /// The window's egui context: the one every pass of the app runs on. SAVED-tier reads and
    /// writes and code that holds no context of its own use it.
    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }
}

impl eframe::App for PhotocraftApp {
    fn on_exit(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::cancel(self);
        if let Err(err) = tool_memory::save_on_exit(self) {
            log::warn!("Preferences: could not save the final tool state: {err}");
        }
        // The window placements the frames write on a thread of their own, and the last one the write interval held
        // back, reach the file before the process ends (#20682).
        craft::ui::runtime::windows::finish_placement_writes(&self.ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.close_control();
        // The save above kept the toolbar of a workspace with its own; the reset is written without keeping it again.
        let reset = photocraft_engine::prefs::finish_preferences_on_quit(&mut self.session)
            .map_err(|error| error.to_string())
            .and_then(|reset| if reset { crate::prefs_ui::write_preferences(self) } else { Ok(()) });
        if let Err(error) = reset {
            log::warn!("Preferences: could not reset on quit: {error}");
        }
        if let Some(at_exit) = self.services.at_exit.take() {
            at_exit();
        }
    }

    /// eframe has just put the window's state in `storage`; the desktop app takes full screen out of it (#19901).
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(save_window) = self.services.save_window.as_mut() {
            save_window(storage, self.standard_maximized);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::haptics::apply_preference(self);
        self.logic_frame(ctx, frame);
    }

    /// Drain the platform's tablet reader (WinTab, Wayland) before the frame's input is processed.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let frame_start = gpu_canvas::now_ms();
        // First, before any hook changes the input: the keys held as files from another application are released here are
        // the ones this frame's raw input carries, and the drop is routed in a later pass (#30960).
        self.drag_keys.note_pass(ctx, raw_input);
        let brush_repeats = crate::shortcut_dispatch::brush_shortcut_repeats(self, raw_input);
        self.framework_before_input_with_repeat(ctx, brush_repeats);
        #[cfg(not(target_arch = "wasm32"))]
        crate::text::installed_fonts::on_input(raw_input);
        if let Some(tablet_poll) = self.services.tablet_poll.as_mut() {
            tablet_poll(ctx, raw_input);
        }
        // After the tablet reader, which adds the pen's moves and presses.
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::hold_input(self, raw_input);
        // An undecorated window gets its caption back when the toolkit changes its flags
        // (maximize, restore, …): take it off again before the frame is laid out (#2246).
        if let Some(window_frame) = self.services.window_frame.as_mut() {
            window_frame();
        }
        // Native menu clicks become the commands they fire (see `native_menu`).
        native_menu::poll(self, ctx);
        // Arrows on Layers panel rows a click focused move the layers, as on the canvas.
        crate::panels::layers_arrows_to_tool(self, ctx, raw_input);
        // The open tool preset picker's keys, before its list's key focus takes them (#19790).
        crate::panels::options_bar::tool_preset_picker_keys(self, ctx, raw_input);
        // The press that may close a list of the Warp bar, before the list takes it (#27757).
        crate::transform_tool::note_press(ctx, raw_input);
        // Another application can change the OS clipboard only while this window is away: probe it again on return.
        let focus_id = egui::Id::unique("photocraft-window-was-focused");
        if raw_input.focused && !ctx.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(true) {
            crate::menus::clipboard_text_may_be_newer(self);
        }
        ctx.data_mut(|d| d.insert_temp(focus_id, raw_input.focused));
        crate::canvas::paint_tool::note_editing(ctx);
        let typing = ctx.text_edit_focused() || self.ui.text_edit.is_some();
        // A paste the performance report held back must not come back with its key's release.
        if !shortcuts::measuring(self) {
            shortcuts::clipboard_keys(ctx, typing, raw_input, &mut shortcuts::services_text_reader(&mut self.services));
        }
        // After a click on a control the open text edit gets the keys back, before this frame's keys (#33033).
        crate::type_tool::return_keyboard(self, ctx);
        // Ctrl+Shift+Backspace and Ctrl+Shift+Delete do nothing while text is edited (#28596).
        if self.ui.text_edit.is_some() && !self.dialog_open() {
            crate::type_tool::drop_ctrl_shift_deletes(ctx, raw_input);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.withdraw_stale_input(ctx);
        // The pen's barrel button is the right button (Windows Ink drops it; pen_barrel.rs).
        if let Some(read) = self.services.pen_barrel.as_mut() {
            let input = read();
            let modifiers = crate::pen_barrel::batch_modifiers(raw_input, ctx.input(|i| i.modifiers));
            // The runtime turns a pen press made with the button down into the tools' secondary press; the rewrite
            // below leaves it only the Alt presses (pen_barrel.rs, #25086).
            stylus::StylusFeed::of(ctx).source().set_barrel(input.held || input.pressed);
            self.stylus.barrel.apply(input, &mut raw_input.events, modifiers);
        }
        // The options bar's buttons give the keys back once their popups close, before this frame's keys (#31209). After
        // the pen's barrel button became a right press: a right click made in the air has no other press event.
        crate::panels::options_bar::hand_back_popup_focus(self, ctx, raw_input);
        // The numeric keypad's Enter commits a type edit; the main Enter key types a line break (#15084). After the hand
        // back, which may have just moved the keys to the editor.
        crate::type_tool::keypad_enter_commits(self, ctx, raw_input);
        // A pen held still is no touch screen's press-and-hold right click (stylus.rs).
        let pen_down = self.stylus.pen_contacts.observe(&raw_input.events);
        stylus::pen_hold_is_no_right_click(ctx, pen_down);
        // The OS's moves.
        let moves = raw_input.events.iter().filter(|e| matches!(e, egui::Event::PointerMoved(_))).count();
        self.perf.stage.start(frame_start, moves);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Hands the runtime the native window (on Windows it answers the window's hit test) and
        // maximizes a window bigger than its display (1440 × 900 on 1366 × 768) once (#315).
        #[cfg(not(target_arch = "wasm32"))]
        craft::ui::shell::embed::before_ui(ui.ctx(), frame);
        #[cfg(test)]
        if let Some(mut body) = self.framework.test_body.take() {
            body(ui, self);
            crate::shortcuts::escape_keys(self, &ui.ctx().clone());
            self.framework.test_body = Some(body);
            return;
        }
        photocraft_compose::discard_unreadable_pixel_caches();
        let integrity = photocraft_raster::spill::check_integrity();
        let last_error = photocraft_raster::spill::last_error();
        show_scratch_status(&mut self.ui, &mut self.shown_scratch_error, &mut self.blocked_scratch_status, integrity, last_error);
        self.ui_frame(ui, frame);
        crate::menus::forget_clipboard_kinds_after_copy(self);
    }
}

/// Shows the scratch disk's state in the status bar. An unreadable tile (`integrity`) blocks
/// editing and saving, so it is shown on every frame. The last scratch error stays recorded after
/// the tile reads again or its document closes: it is shown once, when it changes (`shown` is the
/// one shown last), so later status messages aren't overwritten by it. `blocked` is the
/// unreadable-tile message shown last: the first healthy frame clears it from the status bar if it
/// still holds it, as nothing is blocked any more.
pub(crate) fn show_scratch_status(
    ui: &mut UiState,
    shown: &mut Option<String>,
    blocked: &mut Option<String>,
    integrity: Result<(), String>,
    last_error: Option<String>,
) {
    if let Err(error) = integrity {
        // Recorded as shown only when it is the message shown: a newer one shows on the next
        // healthy frame.
        if last_error.as_ref() == Some(&error) {
            *shown = last_error;
        }
        *blocked = Some(error.clone());
        ui.status = error;
        ui.status_error = true;
        return;
    }
    if let Some(message) = blocked.take()
        && ui.status == message
    {
        ui.status.clear();
        ui.status_error = false;
    }
    if last_error == *shown {
        return;
    }
    if let Some(error) = &last_error {
        ui.status = error.clone();
        ui.status_error = true;
    }
    *shown = last_error;
}

/// The boxed app is what the test harness holds: the 85 KiB app lives in one heap allocation, not in
/// every frame between the test and the harness's first pass.
impl eframe::App for Box<PhotocraftApp> {
    fn on_exit(&mut self) {
        (**self).on_exit();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        (**self).save(storage);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        (**self).logic(ctx, frame);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        (**self).raw_input_hook(ctx, raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        (**self).ui(ui, frame);
    }
}

#[cfg(test)]
mod clipboard_tests;

#[cfg(test)]
mod control_stroke_tests;

#[cfg(test)]
mod apply_data_set_alert_tests;

#[cfg(test)]
mod apply_data_set_missing_file_tests;

#[cfg(test)]
mod automation_open_policy_tests;

#[cfg(test)]
mod exit_hook_tests;
