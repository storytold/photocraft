use super::*;

/// The workbench's own editable copy of the export settings. It must not be re-read from the
/// session every frame: before the first capture there is no session, and edits would snap back.
#[derive(Clone)]
pub(super) struct WorkbenchSettings {
    pub(super) resolution: String,
    pub(super) length_mode: String,
    pub(super) target: f32,
    pub(super) fps: u32,
    pub(super) hold: f32,
    pub(super) preview: f32,
    pub(super) quality: String,
    pub(super) auto_clean: bool,
    pub(super) open_after_export: bool,
    pub(super) output_mode: String,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            resolution: default_resolution(),
            length_mode: default_length_mode(),
            target: default_target_seconds(),
            fps: default_playback_fps(),
            hold: default_hold_seconds(),
            preview: default_preview_seconds(),
            quality: default_quality(),
            auto_clean: false,
            open_after_export: false,
            output_mode: default_output_mode(),
        }
    }
}

impl Recorder {
    /// The external Settings window. It is not a panel body: it opens from the mini bar's gear
    /// button or Window › Timelapse Settings….
    pub(super) fn overlay_windows(&mut self, app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Value> {
        if self.workbench_open {
            let mut interval = self.interval_edit;
            let mut tag = self.tag_edit.clone();
            let mut auto_start = self.auto_start_setting;
            let mut resolution = self.wb.resolution.clone();
            let mut length_mode = self.wb.length_mode.clone();
            let mut target = self.wb.target;
            let mut fps = self.wb.fps;
            let mut hold = self.wb.hold;
            let mut preview = self.wb.preview;
            let mut quality = self.wb.quality.clone();
            let mut clean = self.wb.auto_clean;
            let mut open_after = self.wb.open_after_export;
            let mut output_mode = self.wb.output_mode.clone();
            let has_session = self.session.is_some();
            let mut changed = false;
            let mut clean_now = false;
            let mut close = false;
            let attached_active =
                self.session.as_ref().is_none_or(|s| app.session.active().is_some_and(|st| st.doc.id == s.doc && Some(s.path.as_str()) == st.path.as_deref()));
            let can_opt_in = app.session.active().and_then(|st| st.path.as_deref()).is_some_and(|path| Path::new(path).is_absolute());
            let pending_work = self.has_pending_work();
            Window::new(tl!("Timelapse Settings")).open(&mut self.workbench_open).resizable(false).default_width(340.0).show(ctx, |ui| {
                if !ui.ctx().egui_wants_keyboard_input() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    close = true;
                }
                if !attached_active {
                    ui.disable();
                    ui.label(tl!("This session belongs to another document. Switch back to edit its settings."));
                }
                ui.label(RichText::new(tl!("RECORDING")).strong());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(tl!("Interval"));
                    let field = ui.push_id("timelapse-interval", |ui| ui.add(DragValue::new(&mut interval).range(0..=3600).suffix("s")));
                    if field.inner.on_hover_text(tl!("Minimum quiet seconds before a new frame. 0 = one frame per edit.")).changed() {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tl!("Reference prefix"));
                    let field = ui.push_id("timelapse-ref-tag", |ui| ui.add(TextEdit::singleline(&mut tag).hint_text("REF_").desired_width(140.0)));
                    if field.inner.on_hover_text(tl!("Layers or groups starting with this prefix are hidden in every frame.")).changed() {
                        changed = true;
                    }
                });
                ui.add_enabled_ui(can_opt_in, |ui| {
                    if ui
                        .checkbox(&mut auto_start, tl!("Record automatically"))
                        .on_hover_text(tl!("Start recording when a saved document is opened. Off by default."))
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.separator();
                if pick(
                    ui,
                    tl!("Resolution"),
                    &mut resolution,
                    &[("original", tl!("Original")), ("720", tl!("720p")), ("1080", tl!("1080p")), ("1440", tl!("1440p"))],
                    tl!("Limits the short side; the artboard's ratio is kept and frames are never enlarged."),
                ) {
                    changed = true;
                }
                if pick(
                    ui,
                    tl!("Output"),
                    &mut output_mode,
                    &[("full", tl!("Full clip only")), ("sped", tl!("Sped clip only")), ("both", tl!("Both clips"))],
                    tl!("Full plays every frame at playback FPS; sped fits them to the chosen length. Full clip is the default."),
                ) {
                    changed = true;
                }
                if output_mode != "full" {
                    if pick(
                        ui,
                        tl!("Length"),
                        &mut length_mode,
                        &[
                            ("natural", tl!("Natural — frames at playback FPS")),
                            ("15", tl!("15 s")),
                            ("30", tl!("30 s")),
                            ("60", tl!("60 s")),
                            ("custom", tl!("Custom length")),
                        ],
                        tl!("Natural plays each frame once at playback FPS; 15/30/60 s only speed frames up, never stretch them."),
                    ) {
                        if let Ok(seconds) = length_mode.parse::<f32>() {
                            target = seconds;
                        }
                        changed = true;
                    }
                    if length_mode != "natural" && length_mode != "15" && length_mode != "30" && length_mode != "60" {
                        ui.horizontal(|ui| {
                            ui.label(tl!("Target length"));
                            if ui.add(DragValue::new(&mut target).range(1.0..=3600.0).suffix("s")).changed() {
                                changed = true;
                            }
                        });
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(tl!("Playback FPS"));
                    if ui
                        .add(DragValue::new(&mut fps).range(1..=60))
                        .on_hover_text(tl!("Frames per second in the video. Raising it makes the clip shorter and smoother."))
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tl!("Hold final frame"));
                    if ui
                        .add(DragValue::new(&mut hold).range(0.0..=30.0).suffix("s"))
                        .on_hover_text(tl!("Keeps the finished artwork on screen at the end so viewers can see it."))
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tl!("Show finished frame first"));
                    if ui
                        .add(DragValue::new(&mut preview).range(0.0..=30.0).suffix("s"))
                        .on_hover_text(tl!("Opens the video on the finished artwork before playing the process."))
                        .changed()
                    {
                        changed = true;
                    }
                });
                if pick(
                    ui,
                    tl!("Quality"),
                    &mut quality,
                    &[("standard", tl!("Standard")), ("high", tl!("High"))],
                    tl!("H.264 quality: Standard is smaller, High keeps fine lines and gradients."),
                ) {
                    changed = true;
                }
                if ui
                    .checkbox(&mut open_after, tl!("Open video after export"))
                    .on_hover_text(tl!("Launch the finished MP4 in the system video player when rendering completes."))
                    .changed()
                {
                    changed = true;
                }
                ui.add_enabled_ui(can_opt_in, |ui| {
                    if ui
                        .checkbox(&mut clean, tl!("Auto-clean frames after export"))
                        .on_hover_text(tl!("Delete captured frames after a successful export. Videos are kept."))
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.separator();
                let can_clean = has_session && !pending_work && !self.export.as_ref().is_some_and(|e| !lock_status(e).1);
                ui.add_enabled_ui(can_clean, |ui| {
                    if ui.button(tl!("Clean frames now")).on_hover_text(tl!("Delete captured frames now, keeping any exported videos.")).clicked() {
                        clean_now = true;
                    }
                });
            });
            if changed {
                let was_attached = self.session.is_some();
                if auto_start
                    && !was_attached
                    && app.session.active().and_then(|st| st.path.as_deref()).is_some()
                    && let Err(e) = self.attach(app)
                {
                    crate::notices::error(app, e);
                }
                if !was_attached && auto_start && self.session.is_none() {
                    // Attaching failed; do not leave the opt-in looking enabled.
                    auto_start = false;
                }
                // A late attach can load a session another instance created. Apply only the
                // opt-in the user just changed; its saved interval, tag and export settings win
                // over the draft. A genuinely new session still takes the whole draft.
                let late_existing = !was_attached && self.session.as_ref().is_some_and(|s| !s.fresh);
                if late_existing {
                    let differs = self.session.as_ref().is_some_and(|s| {
                        s.state.interval_seconds != interval.min(3600)
                            || s.state.reference_tag != tag.trim()
                            || s.state.export_resolution != resolution
                            || s.state.length_mode != length_mode
                            || (s.state.target_seconds - target.max(0.1)).abs() > f32::EPSILON
                            || s.state.playback_fps != fps.max(1)
                            || (s.state.hold_seconds - hold.max(0.0)).abs() > f32::EPSILON
                            || (s.state.preview_seconds - preview.max(0.0)).abs() > f32::EPSILON
                            || s.state.quality != quality
                            || s.state.auto_clean != clean
                            || s.state.open_after_export != open_after
                            || s.state.output_mode != output_mode
                    });
                    if differs {
                        crate::notices::post(
                            app,
                            tl!("Timelapse"),
                            vec![tl!("Loaded the existing session's saved settings; your unsaved settings were not applied.").to_string()],
                            crate::notices::Tone::Warn,
                            None,
                        );
                    }
                }
                self.draft_owner = app.session.active().map(|st| (st.doc.id, st.path.clone()));
                if !late_existing {
                    self.interval_edit = interval.min(3600);
                    self.tag_edit = tag.clone();
                }
                self.auto_start_setting = auto_start;
                if let Some(s) = &mut self.session {
                    if !late_existing {
                        s.state.interval_seconds = interval.min(3600);
                        s.state.reference_tag = tag.trim().to_string();
                    }
                    s.state.auto_start = auto_start;
                }
                if !late_existing {
                    self.wb = WorkbenchSettings {
                        resolution: resolution.clone(),
                        length_mode: length_mode.clone(),
                        target: target.max(0.1),
                        fps: fps.max(1),
                        hold: hold.max(0.0),
                        preview: preview.max(0.0),
                        quality: quality.clone(),
                        auto_clean: clean,
                        open_after_export: open_after,
                        output_mode: output_mode.clone(),
                    };
                    if let Some(s) = &mut self.session {
                        s.state.auto_start = auto_start;
                        s.state.export_resolution = resolution;
                        s.state.length_mode = length_mode;
                        s.state.target_seconds = target.max(0.1);
                        s.state.playback_fps = fps.max(1);
                        s.state.hold_seconds = hold.max(0.0);
                        s.state.preview_seconds = preview.max(0.0);
                        s.state.quality = quality;
                        s.state.auto_clean = clean;
                        s.state.open_after_export = open_after;
                        s.state.output_mode = output_mode;
                    }
                }
                if let Err(e) = self.save() {
                    crate::notices::error(app, e);
                }
            }
            if changed || clean_now {
                ctx.request_repaint();
            }
            if close {
                self.workbench_open = false;
            }
            if clean_now {
                return Some(serde_json::json!({"clean": true}));
            }
        }
        None
    }
}

/// The Settings window is an overlay, drawn after the shell so it stays above the docked panel.
#[cfg(not(target_arch = "wasm32"))]
pub fn overlay_windows(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let action = {
        let handle = Timelapse::handle(app);
        let mut r = lock(&handle);
        r.overlay_windows(app, ctx)
    };
    if let Some(action) = action {
        let _ = crate::menus::invoke(app, ctx, MENU_ID, action);
    }
}

/// A themed select dropdown with a visible row label (egui's ComboBox is disallowed by CI).
fn pick(ui: &mut egui::Ui, label: &'static str, value: &mut String, options: &[(&'static str, &'static str)], tip: &'static str) -> bool {
    let entries: Vec<Entry<&'static str>> = options.iter().map(|(id, text)| Entry::new(*id, *text)).collect();
    let current = options.iter().find(|(id, _)| *id == value.as_str()).or_else(|| options.first()).map_or("", |(id, _)| *id);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label);
        let picked = Select::new(label, Bind::given(current), &entries).show(ui);
        if let Some(next) = picked.value().copied()
            && next != value.as_str()
        {
            *value = next.to_string();
            changed = true;
        }
        picked.response.on_hover_text(tip);
    });
    changed
}

fn clock(secs: f64) -> String {
    let secs = secs.max(0.0).round() as u64;
    if secs >= 3600 { format!("{:02}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60) } else { format!("{:02}:{:02}", secs / 60, secs % 60) }
}

/// Draws the dockable panel body. Recording runs in [`tick`], so closing the panel never stops it.
/// The mini bar is always at the top; expanding keeps it pinned and adds the details below.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let handle = Timelapse::handle(app);
    let r = lock(&handle);
    let mut toggle = false;
    let mut export = false;
    let mut watch = false;
    let mut reveal = false;
    let mut settings = false;
    let (name, frames, bytes) = r.session.as_ref().map_or((tl!("no session").to_string(), 0, 0), |s| (s.name.clone(), s.state.frame_count, s.bytes));
    let name = if name.chars().count() > 14 { format!("{}...", name.chars().take(12).collect::<String>()) } else { name };
    let clip = r.session.as_ref().map_or(0.0, |s| clip_seconds(&s.state, frames));
    let exporting = r.export.as_ref().is_some_and(|e| !lock_status(e).1);
    let exported_ok = r.export.as_ref().is_some_and(|e| {
        let s = lock_status(e);
        s.1 && s.2
    });
    let backlog = r.pending.len() + r.encoding + r.ready.len();

    ui.vertical(|ui| {
        // Data rows: icons keep the labels short, and the name truncates in a narrow dock.
        ui.horizontal(|ui| {
            let status_text = if r.recording { tl!("Recording") } else { tl!("Stopped") };
            Icon::new(IconSpec::svg(IconId::new(if r.recording { "circle_filled" } else { "circle" })))
                .label(status_text)
                .tone(if r.recording { Tone::Bad } else { Tone::Neutral })
                .show(ui)
                .on_hover_text(status_text);
            Icon::new(IconSpec::svg(IconId::new("file"))).show(ui);
            ui.label(RichText::new(name).color(t.text));
            if backlog >= 8 {
                let tone = if backlog >= 16 { Tone::Bad } else { Tone::Warn };
                let text = crate::i18n::fmt(
                    tl!("Capture is behind: {count} frames queued. Slow down or wait for the queue to drain."),
                    &[("count", &backlog.to_string())],
                );
                Icon::new(IconSpec::svg(IconId::new("warning"))).label(text.clone()).tone(tone).show(ui).on_hover_text(text);
            }
        });
        ui.horizontal(|ui| {
            Icon::new(IconSpec::svg(IconId::new("layers"))).show(ui);
            ui.label(RichText::new(frames.to_string()).color(t.text));
            ui.add_space(6.0);
            Icon::new(IconSpec::svg(IconId::new("image"))).show(ui);
            ui.label(RichText::new(human_size(bytes)).color(t.text));
            ui.add_space(6.0);
            Icon::new(IconSpec::svg(IconId::new("clock"))).show(ui);
            ui.label(RichText::new(clock(clip)).color(t.text));
        });

        // Action row: Export and Watch share one slot; Start flips Watch back to Export.
        ui.horizontal(|ui| {
            let (label, painted, icon) = if r.recording { (tl!("Stop"), tl!("Stop"), "pause") } else { (tl!("Start Recording"), tl!("Start"), "play") };
            let start = craft::ui::buttons::Button::new(label).painted(painted).icon(IconSpec::svg(IconId::new(icon))).show(ui);
            if start.response.on_hover_text(tl!("Start or stop recording. A frame is saved for each committed edit.")).clicked() {
                toggle = true;
            }
            let pending = r.has_pending_work();
            let ready = frames >= 2 && !exporting && !pending;
            ui.add_enabled_ui(ready, |ui| {
                let button = craft::ui::buttons::Button::new(tl!("Export")).icon(IconSpec::svg(IconId::new("image"))).show(ui);
                let response = if pending {
                    button.response.on_disabled_hover_text(tl!("Wait for the queued frames to finish."))
                } else {
                    button.response.on_hover_text(tl!("Render the video with the current settings."))
                };
                if response.clicked() {
                    export = true;
                }
            });
            if exported_ok {
                ui.add_enabled_ui(!exporting, |ui| {
                    let button = craft::ui::buttons::IconButton::new(craft::behavior::IconId::new("play")).label(tl!("Watch")).id_salt("timelapse-watch");
                    if button.show(ui).response.on_hover_text(tl!("Play the finished video.")).clicked() {
                        watch = true;
                    }
                });
            }
            ui.add_enabled_ui(r.session.is_some(), |ui| {
                let folder =
                    craft::ui::buttons::IconButton::new(craft::behavior::IconId::new("folder")).label(tl!("Open frames folder")).id_salt("timelapse-folder");
                if folder.show(ui).response.on_hover_text(tl!("Open the folder with frames, session.json and exports.")).clicked() {
                    reveal = true;
                }
            });
            let settings_button =
                craft::ui::buttons::IconButton::new(craft::behavior::IconId::new("settings")).label(tl!("Settings")).id_salt("timelapse-settings");
            if settings_button.show(ui).response.on_hover_text(tl!("Open the settings menu.")).clicked() {
                settings = true;
            }
        });

        // Export progress and completion stay visible without a separate expand step.
        if let Some(status) = &r.export {
            let (msg, done, ok, _) = lock_status(status).clone();
            ui.horizontal(|ui| {
                if done {
                    Icon::new(IconSpec::svg(IconId::new(if ok { "check" } else { "warning" }))).tone(if ok { Tone::Good } else { Tone::Bad }).show(ui);
                }
                ui.label(RichText::new(msg).color(if done && ok { t.text } else { t.text_dim }));
            });
        }
    });

    let recording_now = r.recording;
    let video = r.last_export_video.clone();
    let folder = r.session.as_ref().map(|s| s.folder.clone());
    drop(r);
    let ctx = ui.ctx().clone();
    // Dispatch through the one native command handler, so the panel and the shell use the same
    // action path. These ids stay denied to automation.
    if settings {
        let _ = crate::menus::invoke(app, &ctx, "timelapse.exportWorkbench", serde_json::json!({}));
    }
    if toggle {
        let _ = crate::menus::invoke(app, &ctx, MENU_ID, serde_json::json!({"record": !recording_now}));
    }
    if export {
        let _ = crate::menus::invoke(app, &ctx, MENU_ID, serde_json::json!({"export": true}));
    }
    if watch && let Some(video) = video {
        let video = video.to_string_lossy().into_owned();
        let opened = app.services.open_url.as_ref().map(|open| open(&video));
        if let Some(Err(e)) = opened {
            let message = crate::i18n::fmt(tl!("Could not open the video: {error}"), &[("error", &e)]);
            log::info!("{message}");
            crate::notices::error(app, message);
        }
    }
    if reveal && let Some(folder) = folder {
        let folder = folder.to_string_lossy().into_owned();
        let opened = app.services.open_url.as_ref().map(|open| open(&folder));
        if let Some(Err(e)) = opened {
            let message = crate::i18n::fmt(tl!("Could not open the folder: {error}"), &[("error", &e)]);
            log::info!("{message}");
            crate::notices::error(app, message);
        }
    }
}
