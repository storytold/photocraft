//! Window › Recent Brushes: the pinned brush presets, then the ones used last. A star pins a brush, which then keeps
//! its place and leaves the recent ones. Both lists are in the preferences (`Preferences::pinned_brushes`,
//! `Preferences::recent_brushes`), so they survive a restart.

use std::sync::Arc;

use craft::behavior::{IconId, Selection};
use craft::draw::ui::brush_presets::{BrushCardParts, BrushPick, brush_row};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Entry, MemoProps, MemoView, Outbox, Tracked, bind_tracked};
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetMark, PresetRow, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::runtime::env::Env;
use photocraft_engine::paint::BrushPreset;
use photocraft_engine::prefs::BrushRef;
use photocraft_engine::preset_store::PresetStoreExt as _;
use photocraft_engine::{FollowedPreset, Session};

use super::brushes::{BrushKey, current_key, paint_of, parts_of, run_picks};
use crate::PhotocraftApp;

/// The most recent brushes shown, besides the pinned ones.
pub(crate) const RECENT: usize = 10;

/// The row menu's command.
const TOGGLE_PIN: &str = "togglePin";

/// What the panel follows between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RecentBrushes {
    /// The current preset of the last frame.
    current: Option<BrushKey>,
    /// The presets picked while the pointer was on the panel, oldest first. They move to the front once it leaves, so
    /// the rows do not move under the pen.
    waiting: Vec<BrushKey>,
    /// Where the panel was last drawn.
    area: Option<(egui::ViewportId, egui::Rect)>,
    /// The brushes this session put in the lists before the stored library was there: they name the presets as they
    /// were then, the saved ones as they are in the library.
    early: Vec<BrushRef>,
    /// The stored library was there in an earlier frame.
    library_loaded: bool,
}

impl RecentBrushes {
    fn wait(&mut self, key: BrushKey) {
        self.waiting.retain(|waiting| *waiting != key);
        self.waiting.push(key);
    }

    /// `brush` joins a list now.
    fn list(&mut self, session: &Session, brush: &BrushRef) {
        if session.preset_store().is_none() && !self.early.contains(brush) {
            self.early.push(brush.clone());
        }
    }
}

fn stored(key: &BrushKey) -> Option<BrushRef> {
    key.preset_name().map(|(name, occurrence)| BrushRef { name: name.to_owned(), occurrence })
}

fn key_of(brush: &BrushRef) -> BrushKey {
    BrushKey::preset(&brush.name, brush.occurrence)
}

fn exists(presets: &[BrushPreset], brush: &BrushRef) -> bool {
    key_of(brush).preset_in(presets).is_some()
}

/// The panel's view at start: a list, which has the stars.
pub(crate) fn list_view() -> Tracked<PresetState<BrushKey>> {
    let mut state = PresetState::new();
    state.view = PresetView::List;
    Tracked::new(state)
}

/// Follows the current preset, once per frame, so a brush chosen anywhere joins the recent ones.
pub(crate) fn note(app: &mut PhotocraftApp, ctx: &egui::Context) {
    track(app);
    if !pointer_on_panel(app, ctx) {
        flush(app);
    }
}

/// Has the current preset wait to join the recent ones if it changed, after each control request too: several can pick
/// a brush in one frame.
pub(crate) fn track(app: &mut PhotocraftApp) {
    follow_edits(app);
    let current = current_key(&app.session.tools);
    let state = &mut app.ui.recent_brushes;
    if state.current != current {
        if let Some(key) = &current {
            state.wait(key.clone());
        }
        state.current = current;
    }
}

/// A pick in one of the brush lists, which may be of the preset that is current already.
pub(super) fn picked(app: &mut PhotocraftApp) {
    track(app);
    if let Some(key) = current_key(&app.session.tools) {
        app.ui.recent_brushes.wait(key);
    }
}

/// Follows a library edit since the frame began, so what is noted now under the new names is not moved by it.
fn follow_edits(app: &mut PhotocraftApp) {
    if app.session.tools.followed_presets.iter().any(|f| f.now.as_ref() != Some(&f.noted)) {
        crate::brush_picker::note_recent(app);
    }
}

/// Brings the lists up to date before the preferences are saved at exit, wherever the pointer is: requests can have
/// picked or renamed brushes since the frame's note.
pub(crate) fn finish(app: &mut PhotocraftApp) {
    track(app);
    flush(app);
}

/// Moves the waiting picks to the front of the recent ones.
fn flush(app: &mut PhotocraftApp) {
    let picked = std::mem::take(&mut app.ui.recent_brushes.waiting);
    if picked.is_empty() {
        return;
    }
    let prefs = app.session.prefs();
    let mut recent = prefs.recent_brushes.clone();
    for brush in picked.iter().filter_map(stored).filter(|brush| !prefs.pinned_brushes.contains(brush)) {
        app.ui.recent_brushes.list(&app.session, &brush);
        recent.retain(|kept| *kept != brush);
        recent.insert(0, brush);
    }
    trim(&mut recent, &app.session.tools.presets);
    if recent != prefs.recent_brushes {
        app.session.prefs.edit(|p| p.recent_brushes = recent);
    }
}

/// Keeps the lists and the waiting picks on their presets after library edits. A preset that is gone stays in the lists
/// under its name, unless the name now finds another one.
pub(crate) fn follow(session: &mut Session, state: &mut RecentBrushes) {
    // The saved lists already name the presets as they are in the stored library, so only the early ones moved when it
    // joined.
    let joined = (session.preset_store().is_some() && !std::mem::replace(&mut state.library_loaded, true)).then(|| std::mem::take(&mut state.early));
    let moved: Vec<FollowedPreset> = session.tools.followed_presets.iter().filter(|f| f.now.as_ref() != Some(&f.noted)).cloned().collect();
    if moved.is_empty() {
        return;
    }
    let now = |key: &BrushKey| {
        let (name, nth) = key.preset_name()?;
        moved.iter().find(|f| f.noted.1 == nth && f.noted.0 == name).map(|f| f.now.as_ref().map(|(name, nth)| BrushKey::preset(name, *nth)))
    };
    if let Some(key) = state.current.as_ref().and_then(now) {
        state.current = key;
    }
    state.waiting = std::mem::take(&mut state.waiting).into_iter().filter_map(|key| now(&key).unwrap_or(Some(key))).collect();
    let presets = &session.tools.presets;
    let follow = |brushes: &[BrushRef]| -> Vec<BrushRef> {
        let place = |brush: &BrushRef| match now(&key_of(brush)).filter(|_| joined.as_ref().is_none_or(|early| early.contains(brush))) {
            None => Some(brush.clone()),
            Some(Some(key)) => stored(&key),
            Some(None) => (!exists(presets, brush)).then(|| brush.clone()),
        };
        let mut out = Vec::new();
        for brush in brushes.iter().filter_map(place) {
            if !out.contains(&brush) {
                out.push(brush);
            }
        }
        out
    };
    state.early = follow(&state.early);
    let prefs = session.prefs();
    let (pinned, mut recent) = (follow(&prefs.pinned_brushes), follow(&prefs.recent_brushes));
    recent.retain(|brush| !pinned.contains(brush));
    if pinned != prefs.pinned_brushes || recent != prefs.recent_brushes {
        session.prefs.edit(|p| (p.pinned_brushes, p.recent_brushes) = (pinned, recent));
    }
}

fn pointer_on_panel(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    let Some((viewport, area)) = app.ui.recent_brushes.area else { return false };
    let pointer = ctx.input_for(viewport, |i| i.pointer.hover_pos());
    pointer.is_some_and(|at| area.contains(at)) && crate::panel_docking::is_on_screen(app, "recentBrushes")
}

/// Drops the oldest past [`RECENT`]. The ones without a preset, whose library may load later, are counted on their own,
/// so they push no brush out and no brush pushes them out.
fn trim(recent: &mut Vec<BrushRef>, presets: &[BrushPreset]) {
    let (mut here, mut away) = (0, 0);
    recent.retain(|brush| {
        let count = if exists(presets, brush) { &mut here } else { &mut away };
        *count += 1;
        *count <= RECENT
    });
}

/// Pins the preset of `key` after the pinned ones, or puts it back in front of the recent ones.
fn set_pinned(app: &mut PhotocraftApp, key: &BrushKey, on: bool) {
    let Some(brush) = stored(key) else { return };
    let prefs = app.session.prefs();
    if prefs.pinned_brushes.contains(&brush) == on {
        return;
    }
    app.ui.recent_brushes.list(&app.session, &brush);
    let (mut pinned, mut recent) = (prefs.pinned_brushes.clone(), prefs.recent_brushes.clone());
    pinned.retain(|kept| *kept != brush);
    recent.retain(|kept| *kept != brush);
    if on {
        pinned.push(brush);
    } else {
        recent.insert(0, brush);
        trim(&mut recent, &app.session.tools.presets);
    }
    app.session.prefs.edit(|p| (p.pinned_brushes, p.recent_brushes) = (pinned, recent));
}

/// What the rows are built from.
#[derive(Clone, MemoProps)]
struct Lists<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    pinned: &'a [BrushKey],
    recent: &'a [BrushKey],
    parts: BrushCardParts,
}

/// The pinned presets under their head, then the recent ones; a list with none has no head.
fn rows(lists: &Lists<'_>, env: &Env) -> Vec<PresetRow<BrushKey>> {
    let mut rows = Vec::new();
    for (label, keys, pinned, most) in [(tl!("Pinned"), lists.pinned, true, usize::MAX), (tl!("Recent"), lists.recent, false, RECENT)] {
        let presets: Vec<_> = keys.iter().filter_map(|key| Some((key, key.preset_in(lists.presets)?))).take(most).collect();
        if presets.is_empty() {
            continue;
        }
        let head = BrushKey::Folder { group: if pinned { "pinned" } else { "recent" }.to_owned(), folder: Vec::new() };
        rows.push(PresetRow::group(head, label, 0));
        rows.extend(presets.into_iter().map(|(key, preset)| {
            let size = f64::from(preset.brush.size);
            brush_row(key.clone(), preset.name.clone(), 1, size, lists.parts, env, &paint_of(&preset.brush)).mark(pinned)
        }));
    }
    rows
}

/// Every input of the panel's view.
#[derive(MemoProps)]
struct PanelProps<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    pinned: &'a [BrushKey],
    recent: &'a [BrushKey],
    current: Option<BrushKey>,
    state: &'a mut Tracked<PresetState<BrushKey>>,
    out: Outbox<'a, Vec<PresetEvent<BrushKey>>>,
}

/// The `recentBrushes` registry body.
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    follow_edits(app);
    app.ui.recent_brushes.area = Some((ui.ctx().viewport_id(), ui.max_rect()));
    let mut sent = Vec::new();
    let keys = |brushes: &[BrushRef]| brushes.iter().map(key_of).collect::<Vec<_>>();
    let prefs = app.session.prefs();
    let (pinned, recent) = (keys(&prefs.pinned_brushes), keys(&prefs.recent_brushes));
    let props = PanelProps {
        presets: &app.session.tools.presets,
        pinned: &pinned,
        recent: &recent,
        current: current_key(&app.session.tools),
        state: &mut app.ui.recent_brushes_panel,
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("recent-brushes", props, show_panel).show(ui);
    for event in sent.into_iter().flatten() {
        match event {
            PresetEvent::Select { key, .. } => run_picks(app, vec![BrushPick::Select(key)], &[]),
            PresetEvent::Activate { key, .. } => run_picks(app, vec![BrushPick::Activate(key)], &[]),
            PresetEvent::Mark { target, on, .. } => set_pinned(app, &target, on),
            PresetEvent::Menu { target, command, .. } if command == TOGGLE_PIN => {
                let on = !pinned.contains(&target);
                set_pinned(app, &target, on);
            }
            _ => {}
        }
    }
}

fn show_panel(props: &mut PanelProps<'_>, ui: &mut egui::Ui) {
    let (pinned, parts) = (props.pinned, parts_of(props.state.view));
    let source = PresetSource::new(Lists { presets: props.presets, pinned, recent: props.recent, parts }, PresetFns::new(rows));
    let mut browser = PresetBrowser::new(tl!("Recent Brushes"), bind_tracked!(props.state), &source)
        .toolbar(true)
        .search(false)
        .delete_keys(false)
        .mark(PresetMark::new(IconId::new("star_filled"), IconId::new("star"), tl!("Pin {row}")).on_tone(Tone::Warn).tooltip(tl!("Pin")))
        .row_menu(PresetRowMenu::Host)
        .row_items(move |key| match key.preset_name() {
            Some(_) => vec![Entry::new(TOGGLE_PIN.to_owned(), if pinned.contains(key) { tl!("Unpin") } else { tl!("Pin") })],
            None => Vec::new(),
        })
        .empty(tl!("No brushes used yet."));
    if let Some(current) = props.current.clone() {
        browser = browser.selection(Bind::given(Selection::single(current)));
    }
    let events = browser.show(ui).events;
    if !events.is_empty() {
        props.out.send(events);
    }
}

#[cfg(test)]
#[path = "recent_tests.rs"]
mod recent_tests;
