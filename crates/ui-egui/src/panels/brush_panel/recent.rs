//! Window › Recent Brushes: the pinned brush presets, then the ones used last. A star pins a brush, which then keeps
//! its place and leaves the recent ones. Both lists are preset names in the preferences
//! (`Preferences::pinned_brushes`, `Preferences::recent_brushes`), so they survive a restart.

use std::sync::Arc;

use craft::behavior::{IconId, Selection};
use craft::draw::ui::brush_presets::{BrushCardParts, BrushPick, brush_row};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Entry, MemoProps, MemoView, Outbox, Tracked, bind_tracked};
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetMark, PresetRow, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::runtime::env::Env;
use photocraft_engine::paint::BrushPreset;

use super::brushes::{BrushKey, current_key, paint_of, parts_of, run_picks};
use crate::PhotocraftApp;

/// The most recent brushes kept, besides the pinned ones.
pub(crate) const RECENT: usize = 10;

/// The row menu's command.
const TOGGLE_PIN: &str = "togglePin";

/// What the panel follows between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RecentBrushes {
    /// The current preset of the last frame.
    current: Option<String>,
    /// The presets picked while the pointer was on the panel, oldest first. They move to the front once it leaves, so
    /// the rows do not move under the pen.
    waiting: Vec<String>,
    /// Where the panel was last drawn.
    area: Option<(egui::ViewportId, egui::Rect)>,
}

/// The panel's view at start: a list, which has the stars.
pub(crate) fn list_view() -> Tracked<PresetState<BrushKey>> {
    let mut state = PresetState::new();
    state.view = PresetView::List;
    Tracked::new(state)
}

/// Follows the current preset, once per frame, so a brush chosen anywhere joins the recent ones.
pub(crate) fn note(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let current = match current_key(&app.session.tools) {
        Some(BrushKey::Preset(name)) => Some(name),
        _ => None,
    };
    let held = pointer_on_panel(app, ctx);
    let state = &mut app.ui.recent_brushes;
    if state.current != current {
        if let Some(name) = &current {
            state.waiting.retain(|waiting| waiting != name);
            state.waiting.push(name.clone());
        }
        state.current = current;
    }
    if held || state.waiting.is_empty() {
        return;
    }
    let picked = std::mem::take(&mut state.waiting);
    let prefs = app.session.prefs();
    let mut recent = prefs.recent_brushes.clone();
    for name in picked.into_iter().filter(|name| !prefs.pinned_brushes.contains(name)) {
        recent.retain(|kept| *kept != name);
        recent.insert(0, name);
    }
    trim(&mut recent, &app.session.tools.presets);
    if recent != prefs.recent_brushes {
        app.session.prefs.edit(|p| p.recent_brushes = recent);
    }
}

fn pointer_on_panel(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    let Some((viewport, area)) = app.ui.recent_brushes.area else { return false };
    let pointer = ctx.input_for(viewport, |i| i.pointer.hover_pos());
    pointer.is_some_and(|at| area.contains(at)) && crate::panel_docking::is_shown(app, "recentBrushes")
}

/// Drops the oldest past [`RECENT`]; the ones with no preset go first. A name without a preset is otherwise kept, as
/// its library may load later.
fn trim(recent: &mut Vec<String>, presets: &[BrushPreset]) {
    while recent.len() > RECENT {
        let gone = recent.iter().rposition(|name| !exists(presets, name)).unwrap_or(recent.len() - 1);
        recent.remove(gone);
    }
}

fn exists(presets: &[BrushPreset], name: &str) -> bool {
    presets.iter().any(|preset| preset.name == name)
}

/// Pins the preset `name` after the pinned ones, or puts it back in front of the recent ones.
fn set_pinned(app: &mut PhotocraftApp, name: &str, on: bool) {
    let prefs = app.session.prefs();
    if prefs.pinned_brushes.iter().any(|pinned| pinned == name) == on {
        return;
    }
    let (mut pinned, mut recent) = (prefs.pinned_brushes.clone(), prefs.recent_brushes.clone());
    pinned.retain(|kept| kept != name);
    recent.retain(|kept| kept != name);
    if on {
        pinned.push(name.to_owned());
    } else {
        recent.insert(0, name.to_owned());
        trim(&mut recent, &app.session.tools.presets);
    }
    app.session.prefs.edit(|p| (p.pinned_brushes, p.recent_brushes) = (pinned, recent));
}

/// What the rows are built from.
#[derive(Clone, MemoProps)]
struct Lists<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    pinned: &'a [String],
    recent: &'a [String],
    parts: BrushCardParts,
}

/// The pinned presets under their head, then the recent ones; a list with none has no head.
fn rows(lists: &Lists<'_>, env: &Env) -> Vec<PresetRow<BrushKey>> {
    let mut rows = Vec::new();
    for (label, names, pinned) in [(tl!("Pinned"), lists.pinned, true), (tl!("Recent"), lists.recent, false)] {
        let presets: Vec<&BrushPreset> = names.iter().filter_map(|name| lists.presets.iter().find(|preset| preset.name == *name)).collect();
        if presets.is_empty() {
            continue;
        }
        let head = BrushKey::Folder { group: if pinned { "pinned" } else { "recent" }.to_owned(), folder: Vec::new() };
        rows.push(PresetRow::group(head, label, 0));
        rows.extend(presets.into_iter().map(|preset| {
            let key = BrushKey::Preset(preset.name.clone());
            let size = f64::from(preset.brush.size);
            brush_row(key, preset.name.clone(), 1, size, lists.parts, env, &paint_of(&preset.brush)).mark(pinned)
        }));
    }
    rows
}

/// Every input of the panel's view.
#[derive(MemoProps)]
struct PanelProps<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    pinned: &'a [String],
    recent: &'a [String],
    current: Option<BrushKey>,
    state: &'a mut Tracked<PresetState<BrushKey>>,
    out: Outbox<'a, Vec<PresetEvent<BrushKey>>>,
}

/// The `recentBrushes` registry body.
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    app.ui.recent_brushes.area = Some((ui.ctx().viewport_id(), ui.max_rect()));
    let mut sent = Vec::new();
    let prefs = app.session.prefs();
    let props = PanelProps {
        presets: &app.session.tools.presets,
        pinned: &prefs.pinned_brushes,
        recent: &prefs.recent_brushes,
        current: current_key(&app.session.tools),
        state: &mut app.ui.recent_brushes_panel,
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("recent-brushes", props, show_panel).show(ui);
    for event in sent.into_iter().flatten() {
        match event {
            PresetEvent::Select { key, .. } => run_picks(app, vec![BrushPick::Select(key)], &[]),
            PresetEvent::Activate { key, .. } => run_picks(app, vec![BrushPick::Activate(key)], &[]),
            PresetEvent::Mark { target: BrushKey::Preset(name), on, .. } => set_pinned(app, &name, on),
            PresetEvent::Menu { target: BrushKey::Preset(name), command, .. } if command == TOGGLE_PIN => {
                let pinned = app.session.prefs().pinned_brushes.contains(&name);
                set_pinned(app, &name, !pinned);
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
        .row_items(move |key| match key {
            BrushKey::Preset(name) => vec![Entry::new(TOGGLE_PIN.to_owned(), if pinned.contains(name) { tl!("Unpin") } else { tl!("Pin") })],
            _ => Vec::new(),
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
