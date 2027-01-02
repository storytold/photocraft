//! Window › Timeline: the panel that creates and drives the document timeline. The registry shows `body` in the
//! dock. Track rows run `layer.select` and the other actions run the engine `timeline.*` commands: all registered
//! commands, so automation can do the same. Play runs on the panel's clock, which moves the playhead with
//! `timeline.setFrame`.

use craft::behavior::{IconId, OwnerClass, PointerButton, SelectionChange};
use craft::keymap::{Chord, Key};
use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::settings::Remembered;
use craft::theme::variant::Tone;
use craft::timeline::PlaybackClock;
use craft::timeline::time::{FrameRate, Tick, TimeRange};
#[cfg(test)]
use craft::timeline::ui::TransportWords;
use craft::timeline::ui::{TransportBar, TransportButton};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Gap, Props as _, Scroll, Show as _, ShowContainer as _, clicked};
use craft::ui::display::{Shade, Text};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::primitives::textures::{Priority, TextureState, ThumbRequest, ThumbnailOptions, Thumbnails, fit_rect};
use craft::ui::primitives::{IconSpec, paint_icon};
use craft::ui::runtime::commands::{CommandScope, focus_within};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::{focused_rec, keyboard_in_menu};
use craft::ui::runtime::frame::request_repaint_after;
use craft::ui::runtime::{keys, pointer};
use craft::ui::style::{DataColor, TypeRole};
use craft::ui::value_drag::Slider;
use photocraft_doc::{Document, LayerContent, LayerId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::layers_tree::{PhotoThumbs, adjustment_icon};
use crate::PhotocraftApp;

/// Scope key under which the panel menu's "Enable Timeline Shortcut Keys" option is remembered across launches.
const SHORTCUT_KEYS_SCOPE: &str = "photocraft.timeline.shortcutKeys";

/// Command scope wrapping [`body`]'s own controls so the dock group's tab strip stays outside shortcut-key capture.
const PANEL_SCOPE: CommandScope = CommandScope::new("timelinePanel");

/// Plain navigation keys that step the playhead while Timeline Shortcut Keys are enabled and focus sits in the panel.
const SHORTCUT_CHORDS: [Chord; 6] = [
    Chord::plain(Key::Right),
    Chord::plain(Key::PageDown),
    Chord::plain(Key::Left),
    Chord::plain(Key::PageUp),
    Chord::plain(Key::Home),
    Chord::plain(Key::End),
];

/// Timeline panel view state: the playback clock and shortcut-keys toggle. Whether the panel is open is the workspace's.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TimelineUi {
    /// Drives playback; the playhead follows its position while it runs.
    #[serde(skip)]
    clock: PlaybackClock,
    /// The document Play was pressed on, by its [`photocraft_engine::Session::document_serial`]. The clock is the app's,
    /// so playback ends when another document is the active one, also a copy of the closed one opened again: it would
    /// move that document's playhead.
    #[serde(skip)]
    doc: Option<u64>,
    /// Whether arrow, Page, Home and End keys step the playhead while the panel has focus. Off by default.
    #[serde(default)]
    pub shortcut_keys: bool,
    /// A component id rendered inside [`body`], used to invalidate the panel's memoized view when the panel menu
    /// toggles `shortcut_keys`.
    #[serde(skip)]
    body_owner: Option<egui::Id>,
}

/// `PlaybackClock` has no equality; two states are equal when both play or both are stopped and their options match.
impl PartialEq for TimelineUi {
    fn eq(&self, other: &Self) -> bool {
        self.playing() == other.playing() && self.shortcut_keys == other.shortcut_keys
    }
}

/// Whether "Enable Timeline Shortcut Keys" is on. Reads only the in-memory field, which [`restore_shortcut_keys`] fills
/// at startup, so the per-frame command states never touch the settings.
pub(crate) fn shortcut_keys(app: &PhotocraftApp) -> bool {
    app.ui.timeline.shortcut_keys
}

/// Loads the remembered "Enable Timeline Shortcut Keys" choice once, when the app is built and its host is available.
pub(crate) fn restore_shortcut_keys(app: &mut PhotocraftApp) {
    if let Some(on) = Remembered::<bool>::new(SHORTCUT_KEYS_SCOPE).recall(app.framework.host()) {
        app.ui.timeline.shortcut_keys = on;
    }
}

/// Sets "Enable Timeline Shortcut Keys", remembers it for future launches, and invalidates the panel's memoized body.
pub(crate) fn set_shortcut_keys(app: &mut PhotocraftApp, ctx: &egui::Context, on: bool) {
    app.ui.timeline.shortcut_keys = on;
    Remembered::<bool>::new(SHORTCUT_KEYS_SCOPE).store(app.framework.host(), &on);
    if let Some(owner) = app.ui.timeline.body_owner {
        craft::ui::runtime::invalidate_owner(ctx, owner);
    }
}

fn shortcut_owner() -> egui::Id {
    egui::Id::unique("photocraft-timeline-shortcut-keys")
}

fn shortcut_scope_id(ui: &egui::Ui) -> Option<egui::Id> {
    Env::of(ui).view().command_chain().innermost(PANEL_SCOPE.name())
}

fn menu_or_popup_open(ctx: &egui::Context) -> bool {
    ctx.any_popup_open() || craft::ui::menu::bar::is_open(ctx) || keyboard_in_menu(ctx)
}

fn text_or_recorder_focused(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || focused_rec(ctx).is_some_and(|rec| rec.stop.text || matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
}

/// Claims and handles timeline shortcut keys when enabled and focus lies inside the panel (excluding text fields,
/// shortcut recorders, open menus/popups, dialogs, active jobs, and clicks landing outside the panel).
fn handle_shortcut_keys(app: &mut PhotocraftApp, ui: &egui::Ui, created: bool, held: bool, duration: i64, now: f64) -> Option<i64> {
    let ctx = ui.ctx().clone();
    if ui.is_sizing_pass() || craft::ui::runtime::measure::active(&ctx) || !created || held || !shortcut_keys(app) {
        return None;
    }
    let focused_here = shortcut_scope_id(ui).is_some_and(|scope| focus_within(&ctx, scope));
    if !focused_here || menu_or_popup_open(&ctx) || text_or_recorder_focused(&ctx) {
        return None;
    }
    let body_rect = ui.max_rect();
    if pointer::press_state(&ctx).press.is_some_and(|press| press.button == PointerButton::Primary && !body_rect.contains(press.origin)) {
        ctx.request_repaint();
        return None;
    }
    let owner = shortcut_owner();
    let mut acted = false;
    let last_frame = duration.max(1).saturating_sub(1) as u64;
    while let Some((chord, _)) = keys::take_first_claimed_placed(&ctx, owner, &SHORTCUT_CHORDS) {
        let (cmd, params) = match chord.key {
            Key::Right | Key::PageDown => ("timeline.nextFrame", json!({})),
            Key::Left | Key::PageUp => ("timeline.previousFrame", json!({})),
            Key::Home => ("timeline.setFrame", json!({ "frame": 0 })),
            Key::End => ("timeline.setFrame", json!({ "frame": last_frame })),
            _ => continue,
        };
        app.ui.timeline.clock.stop(now);
        let _ = app.run(cmd, params);
        acted = true;
    }
    for &chord in &SHORTCUT_CHORDS {
        keys::capture(&ctx, owner, chord);
    }
    if keys::keyed(&ctx) {
        ctx.request_repaint();
    }
    acted.then(|| app.session.active().and_then(|d| d.doc.timeline.as_ref()).map(|tl| tl.current as i64)).flatten()
}

impl TimelineUi {
    /// Whether playback runs.
    pub fn playing(&self) -> bool {
        self.clock.is_playing()
    }
}

/// Stops playback with the playhead at the frame the active document shows. For a stop that comes from outside
/// the body (the panel closing, a question that is judged against the document's revision opening), where no frame
/// time is at hand.
pub(crate) fn stop(app: &mut PhotocraftApp) {
    let at = playhead(app);
    app.ui.timeline.clock.halt(at);
}

/// Starts playback again from the frame the active document shows, as a press on Play does. For a question that
/// [`stop`]ped it and was answered without a change. Nothing happens while playback runs or when the active document has
/// no timeline.
pub(crate) fn resume(app: &mut PhotocraftApp, now: f64) {
    if app.ui.timeline.playing() || app.session.active().and_then(|d| d.doc.timeline.as_ref()).is_none() {
        return;
    }
    let from = playhead(app);
    app.ui.timeline.clock.play(now, from, 1.0, true);
}

/// The frame the active document's timeline shows, as a time; the start without a timeline.
fn playhead(app: &PhotocraftApp) -> Tick {
    app.session.active().and_then(|d| d.doc.timeline.as_ref()).map_or(Tick(0), |tl| FrameRate::from_f64(f64::from(tl.fps)).tick_of(tl.current as i64))
}

/// Ends the preroll a press on Play starts, so the clock runs from `now`.
#[cfg(test)]
pub(crate) fn end_preroll(app: &mut PhotocraftApp, now: f64) {
    app.ui.timeline.clock.step(now, true);
}

/// The transport row keeps the frame steps on either side of Play/Pause.
fn buttons() -> [TransportButton; 5] {
    [
        TransportButton::custom("first", IconId::new("chevrons_left"), tl!("Go to first frame")),
        TransportButton::StepBack,
        TransportButton::PlayStop,
        TransportButton::StepForward,
        TransportButton::custom("stop", IconId::new("square"), "Stop"),
    ]
}

/// The `timeline` panel body. While the active document has no timeline, it scrolls vertically, so a group too short
/// for it still reaches the create button under the controls.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let draw = |app: &mut PhotocraftApp, ui: &mut egui::Ui| {
        if app.session.active().is_some_and(|d| d.doc.timeline.is_none()) {
            // The stack's scroll, unlike egui's, gets the wheel in the dock's memoized body. The panel's own spacing keeps
            // the controls where the created timeline has them.
            let spacing = ui.spacing().item_spacing;
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                ui.spacing_mut().item_spacing = spacing;
                contents(app, ui);
            });
        } else {
            contents(app, ui);
        }
    };
    if shortcut_scope_id(ui).is_some() {
        draw(app, ui);
    } else {
        let spacing = ui.spacing().item_spacing;
        Stack::new().fill().gap(Gap::None).command_scope(PANEL_SCOPE).show(ui, |ui, _| {
            ui.spacing_mut().item_spacing = spacing;
            draw(app, ui);
        });
    }
}

/// What [`body`] shows.
fn contents(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let now = ui.ctx().input(|i| i.time);
    if app.session.active().is_none() {
        app.ui.timeline.clock.stop(now);
        let _ = Notice::new(Tone::Neutral, tl!("Open a document to use the timeline.")).layout(NoticeLayout::Centred).show(ui);
        return;
    }
    let tl = app.session.active().and_then(|d| d.doc.timeline.clone());
    let mut act: Option<(&'static str, Value)> = None;
    let created = tl.is_some();
    // Reserve the same places for transport and scrubber as the initial timeline. No command sees this placeholder, and
    // its numbers are not shown: its readouts only take their space, and the scrubber has no frames to span.
    let mut tl = tl.unwrap_or_else(|| photocraft_doc::Timeline::new(150, 30.0));

    let doc = app.session.active().and_then(|d| app.session.document_serial(d.doc.id));
    if app.ui.timeline.playing() && app.ui.timeline.doc != doc {
        stop(app);
    }
    let rate = FrameRate::from_f64(f64::from(tl.fps));
    let duration = tl.duration as i64;
    let current = tl.current as i64;
    // A playhead that moves under a running job makes the document another one, and the job's result is discarded; a
    // prompt that asked about the document as it was refuses its answer the same way. Playback waits for both on the
    // playhead's frame.
    let held = app.session.active_job().is_some() || app.dialog_open();
    let clock = &mut app.ui.timeline.clock;
    if created {
        clock.set_loop(Some(TimeRange::new(Tick(0), rate.tick_of(duration.max(1)))));
    } else {
        clock.stop(now);
    }

    // Playback: the playhead follows the clock; the next pass is asked for at the next frame boundary.
    let mut frame_from_clock = None;
    if clock.is_playing() {
        // Play starts the clock waiting for its first frames. PhotoCraft has none to wait for, so the step ends the wait.
        let _ = clock.step(now, true);
        if held {
            // The clock waits with the playhead, so playback goes on from this frame and does not jump ahead.
            clock.seek(now, rate.tick_of(current));
        }
        let at = clock.position(now);
        let frame = rate.frame_at(at);
        if frame != current {
            frame_from_clock = Some(frame);
        }
        request_repaint_after(ui.ctx(), rate.tick_of(frame + 1).saturating_sub(at).seconds());
    }
    if let Some(frame) = frame_from_clock {
        let _ = app.run("timeline.setFrame", json!({ "frame": frame as u64 }));
    }
    let current = frame_from_clock.unwrap_or(current);
    let current = handle_shortcut_keys(app, ui, created, held, duration, now).unwrap_or(current);
    // The rows below show the frame the playhead is on now, not the one before the clock or shortcut key moved it.
    tl.current = current.max(0) as usize;

    let playing = app.ui.timeline.playing();
    let mut stop = false;
    let mut toggle = false;
    let buttons = buttons();
    Row::new().enabled(created).fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let bar = TransportBar::new(tl!("Transport"), &buttons).playing(playing).editable(false).show(ui);
            app.ui.timeline.body_owner = Some(bar.response.id);
            match bar.pressed {
                Some(TransportButton::PlayStop) => toggle = true,
                Some(TransportButton::Custom { id, .. }) if (id == "first" && !held) || id == "stop" => {
                    if id == "first" || !playing {
                        act = Some(("timeline.setFrame", json!({ "frame": 0 })));
                    }
                    stop = true;
                }
                Some(TransportButton::StepBack) => {
                    stop = true;
                    act = Some(("timeline.previousFrame", json!({})));
                }
                Some(TransportButton::StepForward) => {
                    stop = true;
                    act = Some(("timeline.nextFrame", json!({})));
                }
                _ => {}
            }
            if !created {
                // Neither painted nor in the accessibility tree; the space stays.
                ui.set_invisible();
            }
            let shown =
                crate::i18n::fmt(crate::i18n::t("Frame {current} / {total}"), &[("current", &(current + 1).to_string()), ("total", &tl.duration.to_string())]);
            Text::new(shown).role(TypeRole::Mono).show(ui);
            Text::new(format!("{:.2}s", tl.time())).role(TypeRole::Mono).shade(Shade::Muted).show(ui);
        });
        Row::new().show(ui, |ui, _| {
            if clicked(&IconButton::new(IconId::new("trash")).label(tl!("Delete Timeline")).tooltip(tl!("Delete Timeline")).show(ui)) {
                stop = true;
                act = Some(("timeline.delete", json!({})));
            }
            if !created {
                ui.set_invisible();
            }
            Text::new(format!("{:.0} fps", tl.fps)).shade(Shade::Muted).show(ui);
        });
    });

    // Scrubber: the playhead across the duration.
    if duration > 1 {
        let last = if created { (duration - 1) as f64 } else { 1.0 };
        let slid = Slider::new(Bind::given(current as f64), 0.0..=last).enabled(created).step(1.0).label(tl!("Playhead")).show(ui);
        if slid.events.began() {
            stop = true;
        }
        if let Some(value) = slid.value().copied() {
            stop = true;
            act = Some(("timeline.setFrame", json!({ "frame": value.round() as u64 })));
        }
    }

    if !created {
        let refused = app.session.disabled_reason("timeline.create");
        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if clicked(&Button::new(tl!("Create Video Timeline")).enabled(refused.is_none()).show(ui)) {
                    act = Some(("timeline.create", json!({ "duration": 150, "fps": 30.0 })));
                }
                let note = refused.as_deref().map_or(tl!("150 frames @ 30 fps"), |why| tl!(why)).to_owned();
                Text::new(note).shade(Shade::Muted).show(ui);
            });
        });
        if let Some((cmd, p)) = act {
            let _ = app.run(cmd, p);
        }
        return;
    }

    track_rows(app, ui, tl.duration, current.max(0) as usize);

    if stop {
        app.ui.timeline.clock.stop(now);
    } else if toggle {
        app.ui.timeline.clock.toggle(now, rate.tick_of(current));
        app.ui.timeline.doc = doc;
    }
    if let Some((cmd, p)) = act {
        let _ = app.run(cmd, p);
    }
}

#[cfg(test)]
#[path = "timeline_empty_state_tests.rs"]
mod timeline_empty_state_tests;

#[cfg(test)]
#[path = "timeline_shortcut_keys_tests.rs"]
mod timeline_shortcut_keys_tests;

/// Height of a track row, in points.
const TRACK_HEIGHT: f32 = 22.0;
/// Width of the track-name column, in points.
const TRACK_NAME_WIDTH: f32 = 120.0;

#[cfg(test)]
#[path = "timeline_selection_sync_tests.rs"]
mod timeline_selection_sync_tests;

/// Each video track selects its layer. The audio track has no layer and remains read-only.
fn track_rows(app: &mut PhotocraftApp, ui: &mut egui::Ui, duration: usize, current: usize) {
    let Some(state) = app.session.active() else { return };
    let tokens = crate::theme::Tokens::get(ui.ctx());
    let pictures = ClipPictures::new(app, ui, &state.doc);
    let mut picked = None;
    for track in photocraft_doc::layer_tracks(&state.doc) {
        let first = track.clip_start + 1;
        let last = track.clip_start + track.clip_len;
        let described = crate::i18n::fmt(
            crate::i18n::t("{name}: clip from frame {first} to {last}"),
            &[("name", &track.name), ("first", &first.to_string()), ("last", &last.to_string())],
        );
        let clip = Clip { frames: (track.clip_start, track.clip_len), layer: track.layer, pictures: &pictures, selected: state.is_layer_selected(track.layer) };
        if track_row(ui, &tokens, &track.name, &described, Some(clip), duration, current) {
            picked = Some(track.layer);
        }
    }
    let audio = tl!("Audio Track");
    let described = crate::i18n::fmt(crate::i18n::t("{name}: no clips"), &[("name", audio)]);
    track_row(ui, &tokens, audio, &described, None, duration, current);
    if let Some(layer) = picked {
        let mods = ui.input(|i| i.modifiers);
        let mode = if mods.shift {
            "range"
        } else if mods.command || mods.ctrl {
            "toggle"
        } else {
            "replace"
        };
        // As a Layers row click does: an open text edit commits first (#19595), and a click that leaves a colour or
        // alpha channel targets the whole layer again (#29031).
        if app.ui.text_edit.is_some() {
            // A range is decided by its members, as the Layers panel's `layers` list is, so they are worked out before
            // `layer.select` moves the selection.
            let members = match (mode, app.session.active()) {
                ("range", Some(st)) => range_members(st, layer),
                _ => vec![layer.0],
            };
            crate::type_tool::commit_before_selecting(app, &members, mode == "toggle");
        }
        let before = app.session.active().map(|st| st.selected_layers().to_vec()).unwrap_or_default();
        // A click on one layer takes the mask target as a plain click on its Layers row does.
        let single = match mode {
            "replace" => true,
            "range" => app.session.active().is_some_and(|st| range_members(st, layer) == [layer.0]),
            _ => false,
        };
        let was_active = app.session.active().is_some_and(|st| st.active_layer == Some(layer));
        let targets = if single { super::layers_events::track_click_actions(app, layer, was_active, mode == "replace") } else { Vec::new() };
        let revealed = crate::layer_reveal::mark(app);
        let _ = app.run("layer.select", json!({"layer": layer.0, "mode": mode}));
        crate::layer_reveal::file(app, revealed);
        let change = match mode {
            "toggle" => SelectionChange::Toggle(layer),
            _ => SelectionChange::Set(app.session.active().map(|st| st.selected_layers().to_vec()).unwrap_or_default()),
        };
        if app.session.active().is_some_and(|st| super::layers_events::click_targets_composite_from(st, &before, &change)) {
            let _ = app.run("channel.target", json!({"channel": "composite"}));
        }
        super::layers_events::run_actions(app, ui.ctx(), targets);
    }
}

/// What a track's clip shows: its first frame and its length, and the picture of its layer.
struct Clip<'a> {
    frames: (usize, usize),
    layer: LayerId,
    pictures: &'a ClipPictures<'a>,
    selected: bool,
}

/// The pictures at the left end of the clips (#32239): the Layers panel's, at the clip's size.
struct ClipPictures<'a> {
    doc: &'a Document,
    source: PhotoThumbs<'a>,
    store: Thumbnails<LayerThumb<LayerId>>,
    contents: ThumbContents,
    env: Env,
}

impl<'a> ClipPictures<'a> {
    fn new(app: &'a PhotocraftApp, ui: &egui::Ui, doc: &'a Document) -> Self {
        Self {
            doc,
            source: PhotoThumbs::without_fit_box(app, doc),
            store: Thumbnails::in_context(ui.ctx(), "photocraft-timeline-clip-thumbs", ThumbnailOptions::new()),
            contents: super::layers_panel_ui::thumbnail_contents(app),
            env: Env::of(ui),
        }
    }

    /// Paints the picture of `layer` in `rect`. A layer without pixels of its own shows on a tile what its Layers panel row
    /// shows: the adjustment's icon, or the icon of its kind.
    fn paint(&self, painter: &egui::Painter, t: &crate::theme::Tokens, layer: LayerId, rect: egui::Rect) {
        let request = ThumbRequest::for_cell(rect.width(), painter.ctx().pixels_per_point());
        let key = LayerThumb::pixels(layer, self.contents);
        let state = self.store.state(painter.ctx(), &self.source, &key, &request, Priority::VISIBLE);
        if let Some(picture) = state.shown() {
            let size = egui::vec2(picture.size.width as f32, picture.size.height as f32);
            painter.image(picture.id, fit_rect(rect, size), picture.uv(), egui::Color32::WHITE);
            return;
        }
        if state != TextureState::Empty {
            return;
        }
        painter.rect_filled(rect, 0.0, t.field);
        if let Some(icon) = self.doc.layer(layer).and_then(row_icon) {
            let spec = IconSpec::svg(icon).data_color(DataColor::new(t.text));
            paint_icon(painter, &self.env.tokens, self.env.direction, rect.shrink(1.0), &spec);
        }
    }
}

/// The icon a layer without a picture has in its Layers panel row: `kind_icon` of craft's Layers panel, by the kinds the panel
/// gives the layers.
fn row_icon(layer: &photocraft_doc::Layer) -> Option<IconId> {
    if layer.frame.is_some() {
        return Some(IconId::new("frame_placeholder"));
    }
    if layer.artboard().is_some() {
        return Some(IconId::new("artboard"));
    }
    let kind = match &layer.content {
        LayerContent::Raster(_) => return None,
        LayerContent::Adjustment(adjustment) => return Some(adjustment_icon(adjustment).unwrap_or(IconId::new("adjustment_layer"))),
        LayerContent::Filter(_) => "adjustment_layer",
        LayerContent::Group(_) => "folder",
        LayerContent::Fill(_) => "paint_bucket",
        LayerContent::Text(_) => "text",
        LayerContent::Shape(_) => "rectangle",
        LayerContent::Smart(_) => "image",
    };
    Some(IconId::new(kind))
}

/// The relative luminance of an opaque colour.
fn luminance(color: egui::Color32) -> f32 {
    let [r, g, b, _] = egui::Rgba::from(color).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The colour of the name on a clip: of the theme's two text colours the one easier to read there.
fn clip_text(t: &crate::theme::Tokens) -> egui::Color32 {
    let clip = t.field.blend(t.accent_soft);
    if contrast(t.accent_text, clip) > contrast(t.text, clip) { t.accent_text } else { t.text }
}

/// The layers a `layer.select` range click on `id` selects, as the engine takes them: from the anchor (else the active
/// layer, else `id`) to `id` in the Layers panel's order, whose closed groups hide their children, and the whole visual
/// order when either end is hidden that way.
fn range_members(st: &photocraft_engine::DocState, id: photocraft_doc::LayerId) -> Vec<u64> {
    fn order(layers: &[photocraft_doc::Layer], include_collapsed: bool, out: &mut Vec<photocraft_doc::LayerId>) {
        for layer in layers.iter().rev() {
            out.push(layer.id);
            if let photocraft_doc::LayerContent::Group(group) = &layer.content
                && (group.expanded || include_collapsed)
            {
                order(&group.children, include_collapsed, out);
            }
        }
    }
    let anchor = st.layer_anchor.filter(|a| st.doc.layer(*a).is_some()).or(st.active_layer).unwrap_or(id);
    let mut rows = Vec::new();
    order(&st.doc.layers, false, &mut rows);
    if !rows.contains(&anchor) || !rows.contains(&id) {
        rows.clear();
        order(&st.doc.layers, true, &mut rows);
    }
    let (a, b) = (rows.iter().position(|x| *x == anchor).unwrap_or(0), rows.iter().position(|x| *x == id).unwrap_or(0));
    rows.get(a.min(b)..=a.max(b)).map_or_else(|| vec![id.0], |range| range.iter().map(|l| l.0).collect())
}

/// The colour of a selected track's name: the theme's text or accent text, whichever reads better on the selection
/// fill over the panel. Classic's fill is navy under black text, and Light's accent text is faint on its grey.
fn selected_name_color(t: &crate::theme::Tokens) -> egui::Color32 {
    let fill = craft::theme::Rgba::from(t.card.blend(t.accent_soft));
    let ratio = |ink: egui::Color32| craft::theme::contrast_ratio(craft::theme::Rgba::from(ink), fill);
    if ratio(t.accent_text) > ratio(t.text) { t.accent_text } else { t.text }
}

/// The name and lane share one focus target. A video clip carries its start, length and layer selection.
fn track_row(ui: &mut egui::Ui, t: &crate::theme::Tokens, name: &str, described: &str, clip: Option<Clip<'_>>, duration: usize, current: usize) -> bool {
    let sense = if clip.is_some() { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TRACK_HEIGHT), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, described));
    let selected = clip.as_ref().is_some_and(|clip| clip.selected);
    if clip.is_some() {
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_selected(selected));
    }
    let activated = clip.is_some() && response.clicked();
    if !ui.is_rect_visible(rect) {
        return activated;
    }
    let painter = ui.painter_at(rect);
    let split = (rect.left() + TRACK_NAME_WIDTH).min(rect.right());
    let name_rect = egui::Rect::from_min_max(rect.min, egui::pos2(split, rect.bottom()));
    let lane = egui::Rect::from_min_max(egui::pos2(split, rect.top() + 1.0), egui::pos2(rect.right(), rect.bottom() - 1.0));
    let font = egui::TextStyle::Body.resolve(ui.style());
    let (font, ink) = if selected {
        painter.rect_filled(name_rect, t.radius_sm, t.accent_soft);
        (crate::theme::semibold(font.size), selected_name_color(t))
    } else {
        (font, t.text)
    };
    let galley = painter.layout_no_wrap(name.to_owned(), font, ink);
    painter.with_clip_rect(name_rect.shrink2(egui::vec2(4.0, 0.0))).galley(
        egui::pos2(name_rect.left() + 4.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    painter.rect_filled(lane, t.radius_sm, t.field);
    let frames = duration.max(1) as f32;
    let x_of = |frame: usize| lane.left() + lane.width() * (frame as f32 / frames).min(1.0);
    if let Some(Clip { frames: (start, len), layer, pictures, .. }) = clip {
        let clip_rect = egui::Rect::from_min_max(egui::pos2(x_of(start), lane.top() + 2.0), egui::pos2(x_of(start + len), lane.bottom() - 2.0));
        painter.rect_filled(clip_rect, t.radius_sm, t.accent_soft);
        let stroke = if selected { egui::Stroke::new(2.0, t.accent) } else { egui::Stroke::new(1.0, t.accent_border) };
        painter.rect_stroke(clip_rect, t.radius_sm, stroke, egui::StrokeKind::Inside);
        let inside = clip_rect.intersect(lane).shrink(2.0);
        let picture = egui::Rect::from_min_size(inside.min, egui::Vec2::splat(inside.height()));
        let mut text_left = inside.left() + 2.0;
        // A clip too narrow for the picture shows none.
        if inside.contains_rect(picture) {
            pictures.paint(&painter, t, layer, picture);
            text_left = picture.right() + 4.0;
        }
        let room = egui::Rect::from_min_max(egui::pos2(text_left, clip_rect.top()), egui::pos2(inside.right(), clip_rect.bottom()));
        if room.is_positive() {
            let galley = painter.layout_no_wrap(name.to_owned(), egui::TextStyle::Small.resolve(ui.style()), clip_text(t));
            let at = egui::pos2(room.left(), room.center().y - galley.size().y / 2.0);
            painter.with_clip_rect(room.intersect(painter.clip_rect())).galley(at, galley, clip_text(t));
        }
    }
    let x = x_of(current) + lane.width() / frames / 2.0;
    painter.vline(x, lane.y_range(), egui::Stroke::new(1.0, t.accent));
    if response.has_focus() {
        painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.text), egui::StrokeKind::Inside);
    }
    activated
}

#[cfg(test)]
#[path = "timeline_clip_bar_tests.rs"]
mod timeline_clip_bar_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;
    use egui_kittest::{Harness, kittest::NodeT as _, kittest::Queryable};

    fn frame(h: &Harness<'static, Box<PhotocraftApp>>) -> u64 {
        h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current as u64
    }

    /// Starts playback with the Play button, so the clock starts from the playhead's frame.
    fn play(h: &mut Harness<'static, Box<PhotocraftApp>>) {
        h.get_by_label(TransportWords::default().play_stop.as_str()).click();
        h.run_steps(2);
        assert!(h.state().ui.timeline.playing());
    }

    #[test]
    fn stop_step_and_scrub_pause_playback_and_second_stop_rewinds() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
        app.run("timeline.create", json!({"duration": 10, "fps": 30.0})).unwrap();
        let mut h =
            Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(0.001).build_ui_state(|ui, app| body(app, ui), app);
        h.run_steps(2);

        // The Play button starts playback.
        play(&mut h);

        // The first Stop pauses; a second one rewinds to frame 0.
        h.get_by_label("Stop").click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "first Stop pauses playback");
        h.state_mut().run("timeline.setFrame", json!({"frame": 5})).unwrap();
        h.run_steps(1);
        assert_eq!(frame(&h), 5, "a stopped clock leaves the playhead alone");
        h.get_by_label("Stop").click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing());
        assert_eq!(frame(&h), 0);

        // The frame steps pause playback.
        let words = TransportWords::default();
        play(&mut h);
        h.get_by_label(words.step_forward.as_str()).click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "Next frame pauses playback");
        assert_eq!(frame(&h), 1);
        play(&mut h);
        h.get_by_label(words.step_back.as_str()).click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "Previous frame pauses playback");
        assert_eq!(frame(&h), 0);

        // Scrubbing the playhead pauses playback and moves the frame.
        play(&mut h);
        let slider = h.get_by_role(egui::accesskit::Role::Slider).rect();
        let target = egui::pos2(slider.right() - 8.0, slider.center().y);
        h.event(egui::Event::PointerMoved(target));
        h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "scrubbing pauses playback");
        assert!(frame(&h) > 0);

        let first = "Go to first frame";
        let order = [first, words.step_back.as_str(), words.play_stop.as_str(), words.step_forward.as_str(), "Stop"];
        assert!(order.map(|label| h.get_by_label(label).rect().center().x).is_sorted());
        let steps = h.state().session.active().unwrap().history.entries().len();
        play(&mut h);
        h.get_by_label(first).focus();
        h.run_steps(2);
        assert_ne!(frame(&h), 0);
        h.key_press(egui::Key::Space);
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing());
        assert_eq!(frame(&h), 0);
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps);
    }

    /// The panel over a document with a timeline of 100 frames at 10 fps, playing, each pass `dt` seconds after the
    /// one before.
    fn playing_panel(dt: f32) -> Harness<'static, Box<PhotocraftApp>> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
        app.run("timeline.create", json!({"duration": 100, "fps": 10.0})).unwrap();
        let mut h =
            Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(dt).build_ui_state(|ui, app| body(app, ui), app);
        h.run_steps(2);
        play(&mut h);
        h
    }

    /// The playhead's frame after each of `passes` passes.
    fn watch(h: &mut Harness<'static, Box<PhotocraftApp>>, passes: usize) -> Vec<u64> {
        (0..passes)
            .map(|_| {
                h.step();
                frame(h)
            })
            .collect()
    }

    /// Play left the clock waiting for frames and nothing ended the wait, so the playhead never left its frame.
    #[test]
    fn playback_moves_the_playhead_forward() {
        // A tenth of a frame per pass.
        let mut h = playing_panel(0.01);
        let before = frame(&h);
        let seen = watch(&mut h, 60);
        assert!(h.state().ui.timeline.playing());
        assert!(frame(&h) > before, "the playhead moved on from frame {before}: {seen:?}");
        assert!(seen.windows(2).all(|pair| pair[1] == pair[0] || pair[1] == pair[0] + 1), "one frame at a time while the passes keep up: {seen:?}");
    }

    /// A pass that comes late skips the frames it missed instead of slowing playback down, and at the timeline's end
    /// the playhead goes back to its start.
    #[test]
    fn late_passes_skip_frames_and_playback_wraps_at_the_end() {
        // Three frames per pass.
        let mut h = playing_panel(0.3);
        let seen = watch(&mut h, 6);
        assert!(seen.windows(2).all(|pair| pair[1] > pair[0] + 1), "frames are skipped: {seen:?}");
        // Longer than the timeline.
        let seen = watch(&mut h, 40);
        assert!(seen.windows(2).any(|pair| pair[1] < pair[0]), "the playhead went back to the start: {seen:?}");
        assert!(h.state().ui.timeline.playing(), "and playback goes on");
    }

    /// The clock is the app's, not the document's: started on one document, it moved the playhead of whichever
    /// document was the active one.
    #[test]
    fn playback_ends_when_another_document_is_the_active_one() {
        let mut h = playing_panel(0.05);
        watch(&mut h, 6);
        let app = h.state_mut();
        app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
        app.run("timeline.create", json!({"duration": 100, "fps": 10.0})).unwrap();
        app.run("timeline.setFrame", json!({"frame": 40})).unwrap();
        let before = frame(&h);
        let seen = watch(&mut h, 12);
        assert!(seen.iter().all(|at| *at == before), "the other document's playhead stays where it is: {seen:?}");
        assert!(!h.state().ui.timeline.playing(), "and nothing plays");
    }

    /// The same document closed and opened again between two passes keeps its id, but it is not the one Play was
    /// pressed on.
    #[test]
    fn playback_ends_when_the_document_is_closed_and_opened_again() {
        let mut h = playing_panel(0.05);
        watch(&mut h, 6);
        let app = h.state_mut();
        let doc = (*app.session.active().unwrap().doc).clone();
        let index = app.session.documents().iter().position(|d| d.doc.id == doc.id).unwrap();
        app.session.close(index);
        app.session.add_document(doc, None);
        let before = frame(&h);
        let seen = watch(&mut h, 12);
        assert!(seen.iter().all(|at| *at == before), "the opened document's playhead stays where it is: {seen:?}");
        assert!(!h.state().ui.timeline.playing(), "and nothing plays");
    }

    /// A playhead that moves under a running job (a filter that takes a while) changes the document the job works on,
    /// and its result is discarded: playback waits for the job on the playhead's frame and goes on from there.
    #[test]
    fn playback_waits_for_a_job_on_the_document_and_goes_on_after_it() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        // Half a frame per pass.
        let mut h = playing_panel(0.05);
        watch(&mut h, 6);
        let gate = Arc::new(AtomicBool::new(false));
        let open = Arc::clone(&gate);
        let work = move |job: &photocraft_engine::jobs::JobCtx| {
            while !open.load(Ordering::Relaxed) {
                job.check()?;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(())
        };
        let started = h.state_mut().session.start_job("test.hold", json!({}), "Held Job", true, work, |_, ()| Ok(json!({"applied": true}))).unwrap();
        let photocraft_engine::jobs::Started::Job(job) = started else { panic!("the job ran inline") };

        let before = frame(&h);
        h.get_by_label("Go to first frame").click();
        let during = watch(&mut h, 12);
        gate.store(true, Ordering::Relaxed);
        assert!(during.iter().all(|at| *at == before), "the playhead waits for the job: {during:?}");
        assert!(h.state().ui.timeline.playing(), "and the timeline still plays");

        assert_eq!(h.state_mut().session.wait_job(job).unwrap()["applied"], true, "the job's result applies");
        let after = watch(&mut h, 12);
        assert!(after[0] <= before + 1, "playback goes on from the frame it waited on: {after:?}");
        assert!(after.last().is_some_and(|at| *at > before), "and moves on: {after:?}");
    }

    /// A prompt asks about the document as it is and refuses its answer once the document changed: under an open dialog
    /// the playhead waits, and playback goes on from its frame when the dialog has closed.
    #[test]
    fn playback_waits_under_an_open_dialog_and_goes_on_after_it() {
        use craft::ui::dialog::{PromptKind, StandardPrompt};
        let mut h = playing_panel(0.05);
        watch(&mut h, 6);
        let ctx = h.state().ctx().clone();
        let id = h.state_mut().framework.dialogs.open(StandardPrompt::new(PromptKind::TrashMask));

        let before = frame(&h);
        let during = watch(&mut h, 12);
        assert!(during.iter().all(|at| *at == before), "the playhead waits under the dialog: {during:?}");
        assert!(h.state().ui.timeline.playing(), "and the timeline still plays");

        h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
        let after = watch(&mut h, 12);
        assert!(after[0] <= before + 1, "playback goes on from the frame it waited on: {after:?}");
        assert!(after.last().is_some_and(|at| *at > before), "and moves on: {after:?}");
    }

    /// #32230: in a mode without layers the button is off, and the text under it says why.
    #[test]
    fn the_create_button_is_off_in_a_mode_without_layers() {
        let panel = |indexed: bool| {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
            if indexed {
                app.run("image.mode.indexedColor", json!({"palette": "exact"})).unwrap();
            }
            let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(|ui, app| body(app, ui), app);
            h.run_steps(2);
            h
        };
        for indexed in [false, true] {
            let mut h = panel(indexed);
            assert_eq!(h.get_by_label("Create Video Timeline").accesskit_node().is_disabled(), indexed);
            assert_eq!(h.query_by_label_contains("unavailable in Indexed Color mode").is_some(), indexed);
            h.get_by_label("Create Video Timeline").click();
            h.run_steps(2);
            assert_eq!(h.state().session.active().unwrap().doc.timeline.is_some(), !indexed);
        }
    }

    /// #18171: the panel lists a track per layer and the audio track, never one for the Background; Layer from
    /// Background adds the converted layer's track below the others.
    #[test]
    fn tracks_list_the_layers_without_the_background() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
        app.run("timeline.create", json!({})).unwrap();
        let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(|ui, app| body(app, ui), app);
        h.run_steps(2);
        let rows = |h: &Harness<'static, Box<PhotocraftApp>>| -> Vec<String> {
            h.query_all_by_role(egui::accesskit::Role::ListItem).filter_map(|n| n.accesskit_node().label()).collect()
        };
        let before = rows(&h);
        assert!(before.iter().any(|l| l.starts_with("Top:")) && before.iter().any(|l| l.starts_with("Audio Track:")), "{before:?}");
        assert!(!before.iter().any(|l| l.starts_with("Background")), "no track for the Background: {before:?}");
        h.state_mut().run("layer.new.layerFromBackground", json!({})).unwrap();
        h.run_steps(2);
        let after = rows(&h);
        let at = |name: &str| after.iter().position(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no {name} row: {after:?}"));
        assert!(at("Top:") < at("Layer 0:") && at("Layer 0:") < at("Audio Track:"), "{after:?}");
    }
}
