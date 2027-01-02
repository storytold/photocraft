//! PhotoCraft's workspace on the framework dock: the `DockArea` pass over the panel registry, the one path that
//! changes the workspace ([`apply`]), the panel queries the menus and tests read, the control protocol's
//! `window.panel.*` ids, and the saved layout's load, snapshot and one-time migration of pre-workspace saves.
//!
//! `app.ui.docking` is the live [`Workspace`]; the registry (`panels::registry`) names every panel it may hold.
//! The lock is `app.workspaces.set.locked`.

use craft::behavior::dock::{Action, DockEdge, DockPlacement, Layout, Node, PanelPlace, PanelState, Permissions, SplitSize, Target, node_at};
use craft::behavior::{DocKey, DockSide, EditEvent, EditEvents, IconId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use craft::ui::contract::{Bind, BodyCx, PlainData, SizeLimits, Tracked};
use craft::ui::docking::{
    ColumnArrow, DockCommands, DockConfig, DockEvent, DockGrid, DockPanels, DockScene, DockSizes, DockTo, DragUnit, DropMarks, FloatSpace, GroupAt, HidePanels,
    PanelKey, PanelSpec, PanelSpecs, actions, move_actions, request_actions,
};
use craft::ui::menu::PanelRow;
use craft::ui::patterns::dock::{DockArea, DockAreaOutput};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::{Env, Label, PaneEdge, RevealEdge, ShellCx, ShellEntry, with_values};
use craft::ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft::ui::runtime::{
    focus::{self, FocusTarget},
    measure, overlay,
};
use craft::ui::shell::ScreenMode;
use photocraft_doc::DocId;
use serde_json::{Map, Value, json};

use super::brush_sections::PanelWidths;
use super::registry::{self, CANVAS, CANVAS_MIN, LEGACY_GROUPS, TOOL_PRESETS_FLOAT_WIDTH, TOOLBAR};
use crate::PhotocraftApp;
use photocraft_engine::prefs::MenuCustomization;

/// The saved arrangement: layout, hidden panels with their return places, and the floated panels' docked places.
pub(crate) type Workspace = craft::behavior::dock::Workspace<String>;

/// Where `window.panel.float` puts a panel when the request gives no place (`docs/control-protocol.md:773`).
const FLOAT_AT: [f32; 2] = [400.0, 140.0];

/// The size `window.panel.float` gives a panel that has no float size of its own (`docs/control-protocol.md:774`).
const FLOAT_SIZE: [f32; 2] = [300.0, 400.0];

/// What the workspace allows `panel`, as the dock and every command apply it.
fn permissions(panel: &str) -> Permissions {
    registry::permissions(panel)
}

/// Whether `panel` is in the workspace, docked or floating.
pub(crate) fn is_shown(app: &PhotocraftApp, id: &str) -> bool {
    app.ui.docking.layout().contains(&id.to_owned())
}

/// Whether `panel` is open: it is in the layout, or, in a column collapsed to icons, its flyout is open. The Window
/// menu ticks by [`window_menu_checked`].
pub(crate) fn is_checked(app: &PhotocraftApp, id: &str) -> bool {
    let panel = id.to_owned();
    if app.ui.docking.layout().opens_in_flyout(&panel) { app.ui.flyout.as_ref() == Some(&panel) } else { is_shown(app, id) }
}

/// Whether `panel`'s Window menu row is checked: it is the active tab of its group, docked or floating, as the
/// reference application ticks it (#19813); a panel behind another tab is not. A minimized group still ticks its active
/// tab. Not measured, so as [`is_checked`] has it: a column collapsed to icons ticks the panel whose flyout is open, and
/// a panel in a stack of entries (no tabs) is ticked while it is in the layout.
pub(crate) fn window_menu_checked(app: &PhotocraftApp, id: &str) -> bool {
    let panel = id.to_owned();
    let layout = app.ui.docking.layout();
    if layout.opens_in_flyout(&panel) {
        return app.ui.flyout.as_ref() == Some(&panel);
    }
    let Some(place) = layout.place(&panel) else { return false };
    if let Some(Node::Tabs { panels, active, .. }) = layout.node_of(&place) {
        return panels.get(*active) == Some(&panel);
    }
    layout.group(&place).is_none_or(|group| group.active_panel() == Some(&panel))
}

/// Whether `panel` shows: the active tab of its group in an expanded column, neither the group minimized nor its column
/// collapsed, or the panel open in a collapsed column's flyout.
pub(crate) fn is_front(app: &PhotocraftApp, id: &str) -> bool {
    let panel = id.to_owned();
    let layout = app.ui.docking.layout();
    layout.panel_state(&panel) == PanelState::Front || (layout.opens_in_flyout(&panel) && app.ui.flyout.as_ref() == Some(&panel))
}

/// The panel that is a transient window: a fresh launch closes it, and a toggle that finds it in front closes it.
const TRANSIENT_PANEL: &str = "brushSettings";

/// Focuses a rendered panel control. A flyout chooses its initial stop when its popup finishes opening,
/// so the control's focus request goes after that step.
pub(crate) fn focus_panel_body(app: &mut PhotocraftApp, ui: &egui::Ui, panel: &'static str, target: DocKey) -> bool {
    if ui.is_sizing_pass() || measure::active(ui.ctx()) {
        return false;
    }
    if app.ui.flyout.as_deref() == Some(panel) && overlay::drawing_parent(ui.ctx()).is_some() {
        app.dock_model.flyout_focus = Some((panel, target));
        return true;
    }
    focus::request(ui.ctx(), FocusTarget::Doc(target))
}

/// Shows or hides panel `id` (an id or a label). `Some(true)` opens a hidden panel at its place, and brings a shown
/// one to the front, expanding its minimized group; `Some(false)` closes it; `None` shows a panel that is hidden,
/// minimized or behind another tab and closes one that is in front. A panel in a column collapsed to icons opens and
/// closes its flyout instead, and stays in the layout. The exception is `None` on Brush Settings or a style panel in
/// front: that closes the panel from the layout. Lock Workspace keeps panels from moving, not from hiding: a toggle
/// hides a panel under the lock too (#28310). Returns whether the panel shows.
pub(crate) fn show_panel(app: &mut PhotocraftApp, id: &str, show: Option<bool>) -> Result<bool, String> {
    let panel = registry::normalize(id).ok_or_else(|| format!("`{id}` is not a registered panel"))?;
    let owned = panel.to_owned();
    // Brush Settings is a transient window (#17659): it shares the Brushes tab group, which is an icon, so a toggle
    // (F5) that finds it in front closes it as it did when it floated, and does not only close the flyout.
    // The style panels start closed too, so their menu entries hide them the same way (#27594).
    if show.is_none() && (panel == TRANSIENT_PANEL || registry::STYLE_GROUP.contains(&panel)) && is_front(app, panel) {
        // The flyout id outlives an expanded column until the next dock pass: only a column of icons opens it.
        let in_flyout = app.ui.docking.layout().opens_in_flyout(&owned) && app.ui.flyout.as_ref() == Some(&owned);
        hide(app, owned)?;
        if in_flyout {
            app.ui.flyout = None;
        }
        return Ok(false);
    }
    let show = show.unwrap_or_else(|| !is_front(app, panel));
    if app.ui.docking.layout().opens_in_flyout(&owned) {
        if show || app.ui.flyout.as_deref() == Some(panel) {
            app.ui.flyout = show.then_some(owned);
            app.dock_model.flyout_requested = true;
            if show && let Some(group) = legacy_group_of(panel) {
                app.dock_model.legacy_front.insert(group, panel.to_owned());
            }
        }
        return Ok(show);
    }
    if !show && !is_shown(app, panel) {
        return Ok(false);
    }
    if show {
        // The later command wins over a hide that waits for the end of the running dock pass.
        app.dock_model.hides.retain(|hidden| *hidden != owned);
        apply_revealing(app, vec![Action::open(owned.clone(), None)], Some(owned))?;
    } else {
        hide(app, owned)?;
    }
    Ok(show)
}

/// Closes `panel` for [`show_panel`], whether or not the workspace is locked. A close from the panel's tab or menu, or
/// by `window.panel.close`, goes through [`apply`], which the lock refuses.
fn hide(app: &mut PhotocraftApp, panel: String) -> Result<(), String> {
    if !app.workspaces.set.locked {
        return apply(app, vec![Action::close(panel)]).map(drop);
    }
    let (next, closed) = planned(app, &[Action::close(panel.clone())], false)?;
    // An empty request only asks whether the dock pass runs: it then hides the panel when it ends ([`show`]).
    if request_actions(app.ctx(), Vec::<Action<String>>::new()).is_ok() {
        app.dock_model.hides.push(panel);
    } else {
        commit(app, next, &closed, &[]);
    }
    Ok(())
}

/// Applies `actions` to the workspace in order, all or none, under the lock: every change of the workspace from the
/// menus, the rail, the control protocol, the dock pass and the migration goes through here, except a panel that
/// [`show_panel`] hides under the lock ([`hide`]). A closed Timeline stops playing, and the layout is remembered.
/// Returns the panels the actions closed.
///
/// While the dock pass runs on the app's context, the workspace is on screen: actions that pass the checks go to the
/// pass, which hands them back to [`show`] to apply here when it ends, in the same frame.
pub(crate) fn apply(app: &mut PhotocraftApp, actions: Vec<Action<String>>) -> Result<Vec<String>, String> {
    apply_revealing(app, actions, None)
}

/// [`apply`], which also opens the flyout of panel `reveal` when its column is collapsed to icons.
fn apply_revealing(app: &mut PhotocraftApp, mut actions: Vec<Action<String>>, reveal: Option<String>) -> Result<Vec<String>, String> {
    if let Some(width) = named_collapse(app, &actions).or_else(|| icon_rail_expand(app, &actions)) {
        actions.push(width);
    }
    if let Some(size) = new_dock_size(app, &actions) {
        actions.push(size);
    }
    let (next, closed) = planned(app, &actions, app.workspaces.set.locked)?;
    // Window › Agent opens only with the AI-MCP flag, by whichever route would bring it into the layout (its menu
    // item, `window.toggle.agent`, `window.panel.activate`, `ui.dock`, a group, a move); one already there may still
    // move or close.
    let agent = crate::agent_panel::PANEL.to_owned();
    if next.layout().place(&agent).is_some() && app.ui.docking.layout().place(&agent).is_none() && !crate::agent_panel::offered(app) {
        return Err(crate::agent_panel::NOT_OFFERED.to_owned());
    }
    // The dock may still be drawing the previous layout while it collects the open action.
    if let Some(panel) = reveal.filter(|panel| next.layout().opens_in_flyout(panel)) {
        app.ui.flyout = Some(panel);
        app.dock_model.flyout_requested = true;
    }
    let front_picks = legacy_front_picks(&actions);
    if request_actions(app.ctx(), actions).is_ok() {
        return Ok(closed);
    }
    commit(app, next, &closed, &front_picks);
    Ok(closed)
}

/// Makes `next` the live workspace, with the panels it `closed`. The layout is remembered, but not while a divider drag or
/// window move runs, whoever asks for the change: the workspace then holds a step of the drag, and its end remembers the
/// layout once ([`show`]). A drag that the dock never saw end (the Home screen drew no dock when the button went up)
/// is over once no button is down, so the change is remembered then.
fn commit(app: &mut PhotocraftApp, next: Workspace, closed: &[String], front_picks: &[(&'static str, String)]) {
    let before = std::mem::replace(&mut app.ui.docking, Arc::new(next));
    for (group, panel) in front_picks {
        app.dock_model.legacy_front.insert(*group, panel.clone());
    }
    let layout = app.ui.docking.layout();
    app.dock_model.legacy_front.retain(|_, panel| layout.contains(panel));
    keep_layers_name(app, before);
    stop_closed_timeline(app, closed);
    crate::tools::analysis::panels_closed(app, closed);
    if !(app.dock_model.dragging && app.ctx().input(|i| i.pointer.any_down())) {
        crate::dock::persist(app);
    }
}

/// When the column arrow or iconic command collapses an expanded dock, start wide enough for the
/// framework's named rows. A restored iconic column or one with a remembered width keeps its width.
fn named_collapse(app: &PhotocraftApp, actions: &[Action<String>]) -> Option<Action<String>> {
    use craft::ui::docking::IconicSizes;
    use craft::ui::style::{StyleCx, TypeRole};

    let [Action::SetIconic { panel, iconic: true, .. }] = actions else { return None };
    let layout = app.ui.docking.layout();
    let place @ PanelPlace::Dock { .. } = layout.place(panel)? else { return None };
    let column = layout.column(&place)?;
    if column.iconic || column.iconic_width.is_some() {
        return None;
    }
    let ctx = app.ctx();
    let width = StyleCx::with_root(ctx, |cx| {
        let sizes = IconicSizes::style(cx);
        // Commands can collapse a column before the first window pass initializes egui's fonts.
        if ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT) == 0 {
            return sizes.labels.ceil();
        }
        let longest = column
            .groups
            .iter()
            .flat_map(|group| &group.panels)
            .filter_map(|id| registry::entry(id))
            .map(|entry| cx.text_width(TypeRole::Label, &(entry.label)()))
            .fold(0.0_f32, f32::max);
        sizes.labels.max(sizes.cell + cx.tokens.space.gap.item + longest).ceil()
    });
    Some(Action::resize_iconic(panel.clone(), Some(width)))
}

/// When the column arrow or iconic command expands an icon-only rail, such as a built-in workspace's, remember its
/// icon-only width, so that collapsing it again keeps icons only instead of taking [`named_collapse`]'s width.
fn icon_rail_expand(app: &PhotocraftApp, actions: &[Action<String>]) -> Option<Action<String>> {
    use craft::ui::docking::IconicSizes;
    use craft::ui::style::StyleCx;

    let [Action::SetIconic { panel, iconic: false, .. }] = actions else { return None };
    let layout = app.ui.docking.layout();
    let place @ PanelPlace::Dock { .. } = layout.place(panel)? else { return None };
    let column = layout.column(&place)?;
    if !column.iconic || column.iconic_width.is_some() {
        return None;
    }
    let width = StyleCx::with_root(app.ctx(), |cx| IconicSizes::style(cx).column.iconic_least);
    Some(Action::resize_iconic(panel.clone(), Some(width)))
}

/// The size a panel that `actions` newly dock beside or below the documents starts at, in place of the model's share of
/// their room or a neighbouring column's width (#28298): [`registry::SIDE_WIDTH`] beside them, and below them the height
/// of its panels ([`registry::row_height`]). `None` for every other move, for a panel that comes back to its own place,
/// for a floating window or a whole column that brings its width along, and where `actions` set a size themselves. The
/// dock shows nothing smaller than its panels' least size.
fn new_dock_size(app: &PhotocraftApp, actions: &[Action<String>]) -> Option<Action<String>> {
    if actions.iter().any(|action| matches!(action, Action::ResizeSplit { .. } | Action::ResizeColumn { .. })) {
        return None;
    }
    let (panel, to) = actions.iter().rev().find_map(|action| match action {
        Action::Move { panel, anchor, placement, .. } | Action::OpenAt { panel, anchor, placement, .. } => {
            Some((panel, Target::at(anchor.clone(), placement.clone())))
        }
        Action::MovePanel { panel, to, .. } | Action::MoveGroup { panel, to, .. } | Action::MoveWindow { panel, to, .. } => Some((panel, to.clone())),
        _ => None,
    })?;
    let below = match &to {
        Target::NewDock { .. } | Target::At { placement: DockPlacement::Column { .. }, .. } => false,
        Target::At { anchor, placement: placement @ (DockPlacement::Edge(side) | DockPlacement::Split(side)), .. } => {
            if matches!(placement, DockPlacement::Split(_)) && anchor != CANVAS {
                return None;
            }
            match side {
                DockSide::Start | DockSide::End => false,
                DockSide::Bottom => true,
                _ => return None,
            }
        }
        _ => return None,
    };
    let (next, _) = planned(app, actions, app.workspaces.set.locked).ok()?;
    let layout = next.layout();
    if layout.same_arrangement(app.ui.docking.layout()) {
        return None;
    }
    match layout.place(panel)? {
        // A column of steps, the toolbar's, has a width of its own.
        place @ PanelPlace::Dock { .. } => {
            let column = layout.column(&place).filter(|column| column.steps.is_none())?;
            let live = app.ui.docking.layout();
            let brings_width = live.place(panel).is_some_and(|from| match &from {
                PanelPlace::Floating { .. } => true,
                PanelPlace::Dock { .. } => {
                    live.column(&from).is_some_and(|source| source.width.is_some() && source.panels().all(|moved| column.panels().any(|panel| panel == moved)))
                }
                _ => false,
            });
            (!brings_width).then(|| Action::resize_column(panel.clone(), registry::SIDE_WIDTH))
        }
        PanelPlace::Node(path) => {
            let (&second, split) = path.split_last()?;
            let size = if below {
                let heights: Option<Vec<f32>> = group_members(layout, panel).iter().map(|panel| registry::row_height(panel)).collect();
                heights?.into_iter().reduce(f32::max)?
            } else {
                registry::SIDE_WIDTH
            };
            let size = if second { SplitSize::FixedSecond(size) } else { SplitSize::FixedFirst(size) };
            Some(Action::resize_split(split.to_vec(), size))
        }
        _ => None,
    }
}

/// Whether a workspace gesture (a divider drag, a window move) is still running after a pass with these events: the last
/// one is its begin or a step, not its commit or cancel. `None` for a pass without a gesture event, as while the pointer
/// rests. The area's own one-step edits belong to no gesture.
fn dragging(edit: &EditEvents<Arc<Workspace>>) -> Option<bool> {
    let last = edit.iter().rfind(|event| event.id().is_some())?;
    Some(matches!(last, EditEvent::Begin { .. } | EditEvent::Update { .. }))
}

/// Whether [`apply`] would take `actions`: the same refusals, on a copy of the workspace. Changes nothing.
pub(crate) fn check(app: &PhotocraftApp, actions: &[Action<String>]) -> Result<(), String> {
    planned(app, actions, app.workspaces.set.locked).map(|_| ())
}

/// The workspace `actions` make of the live one, `locked` or not, and the panels they close; the refusals of [`apply`],
/// [`check`] and [`hide`].
fn planned(app: &PhotocraftApp, actions: &[Action<String>], locked: bool) -> Result<(Workspace, Vec<String>), String> {
    let mut next = Workspace::clone(&app.ui.docking);
    let closed = next.apply_all(actions.iter().cloned(), locked, |panel: &String| permissions(panel)).map_err(|error| error.to_string())?;
    registry::keep_glyphs_apart(&app.ui.docking, actions, &mut next);
    // The model leaves the panel registry to the application: an action may not bring in an unknown panel.
    if let Some(unknown) = next.layout().panels().into_iter().find(|panel| !registry::registered(panel)) {
        return Err(format!("`{unknown}` is not a registered panel"));
    }
    Ok((next, closed))
}

/// The Timeline plays only while it is in the workspace.
fn stop_closed_timeline(app: &mut PhotocraftApp, closed: &[String]) {
    if closed.iter().any(|panel| panel == "timeline") {
        super::timeline_ui::stop(app);
    }
}

/// What of the panels' specs changes while the app runs: the labels, in the interface language, the toolbar's cell
/// count and wrapped grid, and the Layers panel's measured minimum width. The rest of a spec comes from the registry. The dock holds it
/// in a `Tracked` and reads specs only when its revision moves.
#[derive(Clone, Debug, Default, PartialEq, PlainData)]
pub(crate) struct DockSpecs {
    /// The interface language the labels are in.
    lang: String,
    /// Each registered panel's label, by panel id.
    labels: Vec<(String, String)>,
    /// The canvas group's label.
    documents: String,
    /// The toolbar's cells ([`super::toolbar::cells`]).
    toolbar_cells: usize,
    /// The toolbar's grid while it is wrapped ([`toolbar_wrapped`]).
    #[plain_data(assume = "craft-ui grid: plain widths and a count")]
    toolbar_wrapped: Option<DockGrid>,
    /// A standalone Tool Presets window can be narrower than a docked or shared group.
    tool_presets_floating_alone: bool,
    /// Whether egui's fonts have initialized for text measurement.
    fonts_ready: bool,
    /// Density preference discriminant (`UiDensity`), so compact/comfortable switches refresh panel minimums.
    density: u8,
    /// Active UI font scale bits from the installed font stack, so UI Font Size changes refresh panel minimums.
    font_scale_bits: u32,
    /// Measured least width of the Layers panel, at which every control of its stacked header stays whole.
    layers_min_width: f32,
    /// The Brush Settings panel's least and opening widths, so its captions and fields show in full; `None` until egui's
    /// fonts can measure text.
    #[plain_data(assume = "two plain widths")]
    brush_settings_widths: Option<PanelWidths>,
}

impl DockSpecs {
    /// The specs' model for the interface language, density, font scale and toolbar now.
    fn of(app: &PhotocraftApp) -> Self {
        let labels = registry::PANELS.iter().map(|entry| (entry.id.to_owned(), (entry.label)())).collect();
        let (fonts_ready, density, font_scale_bits) = layers_width_key(app);
        DockSpecs {
            lang: crate::i18n::current().code().to_owned(),
            labels,
            documents: tl!("Documents").to_string(),
            toolbar_cells: super::toolbar::cells(app),
            toolbar_wrapped: toolbar_wrapped(app),
            tool_presets_floating_alone: tool_presets_floating_alone(app),
            fonts_ready,
            density,
            font_scale_bits,
            layers_min_width: layers_min_width(app, fonts_ready),
            brush_settings_widths: fonts_ready.then(|| craft::ui::style::StyleCx::with_root(app.ctx(), PanelWidths::of)),
        }
    }
}

impl PanelSpecs<String> for DockSpecs {
    fn spec(&self, panel: &String) -> PanelSpec {
        spec(self, panel)
    }

    fn permissions(&self, panel: &String) -> Permissions {
        permissions(panel)
    }
}

/// What the dock keeps of the app's panels: the specs, the panels that stay while Shift+Tab hides the rest, and the
/// tool columns the docked toolbar adds to its own while those do not fit the window ([`fit_toolbar`]).
pub(crate) struct DockModel {
    specs: Arc<Tracked<DockSpecs>>,
    keeps_toolbar: Arc<Tracked<BTreeSet<PanelKey>>>,
    /// Every panel but the toolbar, for Shift+Tab in Full Screen Mode ([`all_but_toolbar`]).
    drops_toolbar: Arc<Tracked<BTreeSet<PanelKey>>>,
    /// A panel command changed the flyout while the dock was drawing. The same press can dismiss the old flyout.
    flyout_requested: bool,
    /// The panels a command hid under the lock while the dock was drawing, to close when the pass ends ([`hide`]).
    hides: Vec<String>,
    /// A divider drag or window move runs, so [`commit`] leaves the layout unsaved.
    dragging: bool,
    flyout_focus: Option<(&'static str, DocKey)>,
    /// The flyout the last pass showed and left open ([`renamed_layer`]).
    flyout_shown: Option<String>,
    /// The layer the flyout was last drawn in ([`Panels`]).
    flyout_layer: Option<egui::Id>,
    toolbar_extra: u16,
    pub(super) layers_name: LayersName,
    /// The panel whose group shows while Tab or Shift+Tab hides the others ([`show_over_hidden`]).
    over_hidden: Option<OverHidden>,
    /// The last activated or opened member of each legacy group, so [`legacy_view`] keeps reporting a panel (like
    /// Layer Comps) whose dock group split off from its legacy group's first tab while it stays in front of its group.
    legacy_front: BTreeMap<&'static str, String>,
}

/// A panel shown while the others are hidden, and the panels of its group as the last pass kept them.
struct OverHidden {
    panel: String,
    group: Arc<Tracked<BTreeSet<PanelKey>>>,
    /// The name field a rename opened in the group has not given its focus back yet ([`release_renamed_rows`]).
    renaming: bool,
}

/// An open name field of the Layers panel, kept through a change of the workspace that hides the panel
/// ([`keep_layers_name`]).
#[derive(Default)]
pub(super) struct LayersName {
    /// The document for which a text field of the panel had the key focus in the panel's last run.
    pub(super) editing: Option<DocId>,
    /// The panel ends an open rename with its typed name in this pass.
    pub(super) commit: bool,
    /// The workspace that showed the panel, which the next dock pass draws once more while this document is active.
    hidden_from: Option<(DocId, Arc<Workspace>)>,
}

impl Default for DockModel {
    fn default() -> Self {
        DockModel {
            specs: Arc::default(),
            keeps_toolbar: Arc::new(Tracked::new(BTreeSet::from([PanelKey::of(TOOLBAR)]))),
            drops_toolbar: Arc::default(),
            flyout_requested: false,
            hides: Vec::new(),
            dragging: false,
            flyout_focus: None,
            flyout_shown: None,
            flyout_layer: None,
            toolbar_extra: 0,
            over_hidden: None,
            layers_name: LayersName::default(),
            legacy_front: BTreeMap::new(),
        }
    }
}

/// [`show_panel`] for a command that needs its panel on screen: while Tab or Shift+Tab hides the panels, `id`'s group
/// shows alone, and stays until the panels show again (#28438).
pub(crate) fn show_over_hidden(app: &mut PhotocraftApp, id: &str) -> Result<(), String> {
    let panel = registry::normalize(id).ok_or_else(|| format!("`{id}` is not a registered panel"))?;
    show_panel(app, panel, Some(true))?;
    // The next dock pass drops it again when nothing is hidden.
    app.dock_model.over_hidden = Some(OverHidden { panel: panel.to_owned(), group: Arc::default(), renaming: false });
    Ok(())
}

/// The layer whose name field the Layers panel opens now. In the pass that opens the panel's flyout there is none yet:
/// the flyout takes its first focus at the end of that pass, which would close the field again.
pub(crate) fn renamed_layer(app: &PhotocraftApp) -> Option<photocraft_doc::LayerId> {
    let opening = app.ui.flyout.as_deref() == Some("layers") && app.dock_model.flyout_shown != app.ui.flyout;
    app.layers_rename.filter(|_| !opening)
}

/// Gives up the focus a name field hands to the Layers rows as it closes, while the panel shows over the hidden ones: the
/// next Tab then brings the other panels back instead of moving on in the panel. `started`: this pass opened the field;
/// `rows`: the rows' widget; `focused`: it has the focus. A press outside the name field (in another field too) takes the
/// focus itself, so it ends the wait; one inside the name field only moves its caret. The only fields among the rows are
/// name fields, so this also holds once Tab in the field went on to another row's.
pub(crate) fn release_renamed_rows(app: &mut PhotocraftApp, ctx: &egui::Context, started: bool, rows: egui::Id, focused: bool) {
    let Some(over) = app.dock_model.over_hidden.as_mut() else { return };
    if started {
        over.renaming = true;
    } else if over.renaming && ctx.input(|i| i.pointer.any_pressed()) {
        let at = ctx.input(|i| i.pointer.press_origin());
        let field = ctx.memory(|m| m.focused()).filter(|_| ctx.text_edit_focused()).and_then(|id| ctx.read_response(id));
        let rows = ctx.read_response(rows);
        // Where the press lands, not the field's middle: a field scrolled mostly out of the list takes clicks in what shows.
        let in_name = at.zip(field).zip(rows).is_some_and(|((at, field), rows)| field.rect.contains(at) && rows.interact_rect.contains(at));
        over.renaming = in_name;
    } else if over.renaming && focused && !ctx.text_edit_focused() {
        over.renaming = false;
        ctx.memory_mut(|memory| {
            if let Some(focus) = memory.focused() {
                memory.surrender_focus(focus);
            }
        });
    }
}

/// Whether [`show_over_hidden`] keeps `id`'s group on screen while the panels are hidden.
pub(crate) fn shows_over_hidden(app: &PhotocraftApp, id: &str) -> bool {
    app.dock_model.over_hidden.as_ref().is_some_and(|over| over.group.contains(&PanelKey::of(id)))
}

/// Whether `shell` shows the panels at `place`: it shows and hides each side's dock and the floating windows apart.
fn shows_place(shell: &ShellCx, layout: &Layout<String>, place: &PanelPlace) -> bool {
    let edge = match place {
        PanelPlace::Floating { .. } => return shell.floating_visible(),
        PanelPlace::Dock { path, .. } => match layout.root.as_ref().and_then(|root| node_at(root, path)) {
            Some(Node::Dock { side: DockEdge::Start, .. }) => PaneEdge::Start,
            Some(Node::Dock { side: DockEdge::End, .. }) => PaneEdge::End,
            _ => PaneEdge::Top,
        },
        _ => PaneEdge::Top,
    };
    shell.dock_visible(edge)
}

/// The panels to keep while `shell` hides the others: the group of the panel [`show_over_hidden`] showed, with the
/// toolbar when `tools` stay, or with every docked panel but the toolbar while Shift+Tab flipped the docks in Full
/// Screen. Once the shell shows the panel, or it left the workspace, there are none.
fn kept_over_hidden(app: &mut PhotocraftApp, shell: Option<&ShellCx>, tools: bool) -> Option<Arc<Tracked<BTreeSet<PanelKey>>>> {
    let over = app.dock_model.over_hidden.as_mut()?;
    let layout = app.ui.docking.layout();
    // An edge reveal shows the panel only while the pointer is there.
    let resting = shell.map(|shell| shell.clone().with_edge_reveal(RevealEdge::Start, false).with_edge_reveal(RevealEdge::End, false));
    let place = layout.place(&over.panel).filter(|place| resting.as_ref().is_some_and(|shell| !shows_place(shell, layout, place)));
    let Some(place) = place else {
        app.dock_model.over_hidden = None;
        return None;
    };
    // In Full Screen, Shift+Tab after Tab hides the end dock beside panels that show: end that, so it shows with them.
    if resting.as_ref().is_some_and(|shell| shell.dock_flipped() && !shell.dock_visible(PaneEdge::End)) {
        app.dock_model.over_hidden = None;
        request_chrome_toggle(app.ctx(), egui::ViewportId::ROOT, ChromeToggle::ShowPanels);
        app.ctx().request_repaint();
        return None;
    }
    let mut keep: BTreeSet<PanelKey> = match (layout.group(&place), layout.node_of(&place)) {
        (Some(group), _) => group.panels.iter().map(PanelKey::of).collect(),
        (None, Some(Node::Tabs { panels, .. })) => panels.iter().map(PanelKey::of).collect(),
        _ => BTreeSet::from([PanelKey::of(&over.panel)]),
    };
    // Shift+Tab in Full Screen shows the docked panels without the toolbar, which the group keeps showing beside the
    // floating one. The dock runs in a shell that hides the panels alone ([`show`]), so it needs them named.
    if resting.as_ref().is_some_and(|shell| shell.dock_flipped()) {
        let docked = layout.panels().into_iter().filter(|panel| panel.as_str() != TOOLBAR && !matches!(layout.place(panel), Some(PanelPlace::Floating { .. })));
        keep.extend(docked.map(PanelKey::of));
    } else if tools {
        keep.insert(PanelKey::of(TOOLBAR));
    }
    // The set's revision keys the dock's pruned layout, so it moves only with the set.
    if **over.group != keep {
        over.group = Arc::new(Tracked::new(keep));
    }
    Some(Arc::clone(&over.group))
}

/// Follows a change of the workspace from `before`, whether a tab pick, a key, a command or a workspace switch made
/// it. A press on a panel tab leaves the key focus where it is, so a name being typed in the Layers panel is not
/// committed by it, and a panel that no longer shows cannot commit it either (#28439). The change applies at once, so
/// every reader of the workspace sees it; when it hides the panel while a field of it is edited, the next dock pass
/// still draws `before`, in which the panel ends the rename.
pub(crate) fn keep_layers_name(app: &mut PhotocraftApp, before: Arc<Workspace>) {
    let front = |workspace: &Workspace| workspace.layout().panel_state(&"layers".to_owned()) == PanelState::Front;
    let active = app.session.active().map(|st| st.doc.id);
    let shows = front(&app.ui.docking);
    let name = &mut app.dock_model.layers_name;
    if shows {
        // Shown again before a pass drew it hidden: the rename stays open.
        name.hidden_from = None;
    } else if name.hidden_from.is_none()
        && front(&before)
        && let Some(doc) = name.editing.filter(|doc| active == Some(*doc))
    {
        name.hidden_from = Some((doc, before));
        app.ctx().request_repaint();
    }
}

/// Notes the tool columns the docked toolbar needs in its group, `room` tall, beyond its column's own, as the pass
/// showed it (#13426): some while one column (or the user's chosen count) does not hold every slot and the footer, so
/// every tool stays on screen and one click away. A floating toolbar sizes its own window, and a toolbar collapsed to
/// an icon shows no rail. The next pass shows the column that many wider ([`toolbar_wrapped`]); the workspace keeps the
/// user's width.
fn fit_toolbar(app: &mut PhotocraftApp, ui: &egui::Ui, room: f32) {
    let layout = app.ui.docking.layout();
    let place = layout.place(&TOOLBAR.to_owned());
    let docked = place.as_ref().filter(|place| matches!(place, PanelPlace::Dock { .. })).and_then(|place| layout.column(place));
    let steps = docked.filter(|column| !column.iconic).and_then(|column| column.steps);
    let extra = steps.and_then(|steps| super::toolbar::fit_steps(app, ui, room, steps).map(|fit| fit.saturating_sub(steps))).unwrap_or(0);
    if app.dock_model.toolbar_extra != extra {
        app.dock_model.toolbar_extra = extra;
        // The pass is shown again with the new width at once, so the toolbar and the document area never show a
        // frame at the old one.
        ui.ctx().request_discard("the toolbar's columns changed to fit the window");
    }
}

/// The grid of the toolbar's column while [`fit_toolbar`] finds it must be wider than the user's steps: the tool rail's
/// grid with that many columns added to every width, and that many fewer columns to choose from. It is still a rail
/// grid, so a drag over the column keeps its name off the icons. The column keeps the user's steps, so its double arrow
/// names and switches the chosen width while the toolbar is wrapped. An edge drag counts its steps in this grid, so
/// [`wrapped_edge_steps`] adds the columns back.
fn toolbar_wrapped(app: &PhotocraftApp) -> Option<DockGrid> {
    let extra = app.dock_model.toolbar_extra;
    if extra == 0 {
        return None;
    }
    let mut sizes = DockSizes::of(app.ctx());
    sizes.rail_first += f32::from(extra) * sizes.rail_step;
    let mut grid = DockGrid::rail(super::toolbar::cells(app)).resolved(&sizes);
    grid.most = grid.most.saturating_sub(extra).max(1);
    Some(grid)
}

/// Turns the steps an edge drag of the toolbar asks for, counted in its grid `extra` columns wrapped
/// ([`toolbar_wrapped`]), into the chosen width: wider than shown chooses the width dragged to, which ends the wrap, and
/// narrower never widens the chosen width. A column's edge reports no gesture, so its steps are told from the double
/// arrow's by what asked: the arrow asks for its switched steps, on a click or an activation key, and those are
/// already the chosen width.
fn wrapped_edge_steps(app: &mut PhotocraftApp, ctx: &egui::Context, extra: u16, actions: &mut Vec<Action<String>>) {
    let layout = app.ui.docking.layout();
    let Some(chosen) = layout.place(&TOOLBAR.to_owned()).and_then(|place| layout.column(&place)).and_then(|column| column.steps) else { return };
    let activated = ctx.input(|input| {
        // Not `primary_clicked`, which ends after `max_click_duration`: the dock activates the arrow on a release
        // within the click distance however long the press was. After a release egui checks only that distance.
        (input.pointer.primary_released() && input.pointer.could_any_button_be_click())
            || input.key_pressed(egui::Key::Enter)
            || input.key_pressed(egui::Key::Space)
            || input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::Click))
    });
    let switched = ColumnArrow::Steps(chosen).switched_steps();
    let mut wider = false;
    actions.retain_mut(|action| {
        let Action::SetColumnSteps { panel, steps, .. } = action else { return true };
        if panel.as_str() != TOOLBAR || (activated && Some(*steps) == switched) {
            return true;
        }
        let dragged = steps.saturating_add(extra);
        if *steps > chosen {
            *steps = dragged;
            wider = true;
            return true;
        }
        *steps = dragged.min(chosen);
        *steps != chosen
    });
    if wider {
        // What fits at the shown width fits wider: the next pass counts the drag from the chosen width itself.
        app.dock_model.toolbar_extra = 0;
    }
}

fn tool_presets_floating_alone(app: &PhotocraftApp) -> bool {
    app.ui.docking.layout().floating.iter().any(|window| window.contains("toolPresets") && window.panels().count() == 1)
}

/// The inputs that affect [`layers_min_width`]: font readiness, UI density and active font stack scale.
fn layers_width_key(app: &PhotocraftApp) -> (bool, u8, u32) {
    let ctx = app.ctx();
    let fonts_ready = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT) > 0;
    let density = match app.session.prefs().interface.density {
        photocraft_engine::prefs::UiDensity::Compact => 0,
        photocraft_engine::prefs::UiDensity::Comfortable => 1,
    };
    let font_scale_bits = if fonts_ready { ctx.fonts(|f| f.definitions().font_data.values().next().map_or(0, |data| data.tweak.scale.to_bits())) } else { 0 };
    (fonts_ready, density, font_scale_bits)
}

/// The least width of the Layers, Channels and Paths panels, the column measured in the reference application (#28299).
const LAYERS_COLUMN_MIN: f32 = 208.0;

/// The least width of the Layers panel: [`LAYERS_COLUMN_MIN`], or what its widest header control needs with a large
/// interface font or the comfortable density. Below the width its filter bar, Blend/Opacity row and Lock/Fill row need
/// on single lines, the header stacks its controls, so each of them stays whole.
fn layers_min_width(app: &PhotocraftApp, fonts_ready: bool) -> f32 {
    use craft::layers::ui::filter::LayerFilterWords;
    use craft::layers::ui::rows::BlendRowsWords;
    use craft::theme::ControlSize;
    use craft::ui::runtime::env::Env;
    use craft::ui::runtime::words::CommonWords;
    use craft::ui::style::{StyleCx, TypeRole};

    if !fonts_ready {
        return LAYERS_COLUMN_MIN;
    }
    let ctx = app.ctx();
    StyleCx::with_root(ctx, |cx| {
        let tokens = cx.tokens;
        let env = Env::of_root(ctx);
        let common = env.words::<CommonWords>();
        let filter_words = env.words::<LayerFilterWords>();
        let blend_words = env.words::<BlendRowsWords>();

        let control = cx.control();
        let small = cx.control_of(ControlSize::Sm);
        let pad_x = 2.0 * tokens.space.pad.regular + 2.0 * tokens.stroke.thin;
        let label_gap = tokens.space.gap.inline;
        let caption_width = |word: &str| {
            let formatted = common.caption.fill(&[("caption", word)]);
            cx.text_width(TypeRole::Label, formatted.as_str())
        };

        // Percent NumberField with its popup-slider chevron: at least one number cell, wider if large text needs it.
        let percent_text = cx.text_width(TypeRole::Mono, "100 %") + 2.0 * control.pad_x + control.gap + control.icon;
        let percent_field = control.number.max(percent_text);

        // The type select of LayerFilterBar, fitted to the widest offered type between its magnifier and its chevron.
        let filter_labels = [
            &filter_words.kind,
            &filter_words.name,
            &filter_words.effect,
            &filter_words.mode,
            &filter_words.attribute,
            &filter_words.color,
            &filter_words.smart_objects,
            &filter_words.artboard,
            &filter_words.group,
        ];
        let widest_filter = filter_labels.iter().map(|label| cx.text_width(TypeRole::Label, label.as_str())).fold(0.0_f32, f32::max);
        let filter_select = (widest_filter + 2.0 * (control.pad_x + control.gap + control.icon)).min(tokens.size.length.field.md);

        // The captioned Opacity and Fill fields and the Lock caption with its five small toggles, each on its own line.
        let opacity = caption_width(blend_words.opacity.as_str()) + label_gap + percent_field;
        let fill = caption_width(blend_words.fill.as_str()) + label_gap + percent_field;
        let locks = caption_width(blend_words.lock.as_str()) + label_gap + 5.0 * small.height;

        let widest = [filter_select, opacity, fill, locks].into_iter().fold(0.0_f32, f32::max);
        LAYERS_COLUMN_MIN.max(widest + pad_x).ceil()
    })
}

/// Keep the specs while the language, toolbar shape, font/density metrics and floating Tool Presets limit are unchanged.
fn dock_specs(app: &mut PhotocraftApp) -> Arc<Tracked<DockSpecs>> {
    let lang = crate::i18n::current().code();
    let toolbar_cells = super::toolbar::cells(app);
    let toolbar_wrapped = toolbar_wrapped(app);
    let (fonts_ready, density, font_scale_bits) = layers_width_key(app);
    let held = &app.dock_model.specs;
    if held.lang != lang
        || held.toolbar_cells != toolbar_cells
        || held.toolbar_wrapped != toolbar_wrapped
        || held.tool_presets_floating_alone != tool_presets_floating_alone(app)
        || held.fonts_ready != fonts_ready
        || held.density != density
        || held.font_scale_bits != font_scale_bits
        || held.labels.is_empty()
    {
        app.dock_model.specs = Arc::new(Tracked::new(DockSpecs::of(app)));
    }
    Arc::clone(&app.dock_model.specs)
}

/// What the dock reads of `panel`: its name, icon, least size, group heights, float size and, for the toolbar, the grid
/// its column is whole steps of and its float in the main window.
fn spec(specs: &DockSpecs, panel: &str) -> PanelSpec {
    if panel == CANVAS {
        let least = SizeLimits::at_least(egui::vec2(CANVAS_MIN[0], CANVAS_MIN[1]));
        return PanelSpec::new(specs.documents.clone()).canvas().limits(least).allow_native(false);
    }
    let Some(entry) = registry::entry(panel) else { return PanelSpec::new(panel.to_owned()) };
    let label = specs.labels.iter().find(|(id, _)| id == panel).map_or_else(|| (entry.label)(), |(_, label)| label.clone());
    let brush_widths = specs.brush_settings_widths.filter(|_| panel == TRANSIENT_PANEL);
    let least_width = if panel == "toolPresets" && specs.tool_presets_floating_alone {
        TOOL_PRESETS_FLOAT_WIDTH
    } else if panel == "layers" {
        specs.layers_min_width
    } else if matches!(panel, "channels" | "paths") {
        LAYERS_COLUMN_MIN
    } else {
        brush_widths.map_or(entry.min[0], |widths| widths.least.max(entry.min[0]))
    };
    let mut spec = PanelSpec::new(label).icon(IconSpec::svg(IconId::new(entry.icon))).limits(SizeLimits::at_least(egui::vec2(least_width, entry.min[1])));
    if let Some(heights) = entry.heights {
        spec = spec.heights(heights);
    }
    if let Some(widths) = brush_widths {
        spec = spec.flyout_width(widths.opening);
    }
    if let Some([width, height]) = entry.float_size {
        spec = spec.float_size(egui::vec2(width, height));
    }
    if panel == TOOLBAR {
        // The toolbar floats in the main window, as production's: its tooltips and tool flyouts
        // open beside the one-button-wide rail, which its own OS window would clip.
        let grid = specs.toolbar_wrapped.unwrap_or_else(|| DockGrid::rail(specs.toolbar_cells));
        spec = spec.grid(grid).allow_native(false).allow_float_resize(false);
    }
    spec
}

/// The registry's panels as the dock asks for them.
struct Panels<'a> {
    app: &'a mut PhotocraftApp,
    /// The window's own shell while the dock area runs under another one ([`show_over_hidden`]): the canvas reads this.
    shell: Option<ShellCx>,
}

impl DockPanels<String> for Panels<'_> {
    /// A panel body is a memoized view keyed by its version (#16118).
    fn body(&mut self, panel: &String, ui: &mut egui::Ui, _: &mut BodyCx<'_>) {
        self.app.framework.windows.note(panel, ui);
        // Here and not in the body, which may be replayed.
        if self.app.ui.flyout.as_ref() == Some(panel) {
            self.app.dock_model.flyout_layer = overlay::drawing_parent(ui.ctx());
        }
        if panel == CANVAS {
            body(self.app, ui, panel);
        } else {
            super::region_versions::show_panel(self.app, ui, panel);
        }
    }

    /// The version of what the dock shows for a panel, which keys its column and the docked tree. The document group
    /// includes the status bar beside its memoized canvas view. A panel whose body does not show
    /// (a tab behind another, in a minimized group or an icon column without its flyout) shows only its title and icon,
    /// which every version holds.
    fn content(&self, panel: &String) -> Option<u64> {
        match panel.as_str() {
            CANVAS => Some(super::region_versions::canvas_dock(self.app)),
            TOOLBAR => Some(super::region_versions::toolbar(self.app)),
            id if !is_front(self.app, id) => Some(super::region_versions::hidden_panel(self.app)),
            id => {
                // The dock feeds the version of every panel body it shows, replayed or run, in each pass.
                if id == "properties" {
                    super::properties_shown(self.app.ctx());
                }
                Some(super::region_versions::panel(self.app, id))
            }
        }
    }

    /// The document area shows apart from the docked tree: what it shows follows the pointer, so a move over it runs
    /// only the document area while the tree and every panel in it replay. Its group view (`group_view`) is shown
    /// for every tab of the canvas group.
    fn group_view_apart(&self, panels: &[String], _active: usize) -> bool {
        panels.iter().any(|panel| panel == CANVAS)
    }

    /// The canvas group is the document area: it draws its own tabs and documents in the group's rect. The toolbar's
    /// group is its rail, which takes the group's full rect and measures its height at a width.
    fn group_view(&mut self, panels: &[String], _: usize, ui: &mut egui::Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if panels.iter().any(|panel| panel == TOOLBAR) {
            return Some(match at {
                GroupAt::Measure(width) => super::toolbar::measure(self.app, ui, width),
                GroupAt::Show(rect) => {
                    self.app.framework.windows.note(TOOLBAR, ui);
                    // The rail is a memoized view of the framework: it replays while nothing it reads changed.
                    super::toolbar::toolbar(self.app, ui);
                    fit_toolbar(self.app, ui, rect.height());
                    rect.height()
                }
            });
        }
        if !panels.iter().any(|panel| panel == CANVAS) {
            return None;
        }
        match at {
            // Protected, the canvas never sits in a flyout, which is what measures.
            GroupAt::Measure(_) => Some(CANVAS_MIN[1]),
            GroupAt::Show(rect) => {
                match self.shell.clone() {
                    Some(shell) => with_values(ui, |values| shell.put(values), |ui| crate::canvas::document_area(self.app, ui)),
                    None => crate::canvas::document_area(self.app, ui),
                }
                Some(rect.height())
            }
        }
    }

    fn panel_rows(&mut self, panel: &String) -> Vec<PanelRow> {
        customized_rows(self.app, panel)
    }

    /// A panel tab's menu and a collapsed icon's menu end with Auto-Show Hidden Panels and Interface Options…, after the
    /// dock's Collapse to Icons (Expand Panels) and Auto-Collapse Iconic Panels rows (#11405).
    fn tab_rows(&mut self, _panel: &String) -> Vec<PanelRow> {
        tab_rows(self.app)
    }

    /// A panel whose menu ends with its closing rows (`PanelEntry::closing_rows_only`) keeps only the dock's Close and
    /// Close Tab Group; every other panel keeps every row the dock shows.
    fn show_dock_menu_command(&self, panel: &String, command: DockCommands) -> bool {
        let closing_only = registry::entry(panel).is_some_and(|entry| entry.closing_rows_only);
        !closing_only || matches!(command, DockCommands::ClosePanel | DockCommands::CloseGroup)
    }

    /// Close and Close Tab Group are greyed while the panel holds them (`PanelEntry::close_held`).
    fn dock_command_enabled(&self, panel: &String, command: DockCommands) -> bool {
        !matches!(command, DockCommands::ClosePanel | DockCommands::CloseGroup) || !registry::entry(panel).is_some_and(|entry| (entry.close_held)(self.app))
    }

    fn panel_menu_button(&self, panel: &String) -> bool {
        registry::entry(panel).is_some_and(|entry| entry.menu_button)
    }
}

/// The panel whose flyout keeps every row uncoloured whatever Edit › Menus says, as measured in the reference
/// application (#14447): the settings are still stored.
const MENUS_IGNORED_BY: &str = "layers";

/// The command a panel menu row runs, which names it in Edit › Menus ([`MenuCustomization::panel_item_id`]); `None`
/// for a separator, a submenu and a dock row.
pub(crate) fn panel_row_command(row: &PanelRow) -> Option<&CommandRef> {
    match row {
        PanelRow::Command(command) | PanelRow::Labelled(_, command) | PanelRow::Alternated(command, _) | PanelRow::Shortcut(command, _) => Some(command),
        PanelRow::Keyed(_, row) | PanelRow::Tinted(_, row) | PanelRow::Hidden(row) => panel_row_command(row),
        _ => None,
    }
}

/// What names a panel menu row in Edit › Menus ([`MenuCustomization::panel_item_id`]): its command's key, or, for a
/// submenu row that has no command, the key it carries; `None` for a separator and a dock row.
pub(crate) fn panel_row_key(row: &PanelRow) -> Option<String> {
    match row {
        PanelRow::Keyed(part, inner) if matches!(**inner, PanelRow::SubmenuEnabled(..)) => Some(part.to_string()),
        PanelRow::Keyed(_, row) | PanelRow::Tinted(_, row) | PanelRow::Hidden(row) => panel_row_key(row),
        row => panel_row_command(row).map(CommandRef::key),
    }
}

/// Panel `panel`'s own flyout rows with Edit › Menus applied (#14447): the rows it hides marked hidden (the dock leaves
/// them out and ends the flyout with Show All Menu Items) and, while Show Menu Colors is on, the coloured rows tinted.
/// The Layers flyout keeps every row as it is.
pub(crate) fn customized_rows(app: &PhotocraftApp, panel: &str) -> Vec<PanelRow> {
    let Some(entry) = registry::entry(panel) else { return Vec::new() };
    // Keyboard Shortcuts and Menus list `entry.rows`, whose labels don't follow the targeted channel.
    let rows = if panel == "channels" { super::channels_panel::shown_panel_rows(app) } else { (entry.rows)(app) };
    if panel == MENUS_IGNORED_BY {
        return rows;
    }
    let prefs = app.session.prefs();
    customize_rows(rows, panel, &prefs.menus, prefs.interface.show_menu_colors)
}

fn customize_rows(rows: Vec<PanelRow>, panel: &str, menus: &MenuCustomization, colors: bool) -> Vec<PanelRow> {
    rows.into_iter()
        .map(|row| {
            let row = match row {
                PanelRow::Submenu(label, rows) => PanelRow::Submenu(label, customize_rows(rows, panel, menus, colors)),
                row => row,
            };
            let Some(id) = panel_row_key(&row).map(|key| MenuCustomization::panel_item_id(panel, &key)) else { return row };
            let tint = colors.then(|| menus.colors.get(&id).and_then(|name| crate::menus::menu_tint(name))).flatten();
            let row = match tint {
                Some(tint) => PanelRow::tinted(tint, row),
                None => row,
            };
            if menus.is_hidden(&id) { PanelRow::hidden(row) } else { row }
        })
        .collect()
}

/// The preference Auto-Show Hidden Panels sets, as Preferences › Workspace shows it.
const AUTO_SHOW_HIDDEN_PANELS: &str = "workspace.autoShowHiddenPanels";

/// The preference Auto-Collapse Iconic Panels sets, as Preferences › Workspace shows it.
const AUTO_COLLAPSE_ICON_PANELS: &str = "workspace.autoCollapseIconPanels";

/// The command the tab menu's Interface Options… row runs: Preferences open at Workspace, which holds the settings of the two toggles above it.
pub(crate) const INTERFACE_OPTIONS: &str = "edit.preferences.workspace";

/// The `prefs.set` that turns Auto-Show Hidden Panels over from its value now: the tab menu's row runs it, and its
/// state checks the row while the preference is on.
fn auto_show_toggle(app: &PhotocraftApp) -> CommandRef {
    let on = app.session.prefs().workspace.auto_show_hidden_panels;
    CommandRef::with_params("prefs.set", json!({"path": AUTO_SHOW_HIDDEN_PANELS, "value": !on}))
}

/// The label of a shortcut is the command's definition, independent of its current selection or state.
fn shortcut_command_label(app: &PhotocraftApp, command: &CommandRef) -> String {
    static APP_LABELS: std::sync::LazyLock<std::collections::HashMap<&'static str, &'static str>> = std::sync::LazyLock::new(|| {
        let mut labels = std::collections::HashMap::new();
        for (id, label, ..) in photocraft_engine::prefs::bindable_items() {
            labels.entry(id).or_insert(label);
        }
        for &(_, label, _, id) in crate::menu_catalog::CATALOG {
            if label != "---" {
                labels.entry(id).or_insert(label.trim_end_matches('…'));
            }
        }
        labels
    });
    let language = crate::i18n::current();
    if let Some(&label) = APP_LABELS.get(command.id.as_str()) {
        return crate::i18n::tr_id(language, &command.id, label).to_owned();
    }
    let resolved = craft::ui::runtime::commands::resolve(app.ctx(), command.clone());
    let label = resolved.catalog_label.as_deref().unwrap_or(&command.id);
    crate::i18n::tr_id(language, &command.id, label).to_owned()
}

/// The shortcut catalog includes commands from every selection state.
fn shortcut_flyout_commands(app: &PhotocraftApp) -> Vec<(String, String, String, CommandRef)> {
    fn walk(rows: &[PanelRow], panel: &str, title: &str, prefix: &str, app: &PhotocraftApp, out: &mut Vec<(String, String, String, CommandRef)>) {
        for row in rows {
            match row {
                PanelRow::Submenu(label, children) => walk(children, panel, title, &format!("{prefix}{} \u{203a} ", label.as_str()), app, out),
                PanelRow::Keyed(_, inner) | PanelRow::Tinted(_, inner) | PanelRow::Hidden(inner) => {
                    walk(std::slice::from_ref(&**inner), panel, title, prefix, app, out);
                }
                _ => {
                    let Some(command) = panel_row_command(row) else { continue };
                    let label = match row {
                        PanelRow::Labelled(label, _) => label.as_str().to_owned(),
                        _ => shortcut_command_label(app, command),
                    };
                    out.push((panel.to_owned(), title.to_owned(), format!("{prefix}{label}"), command.clone()));
                }
            }
        }
    }
    let mut rows = Vec::new();
    for entry in registry::PANELS {
        let items = match entry.id {
            "properties" => super::properties::shortcut_rows(),
            "layers" => super::layers_panel_ui::shortcut_rows(app),
            "actions" => super::actions::menu::shortcut_rows(),
            // A saved set's row is a file-specific UI action that opens a replace prompt, not an engine command: it
            // stays in the live flyout and the Menus tab, and this list never reads the sets from disk.
            id if id == super::preset_browser::TOOL_PRESETS.id => super::preset_browser::tool_presets_fixed_rows(),
            _ => (entry.rows)(app),
        };
        walk(&items, entry.id, &(entry.label)(), "", app, &mut rows);
    }
    rows
}

/// Shortcut rows ordered by panel name and command label.
pub(crate) fn shortcut_panel_rows(app: &PhotocraftApp) -> Vec<(String, String, CommandRef)> {
    let lang = crate::i18n::Lang::from_pref(&app.session.prefs().interface.language);
    let mut rows: Vec<_> =
        crate::i18n::with_language(lang, || shortcut_flyout_commands(app)).into_iter().map(|(_, title, label, command)| (title, label, command)).collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows
}

/// The host's rows of a panel tab's and a collapsed icon's menu: Auto-Show Hidden Panels, checked from the preference,
/// and Interface Options…, which opens Preferences › Workspace.
pub(crate) fn tab_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    vec![
        PanelRow::Labelled(Label::from(tl!("Auto-Show Hidden Panels").to_string()), auto_show_toggle(app)),
        PanelRow::Labelled(Label::from(tl!("Interface Options…").to_string()), CommandRef::new(INTERFACE_OPTIONS)),
    ]
}

/// The state of the tab menu's Auto-Show Hidden Panels row: checked while the preference is on.
fn tab_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    vec![(auto_show_toggle(app), CommandState::new().checked(app.session.prefs().workspace.auto_show_hidden_panels))]
}

/// [`tab_states`], derived from the preference it reads, for the dock's command source. The source runs nothing: the
/// row's `prefs.set` runs as an engine command.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<crate::app::framework::SourceStates> {
    crate::app::framework::derived_states(app, name, &app.session.prefs().workspace.auto_show_hidden_panels, || tab_states(app))
}

/// Draws panel `id`'s body in `ui`, the group's body room. Each body fills that room and scrolls itself.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: &str) {
    let Some(entry) = registry::entry(id) else { return };
    (entry.body)(app, ui);
    // A body can start or end a type edit (the canvas is one): the panel windows shown after it read the new state (#28596).
    crate::type_tool::note_text_edit_open(app, ui.ctx());
}

/// The layer of the open flyout while it stays open whatever is clicked beside it, as a docked panel does: `None` with
/// auto-collapse, which closes it when the focus leaves it.
pub(crate) fn standing_flyout(app: &PhotocraftApp) -> Option<egui::Id> {
    let stands = app.ui.flyout.is_some() && !app.session.prefs().workspace.auto_collapse_icon_panels;
    app.dock_model.flyout_layer.filter(|_| stands)
}

/// The panels Shift+Tab shows in Full Screen Mode: every one but the toolbar, which stays hidden though it shares the
/// left dock with the panel columns there (#28305). `None` while Shift+Tab shows nothing there, and while the pointer
/// at the left edge reveals a toolbar that is docked there alone, in the one column of the start dock. Kept in the model, since a new set runs the dock again.
fn all_but_toolbar(app: &mut PhotocraftApp, ui: &egui::Ui) -> Option<Arc<Tracked<BTreeSet<PanelKey>>>> {
    let shell = Env::of(ui).get::<ShellEntry>().0?;
    // Under the panels Tab shows, Shift+Tab hides the right dock and the toolbar stays.
    if !(shell.dock_flipped() && shell.dock_visible(PaneEdge::End)) {
        return None;
    }
    let layout = app.ui.docking.layout();
    // The toolbar never shares a column, so a start dock of one column holding it has the toolbar alone.
    let toolbar_alone = matches!(layout.place(&TOOLBAR.to_owned()), Some(PanelPlace::Dock { ref path, .. })
        if matches!(layout.root.as_ref().and_then(|root| node_at(root, path)),
            Some(Node::Dock { side: DockEdge::Start, columns, .. }) if columns.len() == 1));
    if shell.edge_revealed(RevealEdge::Start) && toolbar_alone {
        return None;
    }
    let keep: BTreeSet<PanelKey> = layout.panels().into_iter().filter(|panel| panel.as_str() != TOOLBAR).map(PanelKey::of).collect();
    if *app.dock_model.drops_toolbar != Tracked::new(keep.clone()) {
        app.dock_model.drops_toolbar = Arc::new(Tracked::new(keep));
    }
    Some(Arc::clone(&app.dock_model.drops_toolbar))
}

/// Draws the workspace, the canvas included, in the room `ui` has left. Shift+Tab usually keeps
/// the toolbar. In Standard mode it hides the toolbar with the panel column immediately to its right,
/// and in Full Screen Mode it shows every docked panel without the toolbar.
///
/// The area shows the live workspace, or for one pass the one that showed the Layers panel ([`keep_layers_name`]), and
/// writes none of it; the actions the area itself reads in that one pass are dropped, as they were read against a
/// workspace that is no longer live. Every change of the pass reaches [`apply`] once, after
/// the pass: the area's own (tab picks, drops, menu rows, divider drags, window moves), then what the bodies asked
/// for while it ran (`show_panel` and the other [`apply`] callers), then the panels hidden under the lock ([`hide`]).
/// Each pass applies only its own input: the area reads the pass's pointer and the files dropped on it, and a second pass
/// in the same frame gets neither again, so nothing applies twice. A divider drag or window move changes the workspace at each step and remembers the layout
/// once, when it commits: the area's `edit` says whether its gesture is still running.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, panels_hidden: bool) {
    let ctx = ui.ctx().clone();
    // The floating panel windows' input hooks run as the area shows them: what the pass did to a type edit so far (#28596).
    crate::type_tool::note_text_edit_open(app, &ctx);
    let locked = app.workspaces.set.locked;
    // A press in the Color Picker of a style must not close the flyout it was opened from: a paragraph style's picker ends
    // with its panel. Nor may one in the options dialog of a character style: its panel or Properties may be the flyout.
    let of_flyout = |panel: &str| app.ui.flyout.as_deref() == Some(panel);
    let under_picker = app.ui.type_panels.color_target.as_ref().is_some_and(|target| of_flyout(target.kind.panel()))
        || ((of_flyout("characterStyles") || of_flyout("properties")) && crate::type_panels_ui::options_dialog::current(app).is_some());
    let auto_collapse = app.session.prefs().workspace.auto_collapse_icon_panels && !under_picker;
    // A flyout stays open only while its panel is in a column collapsed to icons.
    if app.ui.flyout.as_ref().is_some_and(|panel| !app.ui.docking.layout().opens_in_flyout(panel)) {
        app.ui.flyout = None;
    }
    let flyout = app.ui.flyout.clone();
    app.dock_model.flyout_requested = false;
    // A change hid the Layers panel while a name was typed in it: this pass draws the workspace that showed it, so
    // the panel ends the rename, and the live one comes back after the area.
    let hidden_from = app.dock_model.layers_name.hidden_from.take().filter(|(doc, _)| app.session.active().is_some_and(|st| st.doc.id == *doc));
    let live = hidden_from.map(|(_, before)| std::mem::replace(&mut app.ui.docking, before));
    app.dock_model.layers_name.commit = live.is_some();
    let workspace = app.ui.docking.clone();
    let specs = dock_specs(app);
    // The columns the specs add to the toolbar's grid: the pass's fit may change them while it runs.
    let toolbar_extra = app.dock_model.toolbar_extra;
    let keeps_toolbar = Arc::clone(&app.dock_model.keeps_toolbar);
    let without_toolbar = all_but_toolbar(app, ui);
    let layout = workspace.layout();
    let hide_toolbar = panels_hidden
        && app.ui.view.screen_mode == ScreenMode::Standard
        && matches!(layout.place(&TOOLBAR.to_owned()), Some(PanelPlace::Dock { ref path, column: 0, .. })
            if matches!(layout.root.as_ref().and_then(|root| node_at(root, path)),
                Some(Node::Dock { side: DockEdge::Start, columns, .. }) if columns.len() == 2));
    let shell = Env::of(ui).get::<ShellEntry>().0;
    let over_hidden = kept_over_hidden(app, shell.as_ref(), panels_hidden && !hide_toolbar);
    // A flyout hidden with the panels opens anew when they show again.
    let shown_flyout = flyout.clone().filter(|panel| {
        let kept = over_hidden.as_ref().is_some_and(|keep| keep.contains(&PanelKey::of(panel)));
        let shows = |shell: &ShellCx| layout.place(panel).is_some_and(|place| shows_place(shell, layout, &place));
        kept || shell.as_ref().is_none_or(shows)
    });
    // The dock keeps named panels only while the shell says that it hides the panels alone, so after Tab it is told that.
    // Shift+Tab in Full Screen flips the docks to show, which would make the dock show every panel, so the flip is left out.
    let own_shell = shell.filter(|_| over_hidden.is_some());
    let dock_shell = own_shell.clone().map(|shell| shell.with_chrome_hidden(false).with_panels_hidden(true).with_dock_flipped(false));
    // A dock revealed at a window edge covers the canvas instead of taking room from it (#19876).
    // A tab's right click opens its short tab menu (#11405, #27828); the panel menu button keeps the panel's own menu,
    // which starts with Tab Group, the tabs of the panel's group (#19814).
    let config = DockConfig::default()
        .group_order_items(true)
        .tab_context_menu(true)
        .tab_group_item(true)
        // A line marks the edge a panel docks at, a frame and a tinted tab strip the group it joins, and nothing a panel
        // that will only float (#28297).
        .drop_marks(DropMarks::Lines)
        .native_windows(cfg!(not(target_arch = "wasm32")))
        .overlay_edge_reveals(true);
    let output: DockAreaOutput<String> = {
        let mut panels = Panels { app: &mut *app, shell: own_shell };
        let mut area = DockArea::new(tl!("Panels").to_string(), Bind::given(workspace), &*specs, &mut panels, config);
        if locked {
            area = area.locked();
        }
        if auto_collapse {
            area = area.auto_collapse();
        }
        if let Some(keep) = over_hidden.as_deref() {
            area = area.hide(HidePanels::Except(keep));
        } else if panels_hidden {
            area = area.hide(if hide_toolbar { HidePanels::All } else { HidePanels::Except(&keeps_toolbar) });
        } else if let Some(keep) = &without_toolbar {
            area = area.hide(HidePanels::Except(keep));
        }
        let show = |ui: &mut egui::Ui| match dock_shell {
            Some(shell) => with_values(ui, |values| shell.put(values), |ui| area.flyout(Bind::given(flyout)).show(ui)),
            None => area.flyout(Bind::given(flyout)).show(ui),
        };
        // Hiding the toolbar with its side's panels leaves that side's edge reveal strip free, as the shell does for the
        // sides it hides itself: the canvas then takes the same room as after Tab.
        if hide_toolbar {
            let mut room = ui.max_rect();
            if crate::direction::is_rtl() {
                room.max.x -= craft::ui::shell::EDGE_REVEAL_STRIP;
            } else {
                room.min.x += craft::ui::shell::EDGE_REVEAL_STRIP;
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(room), show).inner
        } else {
            show(ui)
        }
    };
    #[cfg(test)]
    {
        probe::record_windows(&ctx, app.ui.docking.layout(), &output.windows);
        probe::record_columns(&ctx, &output.columns);
    }
    super::libraries_panel::tick(app);
    let DockAreaOutput { mut actions, requested, events, error, edit, window_files, .. } = output;
    if let Some(live) = live {
        app.ui.docking = live;
        app.dock_model.layers_name.commit = false;
        app.dock_model.layers_name.editing = None;
        // The area read its input against the workspace that showed the panel, not the live one: an action of its own
        // (a group-relative move, a tab pick) could meet other panels in its group here. Its input of this one pass is
        // dropped; the panels' own requests name their panels and are checked against the live workspace below.
        actions.clear();
        ctx.request_repaint();
    }
    if toolbar_extra > 0 {
        wrapped_edge_steps(app, &ctx, toolbar_extra, &mut actions);
    }
    if let Some(error) = error {
        app.ui.status = format!("{}: {}", tl!("Invalid panel layout"), error.error);
    }
    // A gesture whose divider or window went away can stop without an end event: it is over once no button is down.
    let dragged = app.dock_model.dragging;
    let dragging = dragging(&edit).unwrap_or_else(|| dragged && ctx.input(|i| i.pointer.any_down()));
    app.dock_model.dragging = dragging;
    let changes: Vec<Action<String>> = actions.into_iter().chain(requested).collect();
    let applied = !changes.is_empty()
        && match apply(app, changes) {
            Ok(_) => true,
            Err(error) => {
                app.ui.status = error;
                false
            }
        };
    // A drag that ends with no change of its own in this pass still saves the steps it held.
    if !applied && !dragging && (dragged || edit.ended().is_some()) {
        crate::dock::persist(app);
    }
    for panel in std::mem::take(&mut app.dock_model.hides) {
        if is_shown(app, &panel)
            && let Err(error) = hide(app, panel)
        {
            app.ui.status = error;
        }
    }
    for event in events {
        match event {
            // The same preference as Preferences › Workspace, set through `prefs.set` as that page sets it.
            DockEvent::ToggleAutoCollapse => {
                let value = !app.session.prefs().workspace.auto_collapse_icon_panels;
                if let Err(error) = app.run("prefs.set", json!({"path": AUTO_COLLAPSE_ICON_PANELS, "value": value})) {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
            // Auto-collapse can report the canvas press again while the new note's
            // editor is taking focus. Only ignore dismissal of that same flyout.
            DockEvent::FlyoutChanged { panel: None } if app.dock_model.flyout_focus.is_some_and(|(id, _)| app.ui.flyout.as_deref() == Some(id)) => {}
            DockEvent::FlyoutChanged { panel } if !app.dock_model.flyout_requested => app.ui.flyout = panel,
            _ => {}
        }
    }
    // A flyout this pass dismissed or replaced is not shown: a command in the next frame that opens it again waits.
    let shown_flyout = shown_flyout.filter(|panel| app.ui.flyout.as_ref() == Some(panel));
    if app.dock_model.flyout_shown != shown_flyout {
        app.dock_model.flyout_shown = shown_flyout;
        // A rename that waited for its flyout goes on in the next pass.
        if app.layers_rename.is_some() {
            ctx.request_repaint();
        }
    }
    if let Some((panel, target)) = app.dock_model.flyout_focus.take()
        && app.ui.flyout.as_deref() == Some(panel)
    {
        let _ = focus::request(&ctx, FocusTarget::Doc(target));
    }
    // Files dropped on a floating panel's own window open as documents, and the main window comes forward.
    if !window_files.is_empty() {
        let files = window_files.into_iter().flat_map(|dropped| dropped.files).collect();
        app.open_dropped(&ctx, files, crate::file_open::DropTo::Window);
    }
}

/// The actions that give the end dock the total width `total`, its columns scaled within their bounds. Empty when
/// there is no end dock, the width is not a positive number or the columns already have it.
pub(crate) fn width_actions(app: &PhotocraftApp, ctx: &egui::Context, total: f32) -> Vec<Action<String>> {
    if !total.is_finite() || total <= 0.0 {
        return Vec::new();
    }
    // `dockWidth` is a model width: plan it with the toolbar's own grid, not the wider one a short window shows.
    let specs = DockSpecs { toolbar_wrapped: None, ..DockSpecs::of(app) };
    DockSizes::of(ctx).resize_side(app.ui.docking.layout(), DockEdge::End, &|panel: &String| spec(&specs, panel), total)
}

// ---------------------------------------------------------------------------------------------------------------
// The control protocol's panel ids (`docs/control-protocol.md:770-800`).
// ---------------------------------------------------------------------------------------------------------------

/// Runs a `window.panel.*`, `window.toggle.<panel>`, `type.panels.*` or `ui.dock` command; `None` for an id that is
/// not one of them. `window.panel.modifierKeys` is the Window menu's (its params latch the modifier keys), and the
/// `window.workspace.*` ids run where the menu runs them.
pub(crate) fn command(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let result = match id {
        "window.panel.modifierKeys" => return None,
        "ui.dock" => ui_dock(app, params),
        "window.panel" | "window.panel.activate" => fields(params).and_then(|fields| {
            let panel = required_panel(&fields)?;
            toggled(app, &panel, Some(true))
        }),
        "window.panel.group" => group_command(app, params),
        "window.panel.layout" => match params.get("action") {
            Some(action) => {
                serde_json::from_value::<Action<String>>(action.clone()).map_err(|error| error.to_string()).and_then(|action| run(app, vec![action]))
            }
            None => Err("action is required".into()),
        },
        "window.panel.move" => move_command(app, params),
        "window.panel.float" => float_command(app, params),
        "window.panel.dock" => dock_command(app, params),
        "window.panel.close" => one_panel(app, params, Action::close),
        "window.panel.closeGroup" => one_panel(app, params, Action::close_group),
        "window.panel.closeOthers" => one_panel(app, params, Action::close_others),
        "window.panel.minimize" => minimize_command(app, params),
        "window.panel.iconic" => iconic_command(app, params),
        "window.panel.window" => window_command(app, params),
        // Opening the Character or Paragraph panel from the type tool never hides it (`view_cmds/dispatch.rs:303`).
        "type.panels.character" => toggled(app, "character", Some(true)),
        "type.panels.paragraph" => toggled(app, "paragraph", Some(true)),
        _ => {
            let panel = toggle_panel(id)?;
            show_param(params).and_then(|show| toggled(app, panel, show))
        }
    };
    Some(result)
}

/// The panel a toggle id names: `window.panel.<panel>`, `window.toggle.<panel>`, or `type.panels.<panel>` for the type
/// panels that have no command of their own.
pub(crate) fn toggle_panel(id: &str) -> Option<&'static str> {
    let name = id
        .strip_prefix("window.panel.")
        .or_else(|| id.strip_prefix("window.toggle."))
        .or_else(|| id.strip_prefix("type.panels.").filter(|name| matches!(*name, "characterStyles" | "paragraphStyles" | "glyphs")))?;
    registry::normalize(name)
}

/// The `show` (or `on`) param of a panel toggle: `None` toggles.
pub(crate) fn show_param(params: &Value) -> Result<Option<bool>, String> {
    match params.get("show").or_else(|| params.get("on")) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_bool().map(Some).ok_or_else(|| "show must be a boolean".into()),
    }
}

/// [`show_panel`] with the protocol's answer.
fn toggled(app: &mut PhotocraftApp, panel: &str, show: Option<bool>) -> Result<Value, String> {
    let shown = show_panel(app, panel, show)?;
    Ok(json!({"panel": panel, "shown": shown, "layout": app.ui.docking.layout()}))
}

/// Runs `actions` through [`apply`] with the protocol's answer.
fn run(app: &mut PhotocraftApp, actions: Vec<Action<String>>) -> Result<Value, String> {
    let closed = apply(app, actions)?;
    Ok(json!({"layout": app.ui.docking.layout(), "closed": closed}))
}

/// The params as an object, panels named by id or label and `onto` standing for `anchor`. The canvas may be an
/// anchor or a target, since docks and frames open beside it.
fn fields(params: &Value) -> Result<Map<String, Value>, String> {
    let mut fields = match params {
        Value::Null => Map::new(),
        Value::Object(fields) => fields.clone(),
        _ => return Err("params must be an object".into()),
    };
    if let Some(onto) = fields.remove("onto") {
        fields.entry("anchor").or_insert(onto);
    }
    for key in ["panel", "anchor", "before", "target"] {
        match fields.get(key) {
            None | Some(Value::Null) => {}
            Some(value) => {
                // Docks and frames open beside the canvas, so it may be an anchor or a target.
                let canvas = key != "panel" && value.as_str().is_some_and(|raw| raw.trim().eq_ignore_ascii_case(CANVAS));
                let panel = if canvas { Some(CANVAS) } else { value.as_str().and_then(registry::normalize) };
                let panel = panel.ok_or_else(|| format!("{key} must name a registered panel"))?;
                fields.insert(key.into(), json!(panel));
            }
        }
    }
    Ok(fields)
}

/// The panel a normalized param names.
fn named(fields: &Map<String, Value>, key: &str) -> Option<String> {
    fields.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn required_panel(fields: &Map<String, Value>) -> Result<String, String> {
    named(fields, "panel").ok_or_else(|| "panel must name a registered panel".into())
}

fn flag(fields: &Map<String, Value>, key: &str) -> bool {
    fields.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// What a move or float takes along: the panel, its group (`group: true`) or its dock column (`column: true`).
fn unit(fields: &Map<String, Value>, panel: String) -> DragUnit<String> {
    if flag(fields, "column") {
        DragUnit::Column(panel)
    } else if flag(fields, "group") {
        DragUnit::Group(panel)
    } else {
        DragUnit::Panel(panel)
    }
}

/// Where a `zone` param puts a unit beside `anchor`: `tab` (the default) joins its tabs before `before`; `center`
/// joins them at the end; `left`, `right`, `top`/`above` and `bottom`/`below` go beside its group.
fn destination(fields: &Map<String, Value>, anchor: String) -> Result<DockTo<String>, String> {
    let zone = match fields.get("zone") {
        None | Some(Value::Null) => "tab",
        Some(zone) => zone.as_str().ok_or("zone must be tab, center, left, right, top, bottom, above or below")?,
    };
    let rtl = crate::direction::is_rtl();
    let side = match zone {
        "tab" => return Ok(DockTo::tabs(anchor, named(fields, "before"))),
        "center" => DockSide::Center,
        "left" if rtl => DockSide::End,
        "left" => DockSide::Start,
        "right" if rtl => DockSide::Start,
        "right" => DockSide::End,
        "top" | "above" => DockSide::Top,
        "bottom" | "below" => DockSide::Bottom,
        _ => return Err("zone must be tab, center, left, right, top, bottom, above or below".into()),
    };
    Ok(DockTo::beside(anchor, side))
}

/// Runs `f` with the dock scene of the live workspace, for the framework's panel commands and moves.
fn with_scene<R>(app: &PhotocraftApp, f: impl FnOnce(&DockScene<'_, String>) -> R) -> R {
    // The moves and Dock Panel built here never read the space's bounds: `window.panel.float` gives its own rect.
    let sizes = DockSizes::of(app.ctx());
    let space = FloatSpace::new(egui::Rect::NOTHING, &sizes);
    let policy = |panel: &String| permissions(panel);
    let workspace = &app.ui.docking;
    let scene = DockScene::new(workspace.layout(), &space, app.workspaces.set.locked, &policy).floated(workspace.floated());
    f(&scene)
}

/// `window.panel.move {panel, anchor, zone?, before?, group?, placement?}`.
fn move_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let anchor = named(&fields, "anchor").ok_or("anchor must name a registered panel")?;
    let actions = match fields.get("placement") {
        Some(placement) => {
            let placement: DockPlacement<String> = serde_json::from_value(placement.clone()).map_err(|error| error.to_string())?;
            vec![if flag(&fields, "group") { Action::move_group(panel, Target::at(anchor, placement)) } else { Action::move_beside(panel, anchor, placement) }]
        }
        None => {
            let to = destination(&fields, anchor)?;
            let unit = unit(&fields, panel);
            with_scene(app, |scene| move_actions(scene, &unit, to)).map_err(|error| error.to_string())?
        }
    };
    run(app, actions)
}

/// The window rect of a float: the `x`, `y`, `width` and `height` params, or (400, 140) and the panel's float size,
/// 300 × 400 without one.
fn float_rect(fields: &Map<String, Value>, panel: &str) -> Result<egui::Rect, String> {
    let size = registry::entry(panel).and_then(|entry| entry.float_size).unwrap_or(FLOAT_SIZE);
    let number = |key: &str, default: f32| match fields.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_f64().map(|v| v as f32).ok_or_else(|| format!("{key} must be a number")),
    };
    let (x, y) = (number("x", FLOAT_AT[0])?, number("y", FLOAT_AT[1])?);
    let (width, height) = (number("width", size[0])?, number("height", size[1])?);
    if ![x, y, width, height].iter().all(|v| v.is_finite()) || width <= 0.0 || height <= 0.0 {
        return Err("float geometry must be finite, with a positive width and height".into());
    }
    Ok(egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height)))
}

/// `window.panel.float {panel, x?, y?, width?, height?, group?, column?}`.
fn float_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let to = Target::float(float_rect(&fields, &panel)?);
    let action = if flag(&fields, "column") {
        Action::move_column(panel, to)
    } else if flag(&fields, "group") {
        Action::move_group(panel, to)
    } else {
        Action::move_panel(panel, to)
    };
    run(app, vec![action])
}

/// `window.panel.dock {panel, anchor?, zone?, before?, group?, side?}`: without an anchor, a floating panel goes back
/// where it floated from when that place is still docked (Dock Panel), or into the dock on `side`; with one, beside
/// or into the anchor's group.
fn dock_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let actions = match named(&fields, "anchor") {
        Some(anchor) => {
            let to = destination(&fields, anchor)?;
            let unit = unit(&fields, panel);
            with_scene(app, |scene| move_actions(scene, &unit, to))
        }
        None => {
            let side = match fields.get("side").and_then(Value::as_str) {
                None => None,
                Some("start") => Some(DockEdge::Start),
                Some("end") => Some(DockEdge::End),
                Some(_) => return Err("side must be start or end".into()),
            };
            match side {
                Some(edge) => {
                    let unit = unit(&fields, panel);
                    with_scene(app, |scene| move_actions(scene, &unit, DockTo::Dock(edge)))
                }
                None if flag(&fields, "group") => with_scene(app, |scene| move_actions(scene, &DragUnit::Group(panel), DockTo::Docked)),
                None => with_scene(app, |scene| actions(scene, DockCommands::DockPanel, &panel)),
            }
        }
    }
    .map_err(|error| error.to_string())?;
    run(app, actions)
}

/// A command on one panel: `{panel}`.
fn one_panel(app: &mut PhotocraftApp, params: &Value, action: fn(String) -> Action<String>) -> Result<Value, String> {
    let panel = required_panel(&fields(params)?)?;
    run(app, vec![action(panel)])
}

/// Whether the group holding `panel` is minimized, or its accordion entry is closed.
fn minimized(layout: &Layout<String>, panel: &String) -> bool {
    let Some(place) = layout.place(panel) else { return false };
    match layout.group(&place) {
        Some(group) => group.minimized,
        None => matches!(layout.node_of(&place), Some(Node::Stack { entries, .. }) if entries.iter().any(|entry| &entry.panel == panel && !entry.open)),
    }
}

/// Whether the place has a minimized state: a group of a column or window, or an accordion entry.
fn minimizable(layout: &Layout<String>, place: &PanelPlace) -> bool {
    layout.group(place).is_some() || matches!(layout.node_of(place), Some(Node::Stack { .. }))
}

/// `window.panel.minimize {panel, minimized?}`: minimizes the panel's group to its tab strip or restores it; without
/// `minimized`, toggles.
fn minimize_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let on = match fields.get("minimized") {
        None | Some(Value::Null) => !minimized(app.ui.docking.layout(), &panel),
        Some(value) => value.as_bool().ok_or("minimized must be a boolean")?,
    };
    run(app, vec![Action::set_minimized(panel, on)])
}

/// `window.panel.iconic {panel, iconic?}`: collapses the column holding the panel, docked or floating, to icons, or
/// expands it; without `iconic`, toggles. A hidden panel is an error, and so is a shown panel that stands in a split of
/// the docked tree, which has no column to collapse.
fn iconic_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let layout = app.ui.docking.layout();
    let place = layout.place(&panel).ok_or("panel is hidden")?;
    let current = layout
        .column(&place)
        .map(|column| column.iconic)
        .ok_or("panel is not in a dock column or a floating window, so it has no column to collapse or expand")?;
    let on = match fields.get("iconic") {
        None | Some(Value::Null) => !current,
        Some(value) => value.as_bool().ok_or("iconic must be a boolean")?,
    };
    run(app, vec![Action::set_iconic(panel, on)])
}

/// `window.panel.window {panel, native?}`: floats a docked panel's group, whose window the dock gives an OS window of
/// its own on the desktop; `native: false` keeps a floating window in the main window.
fn window_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    if cfg!(target_arch = "wasm32") {
        return Err("floating panels stay in the page on the web".into());
    }
    let fields = fields(params)?;
    let panel = required_panel(&fields)?;
    let native = fields.get("native").and_then(Value::as_bool).unwrap_or(true);
    let floating = matches!(app.ui.docking.layout().place(&panel), Some(PanelPlace::Floating { .. }));
    let actions = match (native, floating) {
        (true, true) => Vec::new(),
        (true, false) => vec![Action::move_group(panel.clone(), Target::float(float_rect(&fields, &panel)?))],
        (false, _) => vec![Action::set_native(panel, None)],
    };
    run(app, actions)
}

/// `ui.dock {action}` or `ui.dock {operation, …}` with the operations `open`, `close`, `activate`, `float`,
/// `moveFloating`, `move`, `setStackOpen`, `resizeStack` and `resizeSplit`.
fn ui_dock(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let fields = fields(params)?;
    if let Some(action) = fields.get("action") {
        let action = serde_json::from_value::<Action<String>>(action.clone()).map_err(|error| error.to_string())?;
        return run(app, vec![action]);
    }
    let operation = fields.get("operation").and_then(Value::as_str).ok_or("operation is required")?;
    let panel = || required_panel(&fields);
    let rect = || -> Result<egui::Rect, String> {
        match fields.get("rect").and_then(Value::as_array) {
            Some(rect) => {
                let at = |i: usize| rect.get(i).and_then(Value::as_f64).map(|v| v as f32).ok_or("rect must be [x, y, width, height]");
                let rect = egui::Rect::from_min_size(egui::pos2(at(0)?, at(1)?), egui::vec2(at(2)?, at(3)?));
                if !rect.is_finite() || !rect.is_positive() {
                    return Err("float geometry must be finite, with a positive width and height".into());
                }
                Ok(rect)
            }
            None => float_rect(&fields, &panel()?),
        }
    };
    let action = match operation {
        "open" => return toggled(app, &panel()?, Some(true)),
        "close" => Action::close(panel()?),
        "activate" => Action::activate(panel()?),
        "float" => Action::move_panel(panel()?, Target::float(rect()?)),
        "moveFloating" => Action::move_floating(panel()?, rect()?),
        "move" => {
            let anchor = named(&fields, "anchor").ok_or("anchor must name a registered panel")?;
            let placement = fields.get("placement").cloned().unwrap_or_else(|| json!({"Tab": {"before": null}}));
            let placement: DockPlacement<String> = serde_json::from_value(placement).map_err(|error| error.to_string())?;
            Action::move_beside(panel()?, anchor, placement)
        }
        "setStackOpen" => Action::set_stack_open(panel()?, fields.get("open").and_then(Value::as_bool).ok_or("open must be a boolean")?),
        "resizeStack" => Action::resize_stack(panel()?, fields.get("height").and_then(Value::as_f64).map(|height| height as f32)),
        "resizeSplit" => {
            let path: Vec<bool> = serde_json::from_value(fields.get("path").cloned().unwrap_or(json!([]))).map_err(|error| error.to_string())?;
            let size: SplitSize = serde_json::from_value(fields.get("size").cloned().ok_or("size is required")?).map_err(|error| error.to_string())?;
            Action::resize_split(path, size)
        }
        _ => return Err("operation must be open, close, activate, float, moveFloating, move, setStackOpen, resizeStack or resizeSplit".into()),
    };
    run(app, vec![action])
}

/// The panels of the group, tab node or accordion entry holding `panel`, in tab order; empty when it is hidden.
fn group_members(layout: &Layout<String>, panel: &String) -> Vec<String> {
    let Some(place) = layout.place(panel) else { return Vec::new() };
    if let Some(group) = layout.group(&place) {
        return group.panels.clone();
    }
    match layout.node_of(&place) {
        Some(Node::Tabs { panels, .. }) => panels.clone(),
        _ => vec![panel.clone()],
    }
}

/// `window.panel.group {panel, operation}`: commands for a panel's whole group.
fn group_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let panel = params.get("panel").and_then(Value::as_str).and_then(registry::normalize).ok_or("panel must name a registered panel")?.to_owned();
    let operation = params.get("operation").and_then(Value::as_str).ok_or("operation is required")?;
    if app.workspaces.set.locked {
        return Err("workspace is locked".into());
    }
    let layout = app.ui.docking.layout();
    let members = group_members(layout, &panel);
    if members.is_empty() {
        return Err("panel is hidden".into());
    }
    let actions = match operation {
        "close" => vec![Action::close_group(panel.clone())],
        "collapse" => vec![Action::set_minimized(panel.clone(), true)],
        "expand" => vec![Action::set_minimized(panel.clone(), false)],
        "move" => {
            let fields = fields(params)?;
            let anchor = named(&fields, "anchor").ok_or("anchor must name a registered panel")?;
            if members.contains(&anchor) {
                return Err("group cannot be moved into itself".into());
            }
            let to = destination(&fields, anchor)?;
            let unit = DragUnit::Group(panel.clone());
            let mut moves = with_scene(app, |scene| move_actions(scene, &unit, to)).map_err(|error| error.to_string())?;
            moves.push(Action::activate(panel.clone()));
            moves
        }
        "up" | "down" => {
            let up = operation == "up";
            if !layout.can_step_group(&panel, up, |panel: &String| permissions(panel)) {
                return Err("group is already at the edge".into());
            }
            vec![Action::step_group(panel.clone(), up), Action::activate(panel.clone())]
        }
        _ => return Err("operation must be close, collapse, expand, move, up or down".into()),
    };
    apply(app, actions)?;
    Ok(json!({"layout": app.ui.docking.layout()}))
}

// ---------------------------------------------------------------------------------------------------------------
// The saved layout.
// ---------------------------------------------------------------------------------------------------------------

/// A saved `docking` value from a newer version than this one reads.
fn newer(docking: &Value) -> bool {
    docking.get("version").and_then(Value::as_u64).is_some_and(|version| version > u64::from(Workspace::VERSION))
}

/// Loads the workspace of a saved layout (`prefs.panelLayout` or a saved workspace) into `app.ui.docking`.
///
/// A readable `docking` workspace is fitted to the registry. One from a newer version, or one that does not read,
/// shows the default; [`snapshot`] writes a newer one back unchanged until the arrangement changes. A save from
/// before the workspace (`panels`, `dockTabs`, `dock`, `timelineOpen`) migrates once onto the default.
pub(crate) fn load(app: &mut PhotocraftApp, saved: &Value) {
    let (workspace, legacy_front) = loaded(app, saved);
    let before = app.ui.docking.clone();
    Arc::make_mut(&mut app.ui.docking).replace(workspace);
    close_unoffered_agent(app);
    app.dock_model.legacy_front = legacy_front;
    let layout = app.ui.docking.layout();
    app.dock_model.legacy_front.retain(|_, panel| layout.contains(panel));
    keep_layers_name(app, before);
}

/// Closes the Agent panel, its place kept, while this run does not offer it: a layout saved with the AI-MCP flag on
/// does not bring it back with the flag off, as no other route opens it then. A workspace switch ([`load`]) checks at
/// once; a launch checks on the first frame ([`crate::agent_panel::tick`]), once the desktop app has installed the
/// launcher's switch that [`crate::agent_panel::offered`] reads.
pub(crate) fn close_unoffered_agent(app: &mut PhotocraftApp) {
    let agent = crate::agent_panel::PANEL.to_owned();
    if !app.ui.docking.layout().contains(&agent) || crate::agent_panel::offered(app) {
        return;
    }
    if let Err(error) = Arc::make_mut(&mut app.ui.docking).apply(Action::close(agent), false, |panel: &String| permissions(panel)) {
        app.ui.status = error.to_string();
    }
}

/// [`load`] at launch: Brush Settings is a transient window, so a remembered workspace that holds it loads with it
/// closed (its place kept for when it opens). A workspace switch loads it as saved.
pub(crate) fn load_at_launch(app: &mut PhotocraftApp, saved: &Value) {
    let (mut workspace, mut legacy_front) = loaded(app, saved);
    let transient = TRANSIENT_PANEL.to_owned();
    if workspace.layout().contains(&transient)
        && let Err(error) = workspace.apply(Action::close(transient), false, |panel: &String| permissions(panel))
    {
        app.ui.status = error.to_string();
    }
    legacy_front.retain(|_, panel| workspace.layout().contains(panel));
    app.dock_model.legacy_front = legacy_front;
    Arc::make_mut(&mut app.ui.docking).replace(workspace);
}

/// Drops remembered per-legacy-group front tabs, e.g. when switching or resetting workspaces.
pub(crate) fn clear_legacy_front(app: &mut PhotocraftApp) {
    app.dock_model.legacy_front.clear();
}

/// The workspace of a saved layout, fitted to the registry. A save that predates the toolbar panel brings the toolbar's
/// old chrome flags over once ([`migrate_toolbar`]).
fn loaded(app: &PhotocraftApp, saved: &Value) -> (Workspace, BTreeMap<&'static str, String>) {
    let default = registry::default_workspace();
    let toolbar = TOOLBAR.to_owned();
    let mut predates_toolbar = false;
    let (mut workspace, mut legacy_front) = match saved.get("docking") {
        Some(docking) if docking.is_object() => match serde_json::from_value::<Workspace>(docking.clone()) {
            Ok(workspace) if workspace.validate().is_ok() => {
                predates_toolbar = !workspace.layout().contains(&toolbar) && !workspace.hidden().iter().any(|(panel, _)| *panel == toolbar);
                (workspace, BTreeMap::new())
            }
            _ => (default.clone(), BTreeMap::new()),
        },
        _ => {
            predates_toolbar = true;
            migrated(saved, &default)
        }
    };
    workspace.reconcile(|panel: &String| registry::registered(panel), |panel: &String| permissions(panel), &default);
    if predates_toolbar {
        let language = crate::i18n::Lang::from_pref(&app.session.prefs().interface.language);
        let rtl = crate::direction::for_language(language) == crate::direction::Dir::Rtl;
        migrate_toolbar(&mut workspace, saved.get("panels"), rtl);
    }
    legacy_front.retain(|_, panel| workspace.layout().contains(panel));
    (workspace, legacy_front)
}

/// The first panel of the end dock's outermost column other than `skip`: the anchor a column moves before to take the
/// window's end edge.
fn end_edge_anchor(layout: &Layout<String>, skip: &String) -> Option<String> {
    let end = layout.dock_path(DockEdge::End)?;
    layout
        .panels()
        .into_iter()
        .filter(|panel| *panel != skip)
        .find(|panel| matches!(layout.place(panel), Some(PanelPlace::Dock { path, column: 0, .. }) if path == end))
        .cloned()
}

/// The toolbar of a save that predates the toolbar panel, from the chrome flags it saved in `panels`: `toolbar: false`
/// closes it and `toolbar_double: true` makes it two tool columns wide. A physical `toolbar_side` is converted to the
/// matching logical edge for this direction. `start` stays at the leading edge. Unreadable flags keep the default.
fn migrate_toolbar(workspace: &mut Workspace, panels: Option<&Value>, rtl: bool) {
    let Some(panels) = panels.and_then(Value::as_object) else { return };
    let toolbar = TOOLBAR.to_owned();
    let mut actions = Vec::new();
    if panels.get("toolbar").and_then(Value::as_bool) == Some(false) {
        actions.push(Action::close(toolbar.clone()));
    } else {
        if !workspace.layout().contains(&toolbar) {
            actions.push(Action::open(toolbar.clone(), None));
        }
        if panels.get("toolbar_double").and_then(Value::as_bool) == Some(true) {
            actions.push(Action::set_column_steps(toolbar.clone(), 2));
        }
        let at_end = match panels.get("toolbar_side").and_then(Value::as_str) {
            Some("right") => !rtl,
            Some("left") => rtl,
            Some("end") => true,
            _ => false,
        };
        if at_end {
            let to = match end_edge_anchor(workspace.layout(), &toolbar) {
                Some(anchor) => Target::at(anchor, DockPlacement::column(false)),
                None => Target::new_dock(DockEdge::End),
            };
            actions.push(Action::move_column(toolbar.clone(), to));
        }
    }
    for action in actions {
        // A step the workspace refuses leaves the toolbar where the default put it.
        let _ = workspace.apply(action, false, |panel: &String| permissions(panel));
    }
}

/// A save from before the workspace on the default workspace: its group flags, selected tabs, collapsed groups and
/// closed tabs, and an open Timeline. The saved group order and heights do not carry over; anything that does not
/// apply leaves the default.
fn migrated(saved: &Value, default: &Workspace) -> (Workspace, BTreeMap<&'static str, String>) {
    let mut dock = saved.get("dock").cloned();
    // Every group keeps the one tab order and its built-in height.
    if let Some(dock) = dock.as_mut().and_then(Value::as_object_mut) {
        dock.remove("order");
        dock.remove("heights");
    }
    // An old save lists a tab pick for every group, hidden ones too: a hidden group's pick has nothing to select.
    let panels = saved.get("panels");
    let mut tabs = saved.get("dockTabs").cloned();
    if let Some(picks) = tabs.as_mut().and_then(Value::as_object_mut) {
        picks.retain(|key, _| panels.and_then(|panels| panels.get(key)).and_then(Value::as_bool) != Some(false));
    }
    let Ok(mut actions) = legacy_on(default, panels, tabs.as_ref(), dock.as_ref()) else { return (default.clone(), BTreeMap::new()) };
    if saved.get("timelineOpen").and_then(Value::as_bool) == Some(true) {
        actions.push(Action::open("timeline".to_owned(), None));
    }
    let front_picks = legacy_front_picks(&actions);
    let mut workspace = default.clone();
    match workspace.apply_all(actions, false, |panel: &String| permissions(panel)) {
        Ok(_) => {
            let mut legacy_front = BTreeMap::new();
            for (group, panel) in front_picks {
                legacy_front.insert(group, panel);
            }
            (workspace, legacy_front)
        }
        Err(_) => (default.clone(), BTreeMap::new()),
    }
}

/// What a saved layout holds: the chrome flags and the workspace. A newer saved workspace that shows as the default
/// is written back as it was saved, so this version never overwrites it until the user changes the arrangement.
pub(crate) fn snapshot(app: &PhotocraftApp) -> Value {
    let kept = app.session.prefs().panel_layout.get("docking").filter(|docking| newer(docking)).cloned();
    let docking = match kept {
        Some(kept) if *app.ui.docking == registry::default_workspace() => kept,
        _ => json!(app.ui.docking),
    };
    json!({"panels": app.ui.panels, "docking": docking})
}

// ---------------------------------------------------------------------------------------------------------------
// The old panel and dock words of saves and of `ui.set` (`panels.<group>`, `dockTabs.<group>`, `dock`).
// ---------------------------------------------------------------------------------------------------------------

/// The first panel of legacy group `key` that the layout holds.
fn shown_member(layout: &Layout<String>, panels: &[&str]) -> Option<String> {
    panels.iter().map(|panel| (*panel).to_owned()).find(|panel| layout.contains(panel))
}

/// The Libraries tab comes and goes with the Properties group, though the old words have no index for it.
fn unindexed_member(key: &str) -> Option<String> {
    (key == "properties").then(|| super::libraries_panel::PANEL.to_owned())
}

/// Whether `panel` is the selected tab of the group or tab node holding it (an accordion entry always is).
fn selected(layout: &Layout<String>, panel: &String) -> bool {
    let Some(place) = layout.place(panel) else { return false };
    if let Some(group) = layout.group(&place) {
        return group.active_panel() == Some(panel);
    }
    match layout.node_of(&place) {
        Some(Node::Tabs { panels, active, .. }) => panels.get(*active) == Some(panel),
        _ => true,
    }
}

/// The workspace actions of the old panel and dock words, each a JSON object or absent, on the live workspace:
/// `panels.<group>` shows a hidden group's panels or closes a shown group's; `dockTabs.<group>: i` selects the i-th
/// panel of the group's fixed legacy order (`LEGACY_GROUPS`, not the order the tabs are laid out in); `dock.hidden_tabs` closes the named tabs; `dock.collapsed` (every collapsed group)
/// minimizes those groups and expands the others. `dock.order` and `dock.heights` are refused: groups are arranged
/// with `window.panel.layout`.
pub(crate) fn legacy_actions(
    app: &PhotocraftApp,
    panels: Option<&Value>,
    dock_tabs: Option<&Value>,
    dock: Option<&Value>,
) -> Result<Vec<Action<String>>, String> {
    // The old dock words: a request names only these (order and heights are refused below).
    const DOCK_KEYS: [&str; 7] = ["order", "heights", "collapsed", "hidden_tabs", "hiddenTabs", "tab_order", "tabOrder"];
    if let Some(dock) = dock.filter(|dock| !dock.is_null()) {
        let Some(map) = dock.as_object() else { return Err("`dock` must be an object".into()) };
        if let Some(unknown) = map.keys().find(|key| !DOCK_KEYS.contains(&key.as_str())) {
            return Err(format!("unknown `dock` field `{unknown}`"));
        }
    }
    if dock.is_some_and(|dock| dock.get("order").is_some() || dock.get("heights").is_some()) {
        return Err("dock order/heights cannot replace a customized layout; use window.panel.layout".into());
    }
    legacy_on(&app.ui.docking, panels, dock_tabs, dock)
}

/// Whether `panel` is in a group with one of `members`, the panels of one old group. When all of them are closed, whether the first
/// would open beside it.
fn stands_with(workspace: &Workspace, members: &[&str], panel: &String) -> bool {
    let mut opened = workspace.clone();
    if shown_member(workspace.layout(), members).is_none() {
        let first = members.first().map(|first| Action::open((*first).to_owned(), None));
        // Refused, it would open nowhere.
        let _ = opened.apply_all(first, false, |panel: &String| permissions(panel));
    }
    group_members(opened.layout(), panel).iter().any(|other| members.contains(&other.as_str()))
}

/// [`legacy_actions`] on `workspace`, without the order and heights refusal.
fn legacy_on(workspace: &Workspace, panels: Option<&Value>, dock_tabs: Option<&Value>, dock: Option<&Value>) -> Result<Vec<Action<String>>, String> {
    let layout = workspace.layout();
    let mut actions = Vec::new();
    // Each group's first panel as it will be after the request's opens and closes.
    let mut shown: Vec<(&str, Option<String>)> = LEGACY_GROUPS.iter().map(|(key, members)| (*key, shown_member(layout, members))).collect();
    let flag = |key: &str| panels.and_then(|panels| panels.get(key)).and_then(Value::as_bool);
    for ((key, members), (_, first)) in LEGACY_GROUPS.iter().zip(shown.iter_mut()) {
        match flag(key) {
            // A shown group stays as it is; a hidden one shows all of its panels at their places, with its first tab in
            // front. Each open shows the panel it opens, so the first is shown again after the others.
            Some(true) if first.is_none() => {
                actions.extend(members.iter().map(|panel| Action::open((*panel).to_owned(), None)));
                actions.extend(unindexed_member(key).filter(|panel| !layout.contains(panel)).map(|panel| Action::open(panel, None)));
                actions.extend(members.first().map(|panel| Action::activate((*panel).to_owned())));
                *first = members.first().map(|panel| (*panel).to_owned());
            }
            Some(false) => {
                // Libraries not when the user put it elsewhere.
                let beside = unindexed_member(key).filter(|panel| layout.contains(panel) && stands_with(workspace, members, panel));
                let members = members.iter().map(|panel| (*panel).to_owned()).filter(|panel| layout.contains(panel));
                actions.extend(members.chain(beside).map(Action::close));
                *first = None;
            }
            _ => {}
        }
    }
    let hidden_tabs = dock.and_then(|dock| dock.get("hidden_tabs").or_else(|| dock.get("hiddenTabs"))).and_then(Value::as_object);
    for (key, names) in hidden_tabs.into_iter().flatten() {
        let Some((_, members)) = LEGACY_GROUPS.iter().find(|(group, _)| *group == key.as_str()) else { continue };
        for name in names.as_array().into_iter().flatten().filter_map(Value::as_str) {
            // A tab of a group this request opens above is closed again.
            if let Some(panel) = registry::normalize(name).filter(|panel| members.contains(panel)).map(str::to_owned)
                && (layout.contains(&panel) || actions.contains(&Action::open(panel.clone(), None)))
                && !actions.contains(&Action::close(panel.clone()))
            {
                actions.push(Action::close(panel));
            }
        }
    }
    for (key, index) in dock_tabs.and_then(Value::as_object).into_iter().flatten() {
        let Some((_, members)) = LEGACY_GROUPS.iter().find(|(group, _)| *group == key.as_str()) else { continue };
        let index = index.as_u64().ok_or("dockTabs entries must be tab indices")?;
        let panel = usize::try_from(index).ok().and_then(|index| members.get(index)).ok_or("dockTabs index is outside the panel group")?;
        if flag(key) == Some(false) {
            return Err("cannot select a tab in a hidden group".into());
        }
        let panel = (*panel).to_owned();
        // A panel this request opens above is there for the pick that follows.
        let present = layout.contains(&panel) || actions.contains(&Action::open(panel.clone(), None));
        actions.push(if present { Action::activate(panel) } else { Action::open(panel, None) });
    }
    if let Some(collapsed) = dock.and_then(|dock| dock.get("collapsed")).and_then(Value::as_array) {
        let collapsed: Vec<&str> = collapsed.iter().filter_map(Value::as_str).collect();
        if let Some(unknown) = collapsed.iter().find(|name| !LEGACY_GROUPS.iter().any(|(key, _)| key == *name)) {
            return Err(format!("`dock.collapsed` names no panel group: `{unknown}`"));
        }
        // The layout the steps above lead to, where a panel the request reopens sits at its remembered place. A request
        // the workspace refuses is refused as a whole when it runs, so there is nothing to collapse then.
        let mut after = workspace.clone();
        if after.apply_all(actions.clone(), false, |panel: &String| permissions(panel)).is_err() {
            return Ok(actions);
        }
        let after = after.layout();
        // A legacy group's panels may sit in several dock groups (History and Layer Comps are separate ones), so each
        // distinct dock group (or accordion entry) of the legacy group's remaining panels gets the setting. A dock group that also holds the
        // first shown panel of another legacy group belongs to that group's own pass, and a place without a minimized
        // state (a tab frame beside the documents) is left as it is.
        let firsts: Vec<(&str, Option<String>)> = LEGACY_GROUPS.iter().map(|(key, members)| (*key, shown_member(after, members))).collect();
        let first_places: Vec<(&str, PanelPlace)> = firsts.iter().filter_map(|(key, first)| Some((*key, after.place(first.as_ref()?)?))).collect();
        // A dock group that several legacy groups claim (their first panels, or their other panels when no first panel
        // is there) is minimized when any of them is collapsed, so the same request always leaves it in the same state.
        let mut wanted: Vec<(PanelPlace, String, bool)> = Vec::new();
        for ((key, members), (_, first)) in LEGACY_GROUPS.iter().zip(&firsts) {
            let minimize = collapsed.contains(key);
            for panel in members.iter().map(|panel| (*panel).to_owned()) {
                let Some(place) = after.place(&panel) else { continue };
                if !minimizable(after, &place) {
                    continue;
                }
                // An accordion's entries open and close one by one, each on its own: they share a place but no state.
                let entry = after.group(&place).is_none();
                let own_first = first.as_ref() == Some(&panel);
                if !entry && !own_first && first_places.iter().any(|(other, at)| other != key && *at == place) {
                    continue;
                }
                match wanted.iter_mut().find(|(at, owner, _)| *at == place && (!entry || *owner == panel)) {
                    Some((_, _, state)) => *state |= minimize,
                    None => wanted.push((place, panel, minimize)),
                }
            }
        }
        actions.extend(
            wanted
                .into_iter()
                .filter(|(_, panel, minimize)| *minimize != minimized(after, panel))
                .map(|(_, panel, minimize)| Action::set_minimized(panel, minimize)),
        );
    }
    Ok(actions)
}

/// The legacy group key (`LEGACY_GROUPS`) that `panel` belongs to, if any.
fn legacy_group_of(panel: &str) -> Option<&'static str> {
    LEGACY_GROUPS.iter().find(|(_, members)| members.contains(&panel)).map(|(key, _)| *key)
}

/// The `(legacy_group, panel)` activations and opens in `actions`, in order.
fn legacy_front_picks(actions: &[Action<String>]) -> Vec<(&'static str, String)> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Activate { panel, .. } | Action::Open { panel, .. } | Action::OpenAt { panel, .. } => {
                legacy_group_of(panel).map(|group| (group, panel.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The old panel and dock words of the live workspace, for readers of `ui.inspect`: `panels.<group>` is whether any
/// of the group's panels shows, `dockTabs.<group>` the index of its selected panel in the group's fixed legacy order (`LEGACY_GROUPS`), for the
/// groups that show.
pub(crate) fn legacy_view(app: &PhotocraftApp) -> Value {
    let layout = app.ui.docking.layout();
    let mut panels = Map::new();
    let mut tabs = Map::new();
    for (key, members) in LEGACY_GROUPS {
        let laid_out: Vec<usize> = (0..members.len()).filter(|i| layout.contains(&members[*i].to_owned())).collect();
        panels.insert((*key).into(), json!(!laid_out.is_empty()));
        // A panel of the group that is in front of its dock group wins; when a legacy group's panels span multiple
        // dock groups (History and Layer Comps), prefer the member last activated or opened while it remains in front
        // of its own dock group. Plugins, Notes and Libraries have no legacy index: with one in front and none of the
        // group's panels in front, the entry is left out; otherwise the first panel stands for a rearranged group.
        let preferred =
            app.dock_model.legacy_front.get(key).and_then(|panel| laid_out.iter().copied().find(|i| members[*i] == panel.as_str() && selected(layout, panel)));
        let front = preferred.or_else(|| laid_out.iter().copied().find(|i| selected(layout, &members[*i].to_owned())));
        let unindexed_front = laid_out.iter().any(|i| {
            group_members(layout, &members[*i].to_owned()).iter().any(|panel| registry::UNINDEXED.contains(&panel.as_str()) && selected(layout, panel))
        });
        if let Some(index) = front.or_else(|| laid_out.first().copied().filter(|_| !unindexed_front)) {
            tabs.insert((*key).into(), json!(index));
        }
    }
    json!({"panels": panels, "dockTabs": tabs})
}

/// Where tests find panels as the last dock pass drew them.
#[cfg(test)]
pub(crate) mod probe {
    use super::*;
    use egui::Rect;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    pub(crate) use super::body;

    /// Leaves only the documents in the dock of an app that has not drawn yet, for tests that look at no other panel:
    /// drawing the panels is most of what an app's first pass costs.
    pub(crate) fn only_documents(app: &mut PhotocraftApp) {
        app.ui.docking = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![registry::CANVAS.to_owned()], 0)), Vec::new())));
    }

    /// The panels of the tab group holding `panel`, in tab order.
    pub(crate) fn group_of(app: &PhotocraftApp, panel: &str) -> Vec<String> {
        group_members(app.ui.docking.layout(), &panel.to_owned())
    }

    /// The tab group holding `panel` as the last pass drew it, header and body: the group's node, a tab panel named
    /// after its shown panel.
    pub(crate) fn group_rect(h: &Harness<'_, Box<PhotocraftApp>>, panel: &str) -> Option<Rect> {
        let titles: Vec<String> = group_of(h.state(), panel).iter().filter_map(|member| registry::entry(member)).map(|entry| (entry.label)()).collect();
        h.query_all_by_role(Role::TabPanel).find(|n| n.accesskit_node().label().is_some_and(|label| titles.contains(&label))).map(|n| n.rect())
    }

    /// The id of the OS windows the last pass showed floating windows in, by each panel they hold.
    fn windows_id() -> egui::Id {
        egui::Id::unique("photocraft dock windows")
    }

    type Windows = Vec<(String, egui::ViewportId)>;

    fn dock_columns_id() -> egui::Id {
        egui::Id::unique("photocraft dock columns")
    }

    pub(super) fn record_columns(ctx: &egui::Context, columns: &[(String, Rect)]) {
        ctx.data_mut(|data| data.insert_temp(dock_columns_id(), columns.iter().map(|(_, rect)| *rect).collect::<Vec<_>>()));
    }

    pub(crate) fn dock_columns(ctx: &egui::Context) -> Vec<Rect> {
        ctx.data(|data| data.get_temp(dock_columns_id()).unwrap_or_default())
    }

    /// Notes the OS windows the dock reported, `windows` by a panel of each, for every panel of their floating
    /// windows in `layout`, the layout the pass showed.
    pub(super) fn record_windows(ctx: &egui::Context, layout: &Layout<String>, windows: &[(String, egui::ViewportId)]) {
        let by_panel: Windows = windows
            .iter()
            .flat_map(|(anchor, viewport)| {
                let window = layout.floating.iter().find(|window| window.contains(anchor));
                window.into_iter().flat_map(|window| window.panels().cloned()).map(move |panel| (panel, *viewport))
            })
            .collect();
        ctx.data_mut(|data| data.insert_temp(windows_id(), by_panel));
    }

    /// The OS window the floating window holding `panel` showed in on the last pass, as the dock reported it.
    pub(crate) fn native_viewport(ctx: &egui::Context, panel: &str) -> Option<egui::ViewportId> {
        let windows = ctx.data(|data| data.get_temp::<Windows>(windows_id())).unwrap_or_default();
        windows.into_iter().find(|(shown, _)| shown == panel).map(|(_, viewport)| viewport)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "tool_presets_default_width_tests.rs"]
mod tool_presets_default_width_tests;

#[cfg(test)]
#[path = "dock_resize_limits_tests.rs"]
mod dock_resize_limits_tests;

#[cfg(test)]
#[path = "layers_min_width_tests.rs"]
mod layers_min_width_tests;

#[cfg(test)]
#[path = "locked_workspace_toggle_tests.rs"]
mod locked_workspace_toggle_tests;

#[cfg(test)]
#[path = "brush_settings_opening_width_tests.rs"]
mod brush_settings_opening_width_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod native_tests;

#[cfg(test)]
#[path = "window_menu_front_tab_check_tests.rs"]
mod window_menu_front_tab_check_tests;

#[cfg(test)]
#[path = "window_character_paragraph_group_tests.rs"]
mod window_character_paragraph_group_tests;

#[cfg(test)]
#[path = "dock_bottom_row_above_tests.rs"]
mod dock_bottom_row_above_tests;

#[cfg(test)]
#[path = "dock_collapsed_column_names_tests.rs"]
mod dock_collapsed_column_names_tests;

#[cfg(test)]
#[path = "dock_column_beside_documents_tests.rs"]
mod dock_column_beside_documents_tests;

#[cfg(test)]
#[path = "dock_drop_mark_tests.rs"]
mod dock_drop_mark_tests;

#[cfg(test)]
#[path = "dock_new_panel_size_tests.rs"]
mod dock_new_panel_size_tests;

#[cfg(test)]
#[path = "dock_shift_tab_left_column_tests.rs"]
mod dock_shift_tab_left_column_tests;
#[cfg(test)]
#[path = "full_screen_shift_tab_docks_tests.rs"]
mod full_screen_shift_tab_docks_tests;

#[cfg(test)]
#[path = "panel_menu_tab_group_tests.rs"]
mod panel_menu_tab_group_tests;

#[cfg(test)]
#[path = "dock_close_bottom_row_tests.rs"]
mod dock_close_bottom_row_tests;

#[cfg(test)]
#[path = "properties_panel_menu_in_box_tests.rs"]
mod properties_panel_menu_in_box_tests;

#[cfg(test)]
#[path = "dock_bottom_rows_resize_tests.rs"]
mod dock_bottom_rows_resize_tests;
