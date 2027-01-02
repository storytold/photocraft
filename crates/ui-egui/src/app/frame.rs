use super::{
    PhotocraftApp, canvas, discard_ui, gpu_canvas, gpu_status, i18n, jobs_ui, last_brush, monitor_status, native_menu, notices, paint_mouse, panels, prefs_ui,
    screen_picker, shortcuts, smart_svg_ui, tool_memory, transform_tool, type_tool, updates_ui, view_cmds,
};
use craft::ui::contract::Bind;
use craft::ui::runtime::env::WindowKey;
use craft::ui::runtime::windows::WindowHost;
use craft::ui::shell::AppShell;

impl PhotocraftApp {
    /// Close this frame's stage record (`frame_stages`): keep it if it was slow, and hand it to
    /// the stroke trace. `ui_ms` is this pass's UI build. A pass egui will run again
    /// (`request_discard`, such as a sizing pass) leaves the record open, so a frame is one
    /// record across all its passes.
    pub(crate) fn finish_frame(&mut self, ctx: &egui::Context, ui_ms: f64) {
        self.perf.stage.ui_ms += ui_ms;
        self.perf.stage.stroking |= self.live_stroke.is_some();
        if ctx.will_discard() {
            return;
        }
        let stages = std::mem::take(&mut self.perf.stage);
        let stages = self.slow_frames.finish(stages, gpu_canvas::now_ms(), self.perf.gpu, self.perf.gpu_ms);
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::record(self, ctx, &stages);
        let info = &self.perf.gpu_info;
        self.stroke_trace.frame(&stages, stages.stroking, || {
            let gpu = format!("{} {}", info.backend, info.adapter).trim().to_string();
            if info.present.is_empty() { gpu } else { format!("{gpu}, {}", info.present) }
        });
    }

    /// Wait out the rest of [`Self::min_frame_ms`] since the last frame started.
    fn cap_frame_rate(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(min) = self.min_frame_ms.filter(|m| m.is_finite() && *m > 0.0) {
            let wait = min.min(100.0) - (gpu_canvas::now_ms() - self.last_frame_start_ms);
            if wait > 0.0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(wait / 1000.0));
            }
        }
        self.last_frame_start_ms = gpu_canvas::now_ms();
    }

    /// Returns whether the system is fully initialized (text engine available).
    pub fn system_ready(&self) -> bool {
        #[cfg(test)]
        if let Some(r) = self.system_ready_override {
            return r;
        }
        photocraft_text::try_shared().is_some()
    }

    /// Returns whether automation input or screenshot captures are in flight and bypass splash gating.
    pub(crate) fn splash_automation_active(&self, ctx: &egui::Context) -> bool {
        let host = WindowHost::of(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        let captures_pending = self.captures_pending();
        #[cfg(target_arch = "wasm32")]
        let captures_pending = false;
        !host.injected_idle() || host.injected_pass() || captures_pending
    }

    /// Returns whether application shortcuts are suppressed by an actively rendered splash screen.
    ///
    /// Shortcuts remain available during the initial appearance delay (when [`crate::splash::SplashState::time_until_appearance`]
    /// is `Some`), when notices are posted, or when system initialization has completed (`system_ready`).
    pub fn splash_shortcuts_blocked(&self, ctx: &egui::Context, now: f64) -> bool {
        let Some(splash) = self.splash.as_ref() else {
            return false;
        };
        splash.should_render(now) && self.ui.notices.is_empty() && !self.system_ready() && !self.splash_automation_active(ctx)
    }

    /// Drains blocked framework commands while the splash renders, forwarding only `FirePhase::Release`
    /// events for untargeted held commands (`tools.togglePreviewMode`, `tools.temporary.erase`, and
    /// spring-loaded tool keys) so holds started during the appear delay cannot stay stuck.
    fn drain_splash_blocked_commands(&mut self) {
        use craft::ui::runtime::commands::{CommandSet as _, FirePhase, FireSource};
        self.framework.declined.clear();
        for f in std::mem::take(&mut self.framework.fired) {
            if f.target.is_some() || f.phase != FirePhase::Release {
                continue;
            }
            let id = f.command.id.as_str();
            if id == crate::tool_shortcuts::PREVIEW_MODE {
                crate::tool_shortcuts::preview_mode_key(self, f.phase);
                continue;
            }
            if id == "tools.temporary.erase" {
                crate::hold_keys::erase_key(self, f.phase);
                continue;
            }
            let keyed_tool = (f.source == FireSource::Key).then(|| crate::panels::tool_commands::ToolCommand::from_ref(&f.command)).flatten();
            if let Some(tool) = crate::tool_shortcuts::tool(id).or_else(|| keyed_tool.map(crate::panels::tool_commands::tool_of)) {
                crate::spring_tools::command_released(self, id, crate::tool_shortcuts::fired_letter(self, tool).unwrap_or(tool.key()), f.time);
            } else if let Some(letter) = crate::tool_shortcuts::pick_letter(id) {
                crate::spring_tools::command_released(self, id, letter, f.time);
            }
        }
    }

    /// Updates and renders the startup splash screen if active, returning `true` when the splash
    /// drew this pass in place of the main workspace body.
    fn run_splash_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        if self.splash.is_none() {
            return false;
        }
        if self.splash_automation_active(ctx) {
            if let Some(s) = &mut self.splash {
                s.dismiss();
            }
            self.splash = None;
            ctx.request_repaint();
            return false;
        }
        let now = ctx.input(|i| i.time);
        let system_ready = self.system_ready();
        if let Some(splash) = &mut self.splash {
            splash.ensure_started(now);
            // Closes immediately when ready and never waits for an artificial timer.
            // Whenever notices arrive (e.g. preset warnings or failed jobs), dismiss immediately so failures are never hidden.
            let has_failures_or_notices = !self.ui.notices.is_empty();
            if has_failures_or_notices || system_ready || !splash.is_active(now) {
                splash.dismiss();
                self.splash = None;
                ctx.request_repaint();
            } else if splash.should_render(now) {
                splash.show(ctx, ui);
                if let Some(files) = canvas::take_window_drop(ui, ctx.content_rect()) {
                    self.pending_splash_drops.push(files);
                }
                if splash.dismissed {
                    self.splash = None;
                    ctx.request_repaint();
                }
                return true;
            } else if let Some(remaining) = splash.time_until_appearance(now) {
                // Request repaint when appear delay expires so the splash appears on time
                // without requiring external user input.
                ctx.request_repaint_after(remaining);
            }
        }
        false
    }
}

impl PhotocraftApp {
    /// Whether the Home screen is what the canvas area shows this frame. Files opening in the
    /// background (#210) have tabs before they have documents, so they win over Home, and so does
    /// a file waiting on its open prompt (high memory, damage, colour profile): the workspace the
    /// open switched to stays up under the prompt rather than flashing back to Home between the
    /// read and the open. The frame draws no tool strip, options bar, status bar or docks under
    /// Home, and the canvas area draws Home itself; both ask here so they cannot disagree.
    pub(crate) fn home_screen_up(&mut self) -> bool {
        let opening = !self.jobs.opens.is_empty() || crate::open_prompt::waiting(self);
        let n = self.session.documents().len();
        !opening && self.ui.chrome.shows_home(n, self.session.documents_generation(), self.session.prefs().general.auto_show_home_screen)
    }

    /// Shared logic body. A wrapping host owns the final reset tail after its own work.
    pub fn logic_frame(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.cap_frame_rate();
        // Shortcuts run in this phase: a pass whose input carries an injected step acts for the
        // automation client here too.
        self.automation_input = WindowHost::of(ctx).injected_pass();
        // Those shortcuts can open or edit a dialog: compare against the dialogs open before
        // them, as the UI pass that follows does (`ui_body`).
        if self.automation_input && self.automation_pass_dialogs.is_none() {
            self.automation_pass_dialogs = Some(crate::automation_preview::snapshot(self));
        }
        i18n::set_current(i18n::Lang::from_pref(&self.session.prefs().interface.language));
        // Before this pass's shortcuts and requests act on a document a save is still asking about.
        self.poll_other_files();
        // Caps Lock once per frame: the state injected input holds (`ui.capsLock`), else the OS's
        // (`Services::caps_lock`); the canvas cursor block needs it before the frame renders.
        // `None` (web) keeps `false`.
        let services = &mut self.services;
        self.caps_lock = WindowHost::of(ctx).injected_caps_lock().unwrap_or_else(|| services.caps_lock.as_mut().is_some_and(|f| f()));
        self.frame += 1;
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last_frame_time) as f32;
        if dt > 0.0 {
            self.fps = self.fps * 0.9 + (1.0 / dt).min(240.0) * 0.1;
        }
        self.last_frame_time = now;
        self.sync_views();
        if !shortcuts::measuring(self) {
            crate::brush_picker::note_recent(self);
        }
        // A preset picked while Brush Settings is closed or on another page still scrolls its grid later (#28355).
        crate::brush_sections::note_preset_change(self);
        crate::panels::libraries_panel::tick(self);
        crate::canvas::compare_split::settle(self);
        // A selection gone by any route puts the Selection Brush's bar back on Add (#16848).
        crate::retouch_ui::settle_selection_brush_mode(self);
        // An Enter that asked for the Selection Brush's Opacity field lapses with the tool (#20341).
        if self.ui.tool != crate::state::Tool::SelectionBrush {
            self.ui.focus_selection_brush_opacity = false;
        }
        // The Brush's Enter lapses the same way (#17611).
        if self.ui.tool != crate::state::Tool::Brush {
            self.ui.focus_brush_opacity = false;
        }
        crate::memory_warning::tick(self, now);
        self.check_gpu(ctx);
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        let _ = self.live_tokens.poll(ctx, &self.ui.theme);
        #[cfg(not(target_arch = "wasm32"))]
        self.drain_control(ctx);
        crate::agent_panel::tick(self, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::tick(self, ctx);
        view_cmds::leave_full_screen_without_document(self);
        // A box drag that ended without a release reaching the Type tool keeps its box, before
        // the commit below can end the edit.
        crate::type_box_preview::settle(self);
        // Switching tools commits, also between the Type and Type Mask tools.
        if self.ui.text_edit.as_ref().is_some_and(|ed| !self.ui.tool.is_type() || ed.mask != self.ui.tool.is_type_mask()) {
            type_tool::commit(self);
        }
        // So does selecting another layer or document by any route (#6483).
        type_tool::end_if_left(self);
        transform_tool::end_if_left(self);
        prefs_ui::tick(self, ctx, web_time::Instant::now());
        #[cfg(not(target_arch = "wasm32"))]
        self.tick_doc_watch(ctx);
        updates_ui::tick(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::text::installed_fonts::tick(self, ctx);
        monitor_status::poll_frame(self, ctx, frame);
        // Control requests and persisted preferences can change the language in this frame.
        crate::theme::sync_language(ctx, &self.session.prefs().interface.language);
        // The runtime's close path, which asks PhotoCraft when the window was asked to close.
        craft::ui::shell::embed::logic(ctx, || discard_ui::close_decision(self));
        // A component refused its input (a zoom field turning a Tab or Alt away, a dialog field):
        // the alert plays once per frame, whatever the number of refusals.
        if std::mem::take(&mut self.framework.refused)
            && let Some(play) = self.services.alert.or(self.services.beep)
        {
            play();
        }
        // Background jobs: apply finished ones, keep frames coming, Esc cancels (before the
        // shortcuts see Esc). Shortcuts are suppressed while the splash is rendered.
        if !screen_picker::tick(self, ctx) {
            jobs_ui::tick(self, ctx);
            #[cfg(not(target_arch = "wasm32"))]
            crate::dialogs::filter_preview_worker::discard_closed(self);
            // `fired` and `delivered` come only from the runtime's last pass, so a hidden logic
            // tick finds them taken.
            crate::shortcut_dispatch::record_view_commands(self);
            if self.splash_shortcuts_blocked(ctx, now) {
                self.drain_splash_blocked_commands();
            } else {
                shortcuts::handle(self, ctx);
            }
        }
        // After the handlers above that can make a text layer active, so a canvas release later in this frame starts new
        // text with its method (#28616); after the commit of a left edit above.
        type_tool::follow_anti_alias(self);
        self.drain_inbox();
        // Web drops onto the canvas, read since the last frame: placed below, one at a time.
        self.queue_web_places();
        // Finder double-click / Open With / Dock drops (macOS open-documents events).
        self.drain_os_events(ctx);
        // The main window's file drops reach `open_dropped` through the tab strip's drop target, or
        // the document area's window-wide one (`canvas::window_drop`), and the runtime repaints
        // while files hover.
        crate::file_open::log_drag_over(ctx, ctx.input(|i| i.raw.hovered_files.len()));
        self.place_next_dropped(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        let capture_unissued = self.poll_captures(ctx);
        #[cfg(target_arch = "wasm32")]
        let capture_unissued = false;
        // A hidden host runs no UI pass: a queued (or re-queued) capture asks for one. An issued
        // capture's own `Screenshot` command forces its paint; asking again would spin a hidden
        // window while a slow readback is in flight. Synthetic input queued during hidden ticks
        // needs the same wake: its steps wait for UI passes.
        if capture_unissued || !WindowHost::of(ctx).injected_idle() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
    }

    /// Shared UI body.
    pub fn ui_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // What the logic tick left of a type edit, for the input of every window this pass shows (#28596).
        type_tool::note_text_edit_open(self, &ctx);
        crate::canvas::paint_tool::note_press(&ctx);
        // A real UI pass, not a hidden `run_logic` tick, which leaves these input values stale:
        // only this phase counts toward settling.
        #[cfg(not(target_arch = "wasm32"))]
        self.note_capture_pass(&ctx);
        // A pass whose input carries an injected step acts for the automation client.
        self.automation_input = WindowHost::of(&ctx).injected_pass();
        i18n::set_current(i18n::Lang::from_pref(&self.session.prefs().interface.language));
        let t0 = gpu_canvas::now_ms();
        self.perf.stage.ui_start(t0, frame.info().cpu_usage);
        // A software adapter or CPU mode chosen at startup is every document's reason.
        crate::render_path::frame(self);
        // Every frame that started its stage record closes it, whichever way `ui_body` returns.
        if self.run_splash_ui(ui, &ctx) {
            self.automation_input = false;
        } else {
            type_tool::insertion_style::with_plain_paste_availability(self, |app| app.ui_body(ui));
        }
        // What an injected step changed is the target of the rest of its request: only a change
        // between passes withdraws queued input (`withdraw_stale_input`).
        #[cfg(not(target_arch = "wasm32"))]
        if self.input_queued_for.is_some() && WindowHost::of(&ctx).injected_pass() {
            self.input_queued_for = Some(self.input_target());
        }
        let ui_ms = gpu_canvas::now_ms() - t0;
        // A GPU measurement lands a frame or two after the refresh it belongs to. Refreshes
        // carry them out, but the last refresh before the app settles has none following it, so
        // drain the timer here too or its number is never reported. Drain it either way: a
        // measurement left sitting would surface later against an unrelated refresh. Report it
        // only while the canvas is still on the GPU, since a CPU refresh clears `gpu_ms`
        // precisely so a GPU number is never shown as that refresh's.
        if let Some(gpu) = &self.gpu
            && let Some(t) = gpu.take_gpu_timing()
            && self.perf.last_refresh.starts_with("gpu")
        {
            self.perf.record_gpu(t);
        }
        self.perf.frame(ui_ms);
        self.finish_frame(&ctx, ui_ms);
        // The window host injects one step per pass and asks for the next pass itself; once it has
        // run every step, the replies waiting on them are answered.
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_input(&ctx);
        // A menu or dialog can start a filter after `jobs_ui::tick` ran in this frame. Keep
        // polling it even when the platform would otherwise put the event loop to sleep.
        jobs_ui::keep_polling(self, &ctx);
        // Menus and buttons in this frame may have asked for a file dialog: the files service
        // answers first, then the dialog's reply is applied once for the pass. The framework's
        // dialog service delivers every reply, the web's async completion included.
        // PLAN: `pump_files` is written by top-w28 (and `Services::files` by dialogs-w59); it does not exist yet.
        #[cfg(not(target_arch = "wasm32"))]
        self.pump_files(frame);
        self.poll_file_dialog();
        // Issue any due `ui.screenshot` now that this pass's state is settled: a queued request
        // that has waited its passes and animation delay captures exactly this frame.
        #[cfg(not(target_arch = "wasm32"))]
        self.issue_captures(&ctx);
        // Last, after everything drawn this frame: a lost window device can't draw it (#3438).
        gpu_status::check_window(self, &ctx);
    }

    /// The frame's UI, between `ui_start` and `finish_frame`.
    fn ui_body(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let home_escape_blocked = canvas::start_screen::home_escape_blocked(self, &ctx);
        // The open dialogs before this pass's synthetic input reaches them, so only those it opens
        // or edits are marked as automation-driven (a user's dialog it leaves alone keeps its
        // preview). The logic phase took it already when its shortcuts ran the same input. Kept
        // on the app for the pass, so previews drawn before its end are judged the same way.
        if self.automation_input && self.automation_pass_dialogs.is_none() {
            self.automation_pass_dialogs = Some(crate::automation_preview::snapshot(self));
        }
        // Each painting tool keeps its own brush (#218), so switch the active tool's brush in
        // before anything this frame reads it (the cursor, the options bar, a stroke).
        paint_mouse::sync_tool_brush(self);
        // Step by Step and Pause For: play an action's next step once its wait is over (Esc ends it).
        crate::actions::playback::tick(self, &ctx);
        // View › Screen Mode › Full Screen Mode: only the image, on black (F or Esc returns).
        if screen_picker::busy(self) {
            ui.disable();
            ui.set_opacity(1.0);
        }
        // Home is only the menu bar and the Home content; the saved panel prefs are untouched.
        let home = self.home_screen_up();
        let panels_on = &self.ui.panels;
        let (menu_bar, options_bar) = (panels_on.menu_bar, panels_on.options_bar);
        // The shell binds a copy of the options bar's place; a grip drop writes it, and it goes back through the
        // workspace's one writer after the pass. Home hides the docked bar; a floating bar stays over it.
        let mut options_place = self.workspaces.options_place;
        let options_shown = options_bar && (!home || options_place.floating);
        // The tool preset picker hangs from the options bar's tool icon: with the bar not drawn nothing could show or
        // close it, so it is closed rather than reopening unasked when the bar returns.
        if !options_shown {
            self.ui.tool_preset_picker = false;
        }
        let window_title = panels::title_bar::window_title(self);
        let auto_show_hidden_panels = self.session.prefs().workspace.auto_show_hidden_panels;
        // The shell binds a copy of the mode, since `show` takes the app too; the copy goes back
        // to the view after the pass.
        let mut mode = self.ui.view.screen_mode;
        // The dock records in each pass whether it asks for the Properties panel (`panels::properties_shown`).
        panels::properties_frame_start(&ctx);
        // Read before the shell can leave Standard this pass: a maximized window is restored before it goes full screen.
        if mode == craft::ui::shell::ScreenMode::Standard {
            let (full_screen, maximized) = ctx.input(|i| (i.viewport().fullscreen, i.viewport().maximized));
            if let (Some(false), Some(maximized)) = (full_screen, maximized) {
                self.standard_maximized = maximized;
            }
        }
        // Track whether a Properties › Transform field click holds Enter during an open transform (#18645).
        panels::layer_props_ui::sync_transform_panel_focus(self, &ctx);
        // The body is the dock layout whose canvas panel draws the document area and its status bars, or Home.
        AppShell::new(WindowKey::main())
            .window_title(window_title)
            .screen_mode(Bind::bound(&mut mode))
            // Auto-Show Hidden Panels: the pointer at the start or end edge shows the hidden toolbar or dock after a
            // short pause, and hides it a moment after the pointer leaves.
            .edge_reveal(auto_show_hidden_panels)
            .delay_side_reveal(true)
            .title_bar_if(menu_bar, |app| Some(panels::region_versions::title_bar(app)), |ui, _cx, app| panels::title_bar(app, ui))
            .options_bar(
                options_shown,
                |app| Some(panels::region_versions::options_bar(app)),
                |ui, _cx, app| {
                    app.framework.windows.note("options bar", ui);
                    panels::options_bar(app, ui)
                },
            )
            .options_bar_layout(|app| Some(panels::region_versions::options_bar_layout(app)))
            // The grip floats the bar and only a drop less than 12 points below the menu bar docks it again.
            .options_place(Bind::bound(&mut options_place))
            .options_bottom_dock(false)
            .options_dock_band(12)
            .fixed_floating_options_bar(1100, 14, 34)
            .body(|ui, cx, app| {
                if !app.pending_splash_drops.is_empty() {
                    let ctx = ui.ctx().clone();
                    for files in std::mem::take(&mut app.pending_splash_drops) {
                        app.open_dropped(&ctx, files.files, crate::file_open::DropTo::Window);
                    }
                }
                app.full_screen_bars = cx.shell().is_some_and(|shell| crate::view_cmds::tab_shows_bars(&shell));
                // The body runs every pass; the dock's columns and the document area replay while their versions hold.
                canvas::document_area::each_pass(app, ui.ctx());
                app.framework.windows.note_main(ui);
                if home {
                    canvas::document_area(app, ui);
                } else {
                    // Shift+Tab hides the panels and keeps the tools: the toolbar is a panel of the dock.
                    let panels_hidden = cx.shell().is_some_and(|shell| shell.panels_hidden());
                    // Edit › Search takes the end edge at full height, and the dock lays out in what it leaves (#26535).
                    let room = crate::palette::dock(app, ui);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| crate::panel_docking::show(app, ui, panels_hidden));
                }
                transform_tool::apply_waiting_warp(app);
                notices::show(app, ui);
                smart_svg_ui::host(app, &ui.ctx().clone());
            })
            .show(ui, self);
        self.ui.view.screen_mode = mode;
        // A grip drop moved the options bar. The grip of a docked bar is disabled under Lock Workspace, so the writer's
        // refusal of an undock under the lock has nothing to tell.
        if options_place != self.workspaces.options_place {
            let _ = crate::workspace_ui::set_options_place(self, options_place);
        }
        crate::dialogs::full_screen_notice::finish_cycle(self, &ctx);
        // The Properties Reset session starts anew once the panel was not shown (`properties_hidden`).
        // Home shows no dock, so no Properties panel either.
        let not_front = home || !crate::panel_docking::is_front(self, "properties");
        if not_front {
            self.properties_hidden = self.properties_hidden.saturating_add(2);
        }
        // No selection made while the panel is out of sight is Auto-Select Parameter's to answer later: a tab behind
        // another, Home, and every dock the shell hides (Tab, Shift+Tab, Full Screen) leave the dock layout's front panel
        // as it was, so the frame's own record of what the dock asked for decides.
        panels::properties_frame_end(self, &ctx);
        if home || !crate::blend_preview::layers_shown(self) {
            crate::blend_preview::clear(self);
        }
        if home || !crate::type_font_preview::owner_shown(self) {
            crate::type_font_preview::clear(self);
        }
        // The Layers panel's rollover is set by its own run and kept by its replays; it ends when the panel can't show it.
        if home || self.session.active().is_none() || !crate::blend_preview::layers_shown(self) {
            self.hover_layer = None;
        }
        // Over the window: the background job and update dialogs before the host runs, then every
        // hosted dialog, then the other OS windows' contents.
        jobs_ui::dialog(self, ui);
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::overlay(self, ui);
        updates_ui::show(self, &ctx);
        // The Keyboard Shortcuts dialog draws while its session is open.
        prefs_ui::show_shortcuts(self, ui);
        crate::dialogs::run(self, ui);
        canvas::extra_windows(self, ui);
        crate::shortcut_dispatch::run_floating_screen_modes(self, &ctx);
        crate::layer_transfer::finish(self, &ctx);
        screen_picker::show(self, ui);
        smart_svg_ui::poll(self, &ctx);
        // Esc and the view keys read the window's intents last, once every UI above had its chance at Esc.
        if !crate::shortcuts::palette_escape(self, &ctx) && !canvas::start_screen::escape_home(self, &ctx, home_escape_blocked) {
            crate::shortcuts::escape_keys(self, &ctx);
        }
        // A device lost while drawing this frame: switch to the CPU canvas before the next one.
        gpu_status::check(self, &ctx);
        // The tool's brush (settings and tip references) is remembered the same way. Like the
        // picker's view, in the frame loop, so the control channel can set it with the panels
        // closed; the engine's revision counter keeps an unchanged brush free.
        let measuring = shortcuts::measuring(self);
        if !measuring {
            last_brush::persist(self, &ctx);
        }
        // The page's Path Options and the path tools' gear are one setting (#18995).
        crate::state::ToolOptions::sync_path_options(self);
        // Tool options are remembered between launches the same way (#2814).
        if !measuring {
            tool_memory::persist(self, &ctx);
        }
        // So are View › Extras, Show and Snap To (#3762).
        view_cmds::persist(self, &ctx);
        // And the Color panel's options (#9592, #22756).
        crate::color_panel_ui::persist(self);
        // What this frame did can leave a layer selected that the Layers panel filter hides (#27780).
        crate::layer_filter_ui::settle::settle(self, &ctx);
        // Synthetic input judges the previews of the dialogs it opened or edited this pass; input
        // that began mid-pass (no snapshot to compare) could have reached any open dialog.
        match self.automation_pass_dialogs.take() {
            Some(before) => crate::automation_preview::note_changes(self, &before),
            None if self.automation_input => crate::automation_preview::note_open(self),
            None => {}
        }
        self.automation_input = false;
        native_menu::sync(self, &ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::PhotocraftApp;
    use crate::theme::AppTheme;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    fn options_height(harness: &Harness<'_, Box<PhotocraftApp>>) -> f32 {
        // The shell's region contains the tool controls' own Options group.
        harness.query_all_by_role_and_label(Role::Group, "Options").next().expect("the shell options region").rect().height()
    }

    #[test]
    fn the_narrow_options_bar_preference_compacts_actions_at_the_normal_height() {
        for theme in [AppTheme::studio(), AppTheme::pro()] {
            let theme_id = theme.id().as_str().to_owned();
            let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
                app.set_theme(&cc.egui_ctx, theme);
                app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
                app.ui.tool = crate::state::Tool::RectMarquee;
                app
            });
            h.run_steps(5);
            assert_eq!(h.state().ui.theme.id().as_str(), theme_id);
            let action_width = |h: &Harness<'_, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::Button, "Select and Mask…").rect().width();
            let height = options_height(&h);
            let width = action_width(&h);
            h.state_mut().run("prefs.set", json!({"path": "workspace.enableNarrowOptionsBar", "value": true})).unwrap();
            h.run_steps(5);
            assert_eq!(options_height(&h), height, "{theme_id}: the bar keeps its height");
            assert!(action_width(&h) < width, "{theme_id}: the icon action is narrower");
            h.state_mut().run("prefs.set", json!({"path": "workspace.enableNarrowOptionsBar", "value": false})).unwrap();
            h.run_steps(5);
            assert_eq!(options_height(&h), height, "{theme_id}");
            assert_eq!(action_width(&h), width, "{theme_id}: the text button comes back");
        }
    }
}
