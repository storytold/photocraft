//! Undo/redo history.
//!
//! Because pixel tiles are `Arc`-shared copy-on-write (see `photocraft-raster`), a full
//! [`Document`] clone costs O(layers + tiles) pointer copies, not pixel copies. History therefore
//! stores whole-document snapshots per transaction, which is simple, obviously correct, and the
//! same approach Photoshop's History panel exposes to users (one state per step).
//!
//! Memory is bounded by `max_states` plus an approximate byte budget. The current document's
//! tiles and tiles only history holds count against it, including selection masks, and so do the
//! embedded contents of smart objects (shared `Arc` bytes, counted once however many states hold them).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;

use photocraft_doc::{Document, LayerId};

mod tiles;

/// The layers a state targeted: the active ("key") layer and every selected layer. Undo and redo
/// bring them back with the state's document, as the reference app does. Selecting layers is not
/// a step of its own, so the session updates the current state's target with
/// [`History::set_current_layers`] just before recording the next step (#1356).
#[derive(Clone, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
pub struct LayerTarget {
    pub active: Option<LayerId>,
    pub selected: Vec<LayerId>,
}

#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct HistoryState {
    pub label: String,
    pub doc: Arc<Document>,
    /// The layers targeted when this state was created.
    pub layers: LayerTarget,
    /// The layers whose visibility the step that created this state changed, as stepping to this
    /// state from the one before it in the list must apply it; see [`History::current_visibility`].
    pub visibility: Vec<LayerId>,
    color_samplers: Option<ColorSamplerChange>,
    /// See [`History::stroke_ends`].
    stroke_ends: StrokeEnds,
    /// Stable while the state is held: indices shift when older states fall off, ids don't.
    pub id: u64,
}

/// Where the last stroke of each tool that goes on from it after an Undo ended (x, y, pressure).
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct StrokeEnds {
    pub brush: Option<[f64; 3]>,
    pub history_brush: Option<[f64; 3]>,
}

/// The sampler lists on either side of a History step that edits Color Samplers.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct ColorSamplerChange {
    before: Arc<[[f64; 2]]>,
    after: Arc<[[f64; 2]]>,
    /// The ids of both lists' samplers, by which a sampler keeps what is not history (its readout). Empty: not known.
    before_ids: Arc<[u32]>,
    after_ids: Arc<[u32]>,
}

impl ColorSamplerChange {
    pub fn new(before: &[[f64; 2]], after: &[[f64; 2]]) -> Self {
        Self { before: before.into(), after: after.into(), before_ids: Arc::default(), after_ids: Arc::default() }
    }

    /// The change with the ids of the samplers in both lists.
    #[must_use]
    pub fn with_ids(mut self, before: &[u32], after: &[u32]) -> Self {
        self.before_ids = before.into();
        self.after_ids = after.into();
        self
    }

    pub fn before_ids(&self) -> &[u32] {
        &self.before_ids
    }

    pub fn after_ids(&self) -> &[u32] {
        &self.after_ids
    }

    pub fn before(&self) -> &[[f64; 2]] {
        &self.before
    }

    pub fn after(&self) -> &[[f64; 2]] {
        &self.after
    }

    fn reversed(self) -> Self {
        Self { before: self.after, after: self.before, before_ids: self.after_ids, after_ids: self.before_ids }
    }
}

/// Keep the outer endpoints when the states between two sampler changes disappear.
fn combine_sampler_changes(earlier: Option<ColorSamplerChange>, later: Option<ColorSamplerChange>) -> Option<ColorSamplerChange> {
    match (earlier, later) {
        (Some(earlier), Some(later)) => Some(ColorSamplerChange { after: later.after, after_ids: later.after_ids, ..earlier }),
        (earlier, later) => earlier.or(later),
    }
}

/// The context in which a selected action row must remain available after it is folded away.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub enum ActionBrushSource {
    Current(HistoryState),
    Cleared(HistoryState),
}

#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct History {
    /// Past states; the last one is the state *before* the current document.
    undo: VecDeque<HistoryState>,
    redo: Vec<HistoryState>,
    /// Lazily initialized when a byte budget is used; unlimited histories pay no counting cost.
    tiles: Option<tiles::Tiles>,
    pub max_states: usize,
    /// Pixel memory budget in bytes for the current document plus the tiles (and embedded smart
    /// object contents) only history holds (0 = unlimited). [`History::trim`] drops the oldest states beyond it.
    pub max_bytes: usize,
    /// Label of the step that produced the current document.
    current_label: String,
    /// The layers targeted when the current document was created (opened or edited).
    current_layers: LayerTarget,
    /// [`HistoryState::visibility`] of the current state.
    current_visibility: Vec<LayerId>,
    /// The sampler edit producing the current state, if any. Ordinary pixel/geometry steps
    /// leave the live sampler list alone when stepped through.
    current_color_samplers: Option<ColorSamplerChange>,
    /// See [`History::stroke_ends`].
    current_stroke_ends: StrokeEnds,
    /// Counts sampler edits and history moves over those edits for action consolidation.
    color_sampler_history_revision: u64,
    /// Optional compound-operation accumulator; snapshots and rollback carry it with the history.
    visibility_capture: Option<Arc<Vec<LayerId>>>,
    /// Changes only when every undo/redo state is irreversibly discarded.
    purge_generation: u64,
    /// History Options › Allow Non-Linear History: a step recorded while later states exist
    /// (after stepping back) keeps them and goes to the end of the list, instead of discarding
    /// them; see [`History::record`] and [`History::remove`].
    pub non_linear: bool,
    /// The most recent [`History::record`], while it is still the latest change to the list;
    /// `None` once anything else changed it. [`History::rollback`] needs it to take the step back
    /// exactly.
    last_record: Option<LastRecord>,
    /// The states History panel › Clear History took off the list, kept so the next undo puts
    /// them back (Clear History is itself undoable). Any new step drops them.
    cleared: Option<Box<Cleared>>,
    /// [`HistoryState::id`] of the current state.
    current_id: u64,
    /// The id the next state gets: never reused, so a discarded state's id names no other.
    next_id: u64,
    /// The state each recorded state was made from, by id, for [`History::derives_from`]. It outlives the states: a
    /// trimmed or discarded state stays in the chain. The oldest entries go past [`MAX_PARENTS`].
    parents: BTreeMap<u64, u64>,
    /// The History Brush's source state, set in the History panel (`None`: the default).
    brush_source: Option<u64>,
    /// A snapshot-backed alias of a folded row. Clear History moves this with its row source;
    /// a snapshot selected explicitly by the user remains separate in the document state.
    brush_source_snapshot: Option<u64>,
    /// [`HistoryState::id`] of the source state a new step kept instead of discarding it with the
    /// other later states (#12844). It is the farthest state in [`History::redo`], so the History
    /// panel lists it last and dimmed; [`History::can_redo`] does not offer it as a state to step
    /// forward to. `None` while no state is kept that way.
    kept_source: Option<u64>,
    /// See [`History::generation`].
    generation: u64,
    /// Use Legacy Undo Shortcuts: the state ⌘Z took off the list ([`History::hold_current`]),
    /// which the next ⌘Z brings back ([`History::restore_held`]). It is no row: any other change
    /// to the list discards it for good.
    held_undone: Option<HistoryState>,
    /// Whether the earlier state should return to hidden undo when the held state is restored.
    held_hidden: bool,
    /// Use Legacy Undo Shortcuts: the run of Step Backward / Step Forward moves ⌘Z treats as one
    /// state change ([`History::set_step_run`]). Any change to the list ends it.
    step_run: Option<StepRun>,
    /// #31119: at History States = 1, the document before the current step, kept off the list so
    /// Undo can take that step back. The next record replaces it and saves it for rollback.
    hidden_undo: Option<HistoryState>,
    /// #31119: at History States = 1, the document the last Undo took back, kept so Redo brings
    /// that step back. Not a listed row like [`History::hidden_undo`].
    hidden_redo: Option<HistoryState>,
    /// Edit › Undo or Redo made the last move ([`History::note_undo_or_redo`]). A new step or any other move ends it;
    /// dropping states (memory budget, the kept source) is neither and leaves it.
    undo_or_redo_last: bool,
    /// The state a caller asked to follow ([`History::watch`]) and whether History has stepped back since, from it
    /// or from a later state: a redo, or a later step in non-linear history, can put the rows back as they were, so
    /// the list alone no longer tells.
    watched: Option<u64>,
    watched_left: bool,
    /// State recorded after a click in the History panel (`history.selectState`, #30338):
    /// after a single click the next Undo returns to the pre-click state; consecutive clicks
    /// keep Undo's normal step-back behaviour until another move or edit resets it.
    selected_from: SelectedFrom,
    /// Monotonic counter incremented on each single History panel click, so external undo stacks
    /// (such as the Actions library undo) can tell whether a pending state click is newer.
    state_click_serial: u64,
}

/// State recorded after clicking a row in the History panel (`history.selectState`, #30338).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
enum SelectedFrom {
    #[default]
    None,
    /// A single History panel click moved away from `from`; the next Undo returns to it.
    Single { from: u64, serial: u64 },
    /// Two or more consecutive History panel clicks occurred without an intervening edit or
    /// Undo/Redo; Undo keeps its normal step-back behaviour until another move or edit resets it.
    Multiple,
}

/// A run of Step Backward / Step Forward moves (Use Legacy Undo Shortcuts): one state change
/// that ⌘Z takes back and puts back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::PlainData)]
pub struct StepRun {
    /// The id of the state current before the run began.
    pub anchor: u64,
    /// After ⌘Z took the run back to `anchor`: the id of the state the run stood at, where the
    /// next ⌘Z returns.
    pub stood: Option<u64>,
}

/// What [`History::rework_undone`] does with an undone state.
#[derive(Clone, Debug)]
pub enum UndoneState {
    /// It stays as it is.
    Keep,
    /// It goes, so no redo reaches it.
    Discard,
    /// It goes too, unless it is the History Brush's source: then it stays the source, with this
    /// document instead of its own. As the farthest later state it is then not one to step forward
    /// to, as a source a new step kept ([`History::is_kept_source`]).
    DiscardUnlessSource(Arc<Document>),
    /// It stays with this document instead of its own.
    Replace(Arc<Document>),
}

/// What ⌘Z does next with Use Legacy Undo Shortcuts ([`History::legacy_toggle`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyToggle {
    /// Undo Clear History, as Undo does while it can.
    UndoClear,
    /// Bring back the state ⌘Z took off the list ([`History::restore_held`]).
    Restore,
    /// Take a run of steps back: return to `anchor`, the state current before it began.
    Revert { anchor: u64 },
    /// Put a run taken back again: return from `anchor` to `stood`, where it stood.
    Resume { anchor: u64, stood: u64 },
    /// Step forward to the next later state, as Toggle Last State does (after a row click).
    Redo,
    /// Take the current state off the list ([`History::hold_current`]).
    Hold,
    /// Nothing to toggle.
    Nothing,
}

/// The most steps [`History::derives_from`] can look back over.
const MAX_PARENTS: usize = 1 << 16;

static NEXT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// What [`History::rollback`] needs to take the most recent [`History::record`] back.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
struct LastRecord {
    visibility_capture_before: Option<Arc<Vec<LayerId>>>,
    /// The document it replaced (the state a rollback makes current again).
    before: Arc<Document>,
    color_samplers: Option<ColorSamplerChange>,
    /// How many former redo states it moved onto the undo side (always 0 in linear history).
    moved: usize,
    /// The original redo list when a linear record would discard states needed to undo a
    /// History panel click. As with evicted states, their tiles are outside the byte-budget
    /// counter (the source a step kept stays in `redo` and stays counted there): they never
    /// decide which undo states [`History::trim`] drops, and [`History::rollback`] counts them
    /// again when it puts them back. [`History::release_rollback_redo`] frees them once the
    /// operation succeeds.
    redo_before: Vec<HistoryState>,
    /// The states it (and the [`History::trim`] after it) dropped for the state limit or the
    /// byte budget, in the order they were taken off, each with its index in the undo list at
    /// that moment (not always the front: the History Brush's source is never dropped).
    /// Their tiles are no longer counted; they are only held until the next change to the
    /// list, so a rollback can put them back where they were.
    evicted: Vec<EvictedState>,
    /// The previous hidden undo state, held for rollback under the same accounting as `evicted`.
    hidden_before: Option<HistoryState>,
    /// Original `visibility` of any state (by state id) whose `visibility` had an evicted
    /// intermediate state merged into it during this record or its trim, so [`History::rollback`]
    /// restores each touched state's exact pre-merge visibility.
    merged_visibility_before: Vec<(u64, Vec<LayerId>)>,
    /// [`History::kept_source`] before it: when rollback restores the original redo list,
    /// it marks the kept row again if it is still the source (#12844).
    kept_source_before: Option<u64>,
    /// [`History::undo_or_redo_last`] before it.
    undo_or_redo_before: bool,
    /// [`History::selected_from`] before it.
    selected_from_before: SelectedFrom,
    /// [`History::stand_in_for_current`] added a state after it, which a rollback takes off again.
    stand_in: bool,
    /// The name of the state it replaced, which [`History::stand_in_for_current`] gives the state it adds.
    before_label: String,
    /// The documents [`History::replace_state_documents`] took off the listed states since, by state id.
    replaced: Vec<(u64, Arc<Document>)>,
    /// The oldest link of [`History::derives_from`]'s chain (a state and the one it was made from) that the record pushed
    /// past [`MAX_PARENTS`], which a rollback puts back.
    evicted_parent: Option<(u64, u64)>,
}

#[derive(Clone, Debug, craft_ui_macros::PlainData)]
struct EvictedState {
    index: usize,
    state: HistoryState,
    /// The following state's original sampler change, kept only when eviction rewrote it.
    following_samplers: Option<Option<ColorSamplerChange>>,
}

impl EvictedState {
    fn new(index: usize, state: HistoryState, following: Option<&mut HistoryState>) -> Self {
        let following_samplers = state.color_samplers.as_ref().zip(following).map(|(earlier, next)| {
            let original = next.color_samplers.take();
            next.color_samplers = combine_sampler_changes(Some(earlier.clone()), original.clone());
            original
        });
        Self { index, state, following_samplers }
    }
}

/// The undo and redo states [`History::clear_states`] removed, and the History Brush source set
/// before it.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
struct Cleared {
    undo: VecDeque<HistoryState>,
    redo: Vec<HistoryState>,
    hidden_undo: Option<HistoryState>,
    hidden_redo: Option<HistoryState>,
    brush_source: Option<u64>,
    brush_source_snapshot: Option<u64>,
    /// The state kept as the source (#12844) travels with the rows the Clear took off the list, so
    /// its undo puts back exactly what was there: the row kept, and not a state to step forward to.
    kept_source: Option<u64>,
}

/// The undo label of the step [`History::clear_states`] adds (Edit › Undo Clear History).
pub const CLEAR_HISTORY_LABEL: &str = "Clear History";

/// The undo label after a click in the History panel (Edit › Undo State Change, #30338).
pub const STATE_CHANGE_LABEL: &str = "State Change";

impl Default for History {
    fn default() -> Self {
        Self::new(50)
    }
}

impl History {
    /// Initialize history with the supplied document as its starting state and no active action visibility capture.
    pub fn new(max_states: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            tiles: None,
            max_states: max_states.max(1),
            max_bytes: 0,
            current_label: "Open".into(),
            current_layers: LayerTarget::default(),
            current_visibility: Vec::new(),
            current_color_samplers: None,
            current_stroke_ends: StrokeEnds::default(),
            color_sampler_history_revision: 0,
            visibility_capture: None,
            purge_generation: 0,
            non_linear: false,
            last_record: None,
            cleared: None,
            current_id: 0,
            next_id: 1,
            parents: BTreeMap::new(),
            brush_source: None,
            brush_source_snapshot: None,
            kept_source: None,
            generation: NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            held_undone: None,
            held_hidden: false,
            step_run: None,
            hidden_undo: None,
            hidden_redo: None,
            undo_or_redo_last: false,
            watched: None,
            watched_left: false,
            selected_from: SelectedFrom::None,
            state_click_serial: 0,
        }
    }

    /// Whether the last record still holds a discarded redo branch for [`History::rollback`]. A
    /// shared borrow, so a caller that owns the history through a revision-tracking wrapper can
    /// ask before it borrows mutably for [`History::release_rollback_redo`].
    pub fn holds_rollback_redo(&self) -> bool {
        self.last_record.as_ref().is_some_and(|held| !held.redo_before.is_empty())
    }

    /// Release the discarded redo branch kept for [`History::rollback`] once the operation that
    /// recorded the step has succeeded. Its tiles were never in the byte-budget counter (see
    /// [`LastRecord::redo_before`]), so only the documents go.
    pub fn release_rollback_redo(&mut self) {
        if let Some(held) = &mut self.last_record {
            held.redo_before = Vec::new();
        }
    }

    /// Drop [`Self::last_record`] and remove any discarded redo states it still held from `tiles`.
    fn clear_last_record(&mut self) {
        self.release_rollback_redo();
        self.last_record = None;
    }

    /// Take a state off the history's active or cleared lists and release its counted tiles.
    fn take_counted_state(slot: &mut Option<HistoryState>, tiles: &mut Option<tiles::Tiles>) -> Option<HistoryState> {
        let state = slot.take()?;
        if let Some(tiles) = tiles {
            tiles.remove(&state.doc);
        }
        Some(state)
    }

    fn can_use_hidden_history(&self) -> bool {
        // A pinned row must stay addressable. An id whose row was already deleted is not a pin.
        self.max_states <= 1 && !self.non_linear && self.brush_source.is_none_or(|id| self.row_of(id).is_none())
    }

    fn can_pop_undo(&self) -> bool {
        !self.undo.is_empty() || (self.hidden_undo.is_some() && self.can_use_hidden_history())
    }

    /// Discard the state ⌘Z took off the list for good and end any run of steps: every change
    /// to the list but the legacy toggle's own does.
    fn end_legacy(&mut self) {
        Self::take_counted_state(&mut self.held_undone, &mut self.tiles);
        self.held_hidden = false;
        self.step_run = None;
        self.undo_or_redo_last = false;
        self.selected_from = SelectedFrom::None;
    }

    /// A number that identifies what the history holds: every call that changes it takes a fresh one, clones keep
    /// it, and no two histories that differ share one, so a history put back in place of another (an action's
    /// consolidated steps) still reads as a change. The public settings fields ([`History::max_states`],
    /// [`History::max_bytes`], [`History::non_linear`]) are not part of it; they change the states only through
    /// the calls that apply them, such as [`History::trim`].
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn changed(&mut self) {
        self.generation = NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Record that `before` was replaced by a new current document via step `label`, which left
    /// `layers` targeted.
    ///
    /// Linear history (the default) discards the redo states, as Photoshop does when you edit
    /// after selecting an earlier state. With [`History::non_linear`] they are kept: the list
    /// reads `…, before, the former redo states (oldest first), the new step`, so the new step is
    /// appended at the end and every earlier state can still be stepped to.
    pub fn record(&mut self, label: impl Into<String>, before: Arc<Document>, layers: LayerTarget) {
        self.record_with_color_samplers(label, before, layers, None);
    }

    /// Record a step and, when it edits samplers, keep their positions and numbering with it.
    pub fn record_with_color_samplers(
        &mut self,
        label: impl Into<String>,
        before: Arc<Document>,
        layers: LayerTarget,
        color_samplers: Option<ColorSamplerChange>,
    ) {
        self.changed();
        let undo_or_redo_before = self.undo_or_redo_last;
        let selected_from_before = self.selected_from;
        let redo_before = if !self.non_linear && self.selected_from().is_some_and(|id| self.redo.iter().any(|state| state.id == id)) {
            self.redo.clone()
        } else {
            Vec::new()
        };
        self.clear_last_record();
        self.end_legacy();
        let hidden_before = Self::take_counted_state(&mut self.hidden_undo, &mut self.tiles).filter(|_| self.max_states <= 1);
        Self::take_counted_state(&mut self.hidden_redo, &mut self.tiles);
        self.note_color_sampler_change(color_samplers.is_some());
        if self.max_bytes == 0 {
            self.tiles = None;
        }
        // The tile counter also counted the cleared states this step forgets: rebuild it lazily.
        if self.cleared.take().is_some() {
            self.tiles = None;
        }
        if let Some(tiles) = &mut self.tiles {
            tiles.add(&before);
        }
        let prev_label = std::mem::replace(&mut self.current_label, label.into());
        let before_label = prev_label.clone();
        let prev_layers = std::mem::replace(&mut self.current_layers, layers);
        let prev_visibility = std::mem::take(&mut self.current_visibility);
        let prev_id = std::mem::replace(&mut self.current_id, self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.parents.insert(self.current_id, prev_id);
        let evicted_parent = if self.parents.len() > MAX_PARENTS { self.parents.pop_first() } else { None };
        self.undo.push_back(HistoryState {
            label: prev_label,
            doc: before.clone(),
            layers: prev_layers,
            visibility: prev_visibility,
            color_samplers: self.current_color_samplers.take(),
            // The new step keeps them: only a Brush or History Brush stroke moves one, its own.
            stroke_ends: self.current_stroke_ends,
            id: prev_id,
        });
        let mut moved = 0;
        let kept_source_before = self.kept_source;
        let mut skipped_samplers = None;
        if self.non_linear {
            // `redo` holds the next state last; the list order is oldest first. Their tiles stay
            // counted: they only move from the redo side to the undo side.
            while let Some(state) = self.redo.pop() {
                // The new step follows the last of them in the list but was made from `before`:
                // stepping back to them walks back over their steps.
                merge_ids(&mut self.current_visibility, &state.visibility);
                skipped_samplers = combine_sampler_changes(skipped_samplers, state.color_samplers.clone());
                self.undo.push_back(state);
                moved += 1;
            }
            // A state kept as the source (#12844) is now an ordinary earlier state: left marked, it
            // would be skipped by Step Forward once an Undo puts it back on the redo side.
            self.kept_source = None;
        } else {
            self.discard_later_states(color_samplers.as_ref());
        }
        // A non-linear step was made from an older state but appears after the skipped
        // states. Its edge first reverses their sampler edits, then applies this step's own.
        self.current_color_samplers = combine_sampler_changes(skipped_samplers.map(ColorSamplerChange::reversed), color_samplers.clone());
        let mut evicted = Vec::new();
        let mut merged_visibility_before: Vec<(u64, Vec<LayerId>)> = Vec::new();
        self.evict_over_limit(&mut evicted, &mut merged_visibility_before);
        self.last_record = Some(LastRecord {
            before,
            color_samplers,
            moved,
            redo_before,
            evicted,
            hidden_before,
            merged_visibility_before,
            visibility_capture_before: self.visibility_capture.clone(),
            kept_source_before,
            undo_or_redo_before,
            selected_from_before,
            stand_in: false,
            before_label,
            replaced: Vec::new(),
            evicted_parent,
        });
    }

    /// Drops the oldest states until the undo list and the current state are within [`History::max_states`], keeping
    /// what [`History::rollback`] needs to put them back in `evicted` and `merged_visibility_before`.
    fn evict_over_limit(&mut self, evicted: &mut Vec<EvictedState>, merged_visibility_before: &mut Vec<(u64, Vec<LayerId>)>) {
        let max_past = self.max_states.saturating_sub(1);
        while self.undo.len() > max_past {
            // The History Brush's source doesn't fall off (as in Photoshop): the next oldest does.
            let pinned = self.undo.front().is_some_and(|s| Some(s.id) == self.brush_source);
            let at = usize::from(pinned);
            let Some(state) = self.undo.remove(at) else { break };
            if at > 0 && !state.visibility.is_empty() {
                // Removing an intermediate state after a pinned source: its successor now follows
                // the pinned source directly, so carry its visibility metadata forward (mirroring
                // `History::remove`). Snapshot pre-merge visibility so `rollback` restores it.
                match self.undo.get_mut(at) {
                    Some(next) => {
                        if !merged_visibility_before.iter().any(|(id, _)| *id == next.id) {
                            merged_visibility_before.push((next.id, next.visibility.clone()));
                        }
                        merge_ids(&mut next.visibility, &state.visibility);
                    }
                    None => merge_ids(&mut self.current_visibility, &state.visibility),
                }
            }
            if let Some(tiles) = &mut self.tiles {
                tiles.remove(&state.doc);
            }
            // The pinned state remains reachable, so its next surviving step must include the
            // sampler edits from the removed step. Dropping the oldest state leaves a new baseline.
            let following = if pinned { self.undo.get_mut(at) } else { None };
            if pinned && following.is_none() {
                self.current_color_samplers = combine_sampler_changes(state.color_samplers.clone(), self.current_color_samplers.take());
            }
            evicted.push(EvictedState::new(at, state, following));
        }
        // #31119: at History States = 1 the one earlier state is kept hidden so Undo still takes
        // this step back (and Redo puts it back), while the panel still lists only the current
        // state. A pinned History Brush source or non-linear history keeps the old eviction.
        if self.can_use_hidden_history()
            && let Some(state) = evicted.last().map(|held| held.state.clone())
        {
            if let Some(tiles) = &mut self.tiles {
                tiles.add(&state.doc);
            }
            self.hidden_undo = Some(state);
        }
    }

    /// Forget the later (redo) states a new step discards, except the one that is the History
    /// Brush's source: that state stays and stays the source, so the next click paints from it
    /// again (#12844). It stays the farthest later state, which the History panel lists last and
    /// draws dimmed, and [`History::can_redo`] never offers it as a state to step forward to.
    /// `step` is the new step's own sampler edit. Their tiles leave the counter even when
    /// `last_record.redo_before` keeps the states for a rollback ([`LastRecord::redo_before`]).
    fn discard_later_states(&mut self, step: Option<&ColorSamplerChange>) {
        let kept = self.brush_source.filter(|id| self.redo.iter().any(|state| state.id == *id));
        // The kept state now follows the current one directly, so it covers the visibility changes
        // of the states between them, as removing a state merges them into its successor. Only
        // those: `redo` runs farthest first, so a state the step drops that comes after the kept
        // one stays beyond it.
        let mut spanned: Vec<LayerId> = Vec::new();
        let mut samplers = None;
        for state in self.redo.iter().rev().take_while(|state| Some(state.id) != kept) {
            merge_ids(&mut spanned, &state.visibility);
            samplers = combine_sampler_changes(samplers, state.color_samplers.clone());
        }
        if let Some(tiles) = &mut self.tiles {
            for state in self.redo.iter().filter(|state| Some(state.id) != kept) {
                tiles.remove(&state.doc);
            }
        }
        self.redo.retain(|state| Some(state.id) == kept);
        if let Some(state) = self.redo.first_mut() {
            merge_ids(&mut state.visibility, &spanned);
            // Stepping to it from the new state first takes back the new step's sampler edit.
            let samplers = combine_sampler_changes(samplers, state.color_samplers.take());
            state.color_samplers = combine_sampler_changes(step.cloned().map(ColorSamplerChange::reversed), samplers);
        }
        self.kept_source = kept;
    }

    /// Whether the state with id `id` is the source a step kept past its time (#12844): the History
    /// panel draws that row's name in italics.
    pub fn is_kept_source(&self, id: u64) -> bool {
        self.kept_source == Some(id)
    }

    /// Whether there is an earlier state to step back to (or a Clear History to undo),
    /// excluding a History panel state-change click ([`Self::selected_from`]). Hidden steps are
    /// available in linear history at limit one while no History Brush row is pinned.
    pub fn can_step_back(&self) -> bool {
        self.cleared.is_some() || self.can_pop_undo()
    }
    pub fn can_undo(&self) -> bool {
        self.can_step_back() || self.selected_from().is_some()
    }
    /// Whether the document can step forward to a later state. Hidden Redo has the same limit and
    /// source rules as hidden Undo ([`Self::can_step_back`]). The source state a step kept
    /// ([`History::discard_later_states`], #12844) is listed in that place but is not such a state.
    pub fn can_redo(&self) -> bool {
        self.redo.iter().any(|state| Some(state.id) != self.kept_source) || (self.hidden_redo.is_some() && self.can_use_hidden_history())
    }
    pub fn undo_label(&self) -> Option<&str> {
        if self.cleared.is_some() {
            return Some(CLEAR_HISTORY_LABEL);
        }
        if self.selected_from().is_some() {
            return Some(STATE_CHANGE_LABEL);
        }
        // The label names a listed row: at History States = 1 the step before the current one is
        // kept hidden for Undo but is not a row of the panel (#31119).
        (!self.undo.is_empty()).then_some(self.current_label.as_str())
    }
    /// Label of the step that produced the current document, even when `max_states == 1` evicted
    /// the only past state and [`Self::undo_label`] is `None`.
    pub fn current_label(&self) -> &str {
        &self.current_label
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().or_else(|| self.hidden_redo.as_ref().filter(|_| self.can_use_hidden_history())).map(|s| s.label.as_str())
    }
    /// Labels of the redo states, the next redo first (the History panel's greyed rows).
    pub fn redo_labels(&self) -> impl Iterator<Item = &str> {
        self.redo.iter().rev().map(|s| s.label.as_str())
    }

    /// Set the layers the current document targets from its creation on: when it is first
    /// opened, or when its step coalesces or changes the selection after recording.
    pub fn set_current_layers(&mut self, layers: LayerTarget) {
        self.changed();
        self.current_layers = layers;
    }

    /// Where the last Brush and the last History Brush stroke in the current document ended, as
    /// [`History::set_stroke_ends`] noted them. Each step keeps the ends of the state it was made from, and
    /// moving through History brings back those of the state it reaches (#31941, #33985).
    pub fn stroke_ends(&self) -> StrokeEnds {
        self.current_stroke_ends
    }

    /// Note where the strokes up to the current state ended.
    pub fn set_stroke_ends(&mut self, ends: StrokeEnds) {
        self.changed();
        self.current_stroke_ends = ends;
    }

    /// The sampler edit made by the step at the current History position.
    pub fn current_color_sampler_change(&self) -> Option<&ColorSamplerChange> {
        self.current_color_samplers.as_ref()
    }

    /// Notes that the step at the current position also moved or dropped samplers: a geometry edit
    /// (crop, Canvas Size) carries them along after it is recorded. A step that already edited
    /// them keeps its own list to go back to.
    pub fn add_current_color_samplers(&mut self, change: ColorSamplerChange) {
        self.changed();
        self.note_color_sampler_change(true);
        // The next later state (a kept source, #12844) was reached from the list before this edit.
        if let Some(next) = self.redo.last_mut() {
            next.color_samplers = combine_sampler_changes(Some(change.clone().reversed()), next.color_samplers.take());
        }
        if let Some(held) = &mut self.last_record {
            held.color_samplers = combine_sampler_changes(held.color_samplers.take(), Some(change.clone()));
        }
        self.current_color_samplers = combine_sampler_changes(self.current_color_samplers.take(), Some(change));
    }

    /// The original sampler edit made by the last record, before any non-linear history relocation.
    pub fn recorded_color_sampler_change(&self) -> Option<&ColorSamplerChange> {
        self.last_record.as_ref()?.color_samplers.as_ref()
    }

    /// Changes when a sampler-editing step is recorded or traversed.
    pub fn color_sampler_history_revision(&self) -> u64 {
        self.color_sampler_history_revision
    }

    fn note_color_sampler_change(&mut self, changed: bool) {
        if changed {
            self.color_sampler_history_revision = self.color_sampler_history_revision.wrapping_add(1);
        }
    }

    /// The layers whose visibility the step that produced the current document changed, as the
    /// session reported them with [`History::add_current_visibility`]. With History Options ›
    /// Make Layer Visibility Changes Undoable off, showing or hiding a layer is not a step, so
    /// stepping through history keeps every other layer's visibility as it is; these layers take
    /// the visibility of the state stepped to, since a recorded step changed them.
    pub fn current_visibility(&self) -> &[LayerId] {
        &self.current_visibility
    }

    /// Note layers whose visibility the current step changed (after [`History::record`], and
    /// again when a later change coalesces into the step).
    pub fn add_current_visibility(&mut self, ids: &[LayerId]) {
        self.changed();
        merge_ids(&mut self.current_visibility, ids);
        if let Some(capture) = &mut self.visibility_capture {
            merge_ids(Arc::make_mut(capture), ids);
        }
    }

    /// Retain only changes that recorded edits make undoable, across trimming and local purges.
    pub fn begin_visibility_capture(&mut self, prefix: &[LayerId]) {
        self.changed();
        self.visibility_capture = Some(Arc::new(prefix.to_vec()));
    }

    /// Return the visibility prefix accumulated for the current grouped action, if capture is active.
    pub fn captured_visibility(&self) -> Option<&[LayerId]> {
        self.visibility_capture.as_deref().map(Vec::as_slice)
    }

    /// Release an action's accumulator when a purge leaves no grouped step to publish.
    pub fn end_visibility_capture(&mut self) {
        self.changed();
        self.visibility_capture = None;
    }

    /// An irreversible history purge establishes a new starting point for later edits.
    pub fn was_purged_since(&self, earlier: &Self) -> bool {
        self.purge_generation != earlier.purge_generation
    }

    /// Keep source selections when temporary action rows are consolidated. Return a selected
    /// intermediate state so the caller can retain its pixels as a normal history snapshot.
    /// A source already deleted before consolidation remains unresolved.
    pub fn preserve_action_brush_source(&mut self, later: &Self) -> Option<ActionBrushSource> {
        self.changed();
        let current = self.current_id;
        let prior_current = later.current_id;
        let collapsed = |id| {
            if id == prior_current || self.held_states().any(|state| state.id == id) { None } else { later.held_states().find(|state| state.id == id).cloned() }
        };
        let source = later
            .brush_source
            .and_then(collapsed)
            .map(ActionBrushSource::Current)
            .or_else(|| later.cleared.as_ref().and_then(|cleared| cleared.brush_source).and_then(collapsed).map(ActionBrushSource::Cleared));
        let map = |source: Option<u64>| source.map(|id| if id == prior_current { current } else { id });
        self.brush_source = map(later.brush_source);
        self.brush_source_snapshot = later.brush_source_snapshot;
        // The fold replaces rows, so the state kept as the source is re-derived from the list that
        // survives it: still kept while it is a held later state under its (possibly mapped) id
        // and still the source. A group that moved the source to another row leaves the old kept
        // row behind, so the fold releases it through the same path as other source changes
        // (#12844).
        self.kept_source = map(self.kept_source).filter(|id| self.redo.iter().any(|state| state.id == *id));
        if self.kept_source.is_some_and(|kept| self.brush_source != Some(kept)) {
            self.drop_kept_source();
        }
        if let (Some(dst), Some(src)) = (&mut self.cleared, &later.cleared) {
            dst.brush_source = map(src.brush_source);
            dst.brush_source_snapshot = src.brush_source_snapshot;
            // The same rule for a pending Clear: a group that lets its kept row go takes that row
            // out of the cleared list, so Undo Clear does not hand it back as a later state.
            let kept = map(src.kept_source);
            if dst.kept_source.is_some_and(|old| Some(old) != kept) {
                Self::drop_cleared_kept_source(dst, &mut self.tiles);
            }
            dst.kept_source = kept;
        }
        source
    }

    /// The snapshot retaining a folded row's pixels in the currently active source context.
    pub fn brush_source_snapshot(&self) -> Option<u64> {
        self.brush_source_snapshot
    }

    /// Retain a folded row through a native snapshot, without adding a visible Undo state.
    pub fn set_action_brush_snapshot(&mut self, snapshot: u64) {
        self.changed();
        self.brush_source = None;
        self.brush_source_snapshot = Some(snapshot);
        // No state source is left, so nothing is kept past its time (#12844).
        self.drop_kept_source();
    }

    /// Keep a folded source inactive until Undo Clear History restores its source context.
    pub fn set_cleared_brush_snapshot(&mut self, snapshot: u64) {
        self.changed();
        if let Some(cleared) = &mut self.cleared {
            cleared.brush_source = None;
            cleared.brush_source_snapshot = Some(snapshot);
            // Same rule while the Clear is pending: the state kept as a source goes with it, and
            // with it its tiles - while the Clear can be undone the counter counts the cleared
            // states (#12844).
            Self::drop_cleared_kept_source(cleared, &mut self.tiles);
        }
    }

    /// Undo: `current` becomes redoable; returns the document to make current and the layers it
    /// targeted when it was created.
    pub fn undo(&mut self, current: Arc<Document>) -> Option<(Arc<Document>, LayerTarget)> {
        self.changed();
        // Undo Clear History: the cleared states come back; the document doesn't change.
        if let Some(cleared) = self.cleared.take() {
            let Cleared { undo, redo, hidden_undo, hidden_redo, brush_source, brush_source_snapshot, kept_source } = *cleared;
            self.undo = undo;
            self.redo = redo;
            if self.max_states <= 1 {
                self.hidden_undo = hidden_undo;
                self.hidden_redo = hidden_redo;
            }
            self.brush_source = brush_source;
            self.brush_source_snapshot = brush_source_snapshot;
            self.kept_source = kept_source;
            self.end_legacy();
            self.tiles = None;
            return Some((current, self.current_layers.clone()));
        }
        let (doc, layers) = match self.step_back(current.clone()) {
            Some((state, doc, layers)) => {
                self.redo.push(state);
                (doc, layers)
            }
            None if self.can_use_hidden_history() => {
                // #31119: History States = 1 keeps the one earlier state hidden instead of as a
                // listed row. Undo takes the current step back and keeps it for Redo.
                let prev = self.hidden_undo.take()?;
                if let Some(tiles) = &mut self.tiles {
                    tiles.remove(&prev.doc);
                    tiles.add(&current);
                }
                let label = std::mem::replace(&mut self.current_label, prev.label);
                let layers = std::mem::replace(&mut self.current_layers, prev.layers.clone());
                let visibility = std::mem::replace(&mut self.current_visibility, prev.visibility);
                if let Some(capture) = &mut self.visibility_capture {
                    merge_ids(Arc::make_mut(capture), &visibility);
                }
                self.watched_left = self.watched.is_some();
                let id = std::mem::replace(&mut self.current_id, prev.id);
                let color_samplers = std::mem::replace(&mut self.current_color_samplers, prev.color_samplers);
                self.note_color_sampler_change(color_samplers.is_some());
                self.last_record = None;
                let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, prev.stroke_ends);
                self.hidden_redo = Some(HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id });
                (prev.doc, prev.layers)
            }
            None => return None,
        };
        self.end_legacy();
        Some((doc, layers))
    }

    /// Redo: the mirror of [`Self::undo`].
    pub fn redo(&mut self, current: Arc<Document>) -> Option<(Arc<Document>, LayerTarget)> {
        self.changed();
        if let Some(next) = self.redo.pop() {
            self.end_legacy();
            return Some(self.step_to(next, current));
        }
        if !self.can_use_hidden_history() {
            return None;
        }
        let next = self.hidden_redo.take()?;
        self.end_legacy();
        self.last_record = None;
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&next.doc);
            tiles.add(&current);
        }
        let label = std::mem::replace(&mut self.current_label, next.label);
        let layers = std::mem::replace(&mut self.current_layers, next.layers.clone());
        let visibility = std::mem::replace(&mut self.current_visibility, next.visibility);
        if let Some(capture) = &mut self.visibility_capture {
            merge_ids(Arc::make_mut(capture), &self.current_visibility);
        }
        let id = std::mem::replace(&mut self.current_id, next.id);
        let color_samplers = std::mem::replace(&mut self.current_color_samplers, next.color_samplers);
        self.note_color_sampler_change(self.current_color_samplers.is_some());
        let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, next.stroke_ends);
        self.hidden_undo = Some(HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id });
        Some((next.doc, next.layers))
    }

    /// The state before the current one becomes current: returns `current` as the state it
    /// leaves (for the caller to keep), the document to make current and the layers it targeted.
    fn step_back(&mut self, current: Arc<Document>) -> Option<(HistoryState, Arc<Document>, LayerTarget)> {
        let prev = self.undo.pop_back()?;
        self.clear_last_record();
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&prev.doc);
            tiles.add(&current);
        }
        let label = std::mem::replace(&mut self.current_label, prev.label);
        let layers = std::mem::replace(&mut self.current_layers, prev.layers.clone());
        let visibility = std::mem::replace(&mut self.current_visibility, prev.visibility);
        if let Some(capture) = &mut self.visibility_capture {
            merge_ids(Arc::make_mut(capture), &visibility);
        }
        self.watched_left = self.watched.is_some();
        let id = std::mem::replace(&mut self.current_id, prev.id);
        let color_samplers = std::mem::replace(&mut self.current_color_samplers, prev.color_samplers);
        self.note_color_sampler_change(color_samplers.is_some());
        let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, prev.stroke_ends);
        Some((HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id }, prev.doc, prev.layers))
    }

    /// `next` becomes current and `current` the last past state: returns the document to make
    /// current and the layers it targeted.
    fn step_to(&mut self, next: HistoryState, current: Arc<Document>) -> (Arc<Document>, LayerTarget) {
        self.clear_last_record();
        // Stepping forward onto the state a step kept as the source (#12844) ends the keeping: the
        // state is the current one from here on, so the state a later Undo leaves behind is redoable.
        if self.kept_source == Some(next.id) {
            self.kept_source = None;
        }
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&next.doc);
            tiles.add(&current);
        }
        let label = std::mem::replace(&mut self.current_label, next.label);
        let layers = std::mem::replace(&mut self.current_layers, next.layers.clone());
        let visibility = std::mem::replace(&mut self.current_visibility, next.visibility);
        if let Some(capture) = &mut self.visibility_capture {
            merge_ids(Arc::make_mut(capture), &self.current_visibility);
        }
        let id = std::mem::replace(&mut self.current_id, next.id);
        let color_samplers = std::mem::replace(&mut self.current_color_samplers, next.color_samplers);
        self.note_color_sampler_change(self.current_color_samplers.is_some());
        let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, next.stroke_ends);
        self.undo.push_back(HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id });
        (next.doc, next.layers)
    }

    /// Use Legacy Undo Shortcuts' ⌘Z after a step: undo it, but take `current` off the list
    /// instead of keeping it as a later (dimmed) state. It is held outside the list until
    /// [`Self::restore_held`] brings it back as the same state, and any other change to the list
    /// discards it. `None` (changing nothing) when there is no available earlier state or Clear
    /// History can still be undone.
    pub fn hold_current(&mut self, current: Arc<Document>) -> Option<(Arc<Document>, LayerTarget)> {
        if self.cleared.is_some() || !self.can_pop_undo() {
            return None;
        }
        self.changed();
        let (doc, layers) = match self.step_back(current.clone()) {
            Some((state, doc, layers)) => {
                self.end_legacy();
                // Its tiles stay counted: the held state is still held by history.
                self.held_undone = Some(state);
                (doc, layers)
            }
            None => {
                // #31119: history limit 1 keeps the one earlier state hidden; hold the current
                // step the same way, and bring the hidden earlier state back as current.
                let prev = self.hidden_undo.take()?;
                self.end_legacy();
                self.last_record = None;
                if let Some(tiles) = &mut self.tiles {
                    tiles.remove(&prev.doc);
                    tiles.add(&current);
                }
                let label = std::mem::replace(&mut self.current_label, prev.label);
                let layers = std::mem::replace(&mut self.current_layers, prev.layers.clone());
                let visibility = std::mem::replace(&mut self.current_visibility, prev.visibility);
                if let Some(capture) = &mut self.visibility_capture {
                    merge_ids(Arc::make_mut(capture), &visibility);
                }
                self.watched_left = self.watched.is_some();
                let id = std::mem::replace(&mut self.current_id, prev.id);
                let color_samplers = std::mem::replace(&mut self.current_color_samplers, prev.color_samplers);
                self.note_color_sampler_change(color_samplers.is_some());
                let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, prev.stroke_ends);
                self.held_undone = Some(HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id });
                self.held_hidden = true;
                (prev.doc, prev.layers)
            }
        };
        Some((doc, layers))
    }

    /// Bring back the state [`Self::hold_current`] took off the list: it is current again and
    /// `current` the last past state, listed or hidden as it was before the hold. `None` when no
    /// held state is available.
    pub fn restore_held(&mut self, current: Arc<Document>) -> Option<(Arc<Document>, LayerTarget)> {
        if self.held_hidden && !self.can_use_hidden_history() {
            return None;
        }
        let next = self.held_undone.take()?;
        self.changed();
        self.step_run = None;
        self.selected_from = SelectedFrom::None;
        if std::mem::take(&mut self.held_hidden) {
            self.clear_last_record();
            if let Some(tiles) = &mut self.tiles {
                tiles.remove(&next.doc);
                tiles.add(&current);
            }
            let label = std::mem::replace(&mut self.current_label, next.label);
            let layers = std::mem::replace(&mut self.current_layers, next.layers.clone());
            let visibility = std::mem::replace(&mut self.current_visibility, next.visibility);
            if let Some(capture) = &mut self.visibility_capture {
                merge_ids(Arc::make_mut(capture), &self.current_visibility);
            }
            let id = std::mem::replace(&mut self.current_id, next.id);
            let color_samplers = std::mem::replace(&mut self.current_color_samplers, next.color_samplers);
            self.note_color_sampler_change(self.current_color_samplers.is_some());
            let stroke_ends = std::mem::replace(&mut self.current_stroke_ends, next.stroke_ends);
            self.hidden_undo = Some(HistoryState { label, doc: current, layers, visibility, color_samplers, stroke_ends, id });
            return Some((next.doc, next.layers));
        }
        Some(self.step_to(next, current))
    }

    /// The label of the state [`Self::hold_current`] took off the list, while it can be restored.
    pub fn held_label(&self) -> Option<&str> {
        self.held_undone.as_ref().filter(|_| !self.held_hidden || self.can_use_hidden_history()).map(|state| state.label.as_str())
    }

    /// The [`HistoryState::id`] of the state [`Self::hold_current`] took off the list, while it is held.
    pub fn held_id(&self) -> Option<u64> {
        self.held_undone.as_ref().map(|state| state.id)
    }

    /// Follow the state with id `id` (the current one, say) from now on, in place of any state followed before:
    /// [`History::left_since_watch`] tells whether History has stepped back since, from that state or a later one.
    /// Unlike the rows, this stays true after a redo, and when a new step in non-linear history has put the state
    /// among the past rows.
    pub fn watch(&mut self, id: u64) {
        self.watched = Some(id);
        self.watched_left = false;
    }

    /// Whether the state with id `id` is the one [`History::watch`] follows and History has stepped back since.
    pub fn left_since_watch(&self, id: u64) -> bool {
        self.watched == Some(id) && self.watched_left
    }

    /// Follow what `later` follows, with whether it has stepped back since: for a history consolidated from an
    /// earlier snapshot, whose steps back are in `later` only.
    pub fn keep_watch_from(&mut self, later: &Self) {
        self.watched = later.watched;
        self.watched_left = later.watched_left;
    }

    /// [`HistoryState::id`] of the current state.
    pub fn current_id(&self) -> u64 {
        self.current_id
    }

    /// The id the next state gets: every state made from now on has an id from here up, and none made before has.
    pub fn next_state_id(&self) -> u64 {
        self.next_id
    }

    /// Whether the current state is the state with id `id` or was made from it, through any number of steps, whether
    /// or not History still holds the states between. A state an undo left behind and a step after it discarded (or
    /// moved before the new step in non-linear history) is no ancestor: row order says nothing about that. `false`
    /// when the chain is older than the last [`MAX_PARENTS`] steps.
    pub fn derives_from(&self, id: u64) -> bool {
        let mut at = self.current_id;
        for _ in 0..=self.parents.len() {
            if at == id {
                return true;
            }
            match self.parents.get(&at) {
                Some(parent) => at = *parent,
                None => return false,
            }
        }
        false
    }

    /// The run of Step Backward / Step Forward moves ⌘Z treats as one state change, while both
    /// of its states are still rows.
    pub fn step_run(&self) -> Option<StepRun> {
        self.step_run.filter(|run| self.row_of(run.anchor).is_some() && run.stood.is_none_or(|id| self.row_of(id).is_some()))
    }

    /// Note the run of steps that has led to the current state: it began at the state with id
    /// `anchor`, and with `stood` it was taken back there from the state with that id. Call it
    /// after the move; the move itself ended the run before.
    pub fn set_step_run(&mut self, anchor: u64, stood: Option<u64>) {
        self.changed();
        self.step_run = Some(StepRun { anchor, stood });
    }

    /// The state id current before a single click in the History panel (`history.selectState`),
    /// while that state is still a row other than the current one (#30338).
    pub fn selected_from(&self) -> Option<u64> {
        match self.selected_from {
            SelectedFrom::Single { from, .. } if from != self.current_id && self.row_of(from).is_some() => Some(from),
            _ => None,
        }
    }

    /// Monotonic serial of the pending single History panel click, while [`Self::selected_from`]
    /// is still active. Lets external undo stacks compare recency without relying on row ids.
    pub fn selected_from_serial(&self) -> Option<u64> {
        match self.selected_from {
            SelectedFrom::Single { from, serial } if from != self.current_id && self.row_of(from).is_some() => Some(serial),
            _ => None,
        }
    }

    /// Whether the cursor arrived here via one or more consecutive History panel clicks
    /// (`history.selectState`) with no intervening edit or Undo/Redo.
    pub fn in_state_click_chain(&self) -> bool {
        matches!(self.selected_from, SelectedFrom::Multiple) || self.selected_from().is_some()
    }

    /// Record a History panel click (`history.selectState`) that left state `from`.
    /// When `chained` is true (another click already brought the cursor to `from`), consecutive
    /// clicks keep Undo's normal step-back behaviour instead of jumping back to `from`.
    /// Call after the jump; the steps of the jump itself cleared any earlier state.
    pub fn note_state_click(&mut self, from: u64, chained: bool) {
        self.changed();
        self.selected_from = if chained {
            SelectedFrom::Multiple
        } else {
            self.state_click_serial = self.state_click_serial.wrapping_add(1);
            SelectedFrom::Single { from, serial: self.state_click_serial }
        };
    }

    /// Note that Edit › Undo or Redo made the move just taken, for Toggle Last State (#29663). Call it after the move.
    pub fn note_undo_or_redo(&mut self) {
        self.changed();
        self.undo_or_redo_last = true;
    }

    /// Whether Edit › Undo or Redo made the last move: there is no last state to toggle until a new step.
    pub fn undo_or_redo_last(&self) -> bool {
        self.undo_or_redo_last
    }

    /// What Use Legacy Undo Shortcuts' ⌘Z does now: undo Clear History while it can, else bring
    /// back the state it took off, else take a run of steps back or put it back, else step
    /// forward when there is a later state, else take the current state off the list.
    pub fn legacy_toggle(&self) -> LegacyToggle {
        if self.cleared.is_some() {
            return LegacyToggle::UndoClear;
        }
        if self.held_label().is_some() {
            return LegacyToggle::Restore;
        }
        match self.step_run() {
            Some(StepRun { anchor, .. }) if anchor != self.current_id => return LegacyToggle::Revert { anchor },
            Some(StepRun { anchor, stood: Some(stood) }) if stood != anchor => return LegacyToggle::Resume { anchor, stood },
            _ => {}
        }
        if self.can_redo() {
            LegacyToggle::Redo
        } else if !self.can_pop_undo() {
            LegacyToggle::Nothing
        } else {
            LegacyToggle::Hold
        }
    }

    /// Entries for a History panel: past labels oldest→newest, then the current label.
    pub fn entries(&self) -> Vec<String> {
        self.undo.iter().map(|s| s.label.clone()).chain(std::iter::once(self.current_label.clone())).collect()
    }

    /// Document of past entry `i`, indexed like [`History::entries`] (0 = oldest). The last entry is
    /// the current document, which the history does not hold, so it (and any index past it) is `None`.
    pub fn state(&self, i: usize) -> Option<Arc<Document>> {
        self.undo.get(i).map(|s| s.doc.clone())
    }

    /// Id of History panel row `i`: the [`History::entries`] (0 = oldest, then the current state),
    /// then the redo states, the next redo first ([`History::redo_labels`]). `None` past the end.
    pub fn row_id(&self, i: usize) -> Option<u64> {
        let past = self.undo.len();
        match i.checked_sub(past) {
            None => self.undo.get(i).map(|s| s.id),
            Some(0) => Some(self.current_id),
            Some(k) => self.redo.iter().rev().nth(k - 1).map(|s| s.id),
        }
    }

    /// Visible History panel row ids in order, including the current and dimmed redo rows.
    pub fn row_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.undo.iter().map(|state| state.id).chain(std::iter::once(self.current_id)).chain(self.redo.iter().rev().map(|state| state.id))
    }

    /// The ids of every state that can still come back: the rows, the states Clear History took
    /// off while it can be undone, the states the latest record can put back on rollback, and
    /// the state legacy ⌘Z took off the list ([`Self::hold_current`]).
    pub fn kept_ids(&self) -> impl Iterator<Item = u64> + '_ {
        let cleared = self.cleared.iter().flat_map(|c| c.undo.iter().chain(c.redo.iter()).chain(c.hidden_undo.iter()).chain(c.hidden_redo.iter()));
        let hidden = self.hidden_undo.iter().chain(self.hidden_redo.iter());
        let rollback = self.last_record.iter().flat_map(|r| {
            r.evicted.iter().map(|held| &held.state).chain(&r.hidden_before).chain(r.redo_before.iter().filter(|state| Some(state.id) != self.kept_source))
        });
        self.row_ids().chain(cleared.chain(rollback).chain(self.held_undone.iter()).chain(hidden).map(|state| state.id))
    }

    /// The History panel row of the state with id `id`, if it is still held.
    pub fn row_of(&self, id: u64) -> Option<usize> {
        let past = self.undo.len();
        if id == self.current_id {
            return Some(past);
        }
        if let Some(i) = self.undo.iter().position(|s| s.id == id) {
            return Some(i);
        }
        self.redo.iter().rev().position(|s| s.id == id).map(|k| past + 1 + k)
    }

    /// The id of the state before the current one: the last listed past row, or at History States = 1
    /// the hidden state Undo goes back to (#31119), which has no row. `None` when there is none.
    pub fn previous_id(&self) -> Option<u64> {
        self.undo.back().map(|s| s.id).or_else(|| self.hidden_undo.as_ref().filter(|_| self.can_use_hidden_history()).map(|s| s.id))
    }

    /// Document of the state `id`: that of its History panel row (see [`History::row_doc`]), or the hidden
    /// state Undo goes back to at History States = 1, which has no row (#31119). `current` is the current document.
    pub fn state_doc(&self, id: u64, current: &Arc<Document>) -> Option<Arc<Document>> {
        match self.row_of(id) {
            Some(row) => self.row_doc(row, current),
            None => self.hidden_undo.as_ref().filter(|s| s.id == id && self.can_use_hidden_history()).map(|s| s.doc.clone()),
        }
    }

    /// Document of History panel row `i` (see [`History::row_id`]); `current` is the current
    /// document, which the history does not hold.
    pub fn row_doc(&self, i: usize, current: &Arc<Document>) -> Option<Arc<Document>> {
        let past = self.undo.len();
        match i.checked_sub(past) {
            None => self.state(i),
            Some(0) => Some(current.clone()),
            Some(k) => self.redo.iter().rev().nth(k - 1).map(|s| s.doc.clone()),
        }
    }

    /// Make row `i` the History Brush's source (the History panel's source column). It stays on
    /// that state while older states fall off, and the state itself is kept when it would fall off
    /// the history (by count or memory); `false` if there is no such row. The state a previous
    /// source left behind in the list goes with that choice, as it would have gone with the step
    /// that discarded it (#12844).
    pub fn set_brush_source(&mut self, i: usize) -> bool {
        self.changed();
        let Some(id) = self.row_id(i) else { return false };
        if self.kept_source.is_some_and(|kept| kept != id) {
            self.drop_kept_source();
        }
        self.brush_source = Some(id);
        self.brush_source_snapshot = None;
        true
    }

    /// The History Brush's source row: the oldest state held by default, else the state set with
    /// [`History::set_brush_source`]. A new step keeps a source that was one of its discarded later
    /// states, so it stays the source (#12844). `None` once that state is gone (deleted, or dropped
    /// when another source is set): as in Photoshop, there is then no source until one is set.
    pub fn brush_source(&self) -> Option<usize> {
        match self.brush_source {
            None => Some(0),
            Some(id) => self.row_of(id),
        }
    }

    /// Number of past states (entries before the current one).
    pub fn past_len(&self) -> usize {
        self.undo.len()
    }

    /// Rename the current step (e.g. after folding several steps into one with [`Self::purge_last`]).
    pub fn set_current_label(&mut self, label: impl Into<String>) {
        self.changed();
        self.current_label = label.into();
    }

    /// The user's Edit › Purge › Undo also starts a new action-history boundary. Internal
    /// compound commands use [`Self::purge_last`] to fold their records without this boundary.
    pub fn purge_undo(&mut self) -> bool {
        self.changed();
        let purged = self.purge_last();
        if purged {
            self.purge_generation = self.purge_generation.wrapping_add(1);
        }
        purged
    }

    /// Forget the most recent undo state and every redo state: the
    /// last step can no longer be undone and its pixels are released.
    pub fn purge_last(&mut self) -> bool {
        self.changed();
        self.end_legacy();
        self.clear_redo();
        self.clear_last_record();
        if self.cleared.take().is_some() {
            self.tiles = None;
            return true;
        }
        let Some(state) = self.undo.pop_back() else {
            // #31119: History States = 1 keeps the step before the current one hidden, so purging
            // the last undo forgets that state too.
            let Some(state) = Self::take_counted_state(&mut self.hidden_undo, &mut self.tiles) else { return false };
            merge_ids(&mut self.current_visibility, &state.visibility);
            self.current_color_samplers = combine_sampler_changes(state.color_samplers, self.current_color_samplers.take());
            return true;
        };
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&state.doc);
        }
        // The current step now starts where the purged one did.
        merge_ids(&mut self.current_visibility, &state.visibility);
        self.current_color_samplers = combine_sampler_changes(state.color_samplers, self.current_color_samplers.take());
        true
    }

    /// Delete the past state at entry `i` (indexed like [`History::entries`]) and nothing else,
    /// as the History panel's Delete does in non-linear history. The current state is not held
    /// here (the session steps back first) and the oldest state can't be removed this way
    /// either, since every later state would lose its starting point in the list. Returns
    /// whether a state was removed.
    pub fn remove(&mut self, i: usize) -> bool {
        self.changed();
        if i == 0 {
            return false;
        }
        let Some(state) = self.undo.remove(i) else { return false };
        self.end_legacy();
        self.clear_last_record();
        // A state never stops being the kept source one by being deleted (#12844): the field only
        // ever names the farthest later state, and this is the list's guard for that.
        if self.kept_source == Some(state.id) {
            self.kept_source = None;
        }
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&state.doc);
        }
        // The state after it now follows the one before it.
        let (visibility, color_samplers) = match self.undo.get_mut(i) {
            Some(next) => (&mut next.visibility, &mut next.color_samplers),
            None => (&mut self.current_visibility, &mut self.current_color_samplers),
        };
        merge_ids(visibility, &state.visibility);
        *color_samplers = combine_sampler_changes(state.color_samplers, color_samplers.take());
        true
    }

    /// Delete the later (redo) state `j` (0 = the next redo, as [`History::redo_labels`] lists
    /// them) and nothing else: the History panel's Delete on a dimmed state in non-linear
    /// history. Returns whether a state was removed.
    pub fn remove_later(&mut self, j: usize) -> bool {
        self.changed();
        let Some(k) = self.redo.len().checked_sub(j.saturating_add(1)) else { return false };
        let state = self.redo.remove(k);
        self.end_legacy();
        self.clear_last_record();
        // Deleting the state that was kept as the source ends the keeping; the source then names no
        // row, as for any deleted source (#12844).
        if self.kept_source == Some(state.id) {
            self.kept_source = None;
        }
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&state.doc);
        }
        // The state after it in the list (the one before it in `redo`) now follows the state
        // before it.
        if let Some(next) = k.checked_sub(1).and_then(|n| self.redo.get_mut(n)) {
            merge_ids(&mut next.visibility, &state.visibility);
            next.color_samplers = combine_sampler_changes(state.color_samplers, next.color_samplers.take());
        }
        true
    }

    /// Go over the undone states, so no redo brings back what they should no longer hold: the redo
    /// states in list order and the one legacy ⌘Z took off the list. `rework` is given the document
    /// of the state before each one, as it was whatever became of that state (`current` for the
    /// next redo and the held state), and the state's own, and says what becomes of it. A
    /// discarded state goes as [`Self::remove_later`] deletes it, which ends the legacy toggle, as
    /// every change to the list does; a replaced one keeps its place, name and id. The History
    /// Brush's source given [`UndoneState::DiscardUnlessSource`] is replaced instead; if that is
    /// the held state, it goes back on the list as the farthest later state, since off the list it
    /// is no source. Returns whether any state was discarded or replaced.
    pub fn rework_undone(&mut self, current: &Arc<Document>, mut rework: impl FnMut(&Document, &Document) -> UndoneState) -> bool {
        let mut changed = false;
        // The source state that stays only because it is the source, and the held one while it
        // waits to go back on the list.
        let mut stayed = None;
        let mut unheld = None;
        if let Some(state) = &self.held_undone {
            let id = state.id;
            match rework(current, &state.doc) {
                UndoneState::Keep => {}
                UndoneState::DiscardUnlessSource(doc) if self.brush_source == Some(id) => {
                    self.replace_undone_doc(None, doc);
                    // Taken now: discarding a redo state below would drop a held one.
                    unheld = self.held_undone.take();
                    stayed = Some(id);
                    changed = true;
                }
                UndoneState::Discard | UndoneState::DiscardUnlessSource(_) => {
                    self.changed();
                    self.end_legacy();
                    changed = true;
                }
                UndoneState::Replace(doc) => {
                    self.replace_undone_doc(None, doc);
                    changed = true;
                }
            }
        }
        let mut before = current.clone();
        // `redo` holds the next redo last: list order runs from its end to its start.
        for k in (0..self.redo.len()).rev() {
            let Some((id, doc)) = self.redo.get(k).map(|state| (state.id, state.doc.clone())) else { continue };
            match rework(&before, &doc) {
                UndoneState::Keep => {}
                UndoneState::DiscardUnlessSource(replacement) if self.brush_source == Some(id) => {
                    self.replace_undone_doc(Some(k), replacement);
                    stayed = Some(id);
                    changed = true;
                }
                UndoneState::Discard | UndoneState::DiscardUnlessSource(_) => {
                    self.remove_later(self.redo.len() - 1 - k);
                    changed = true;
                }
                UndoneState::Replace(replacement) => {
                    self.replace_undone_doc(Some(k), replacement);
                    changed = true;
                }
            }
            before = doc;
        }
        if let Some(state) = unheld {
            self.redo.insert(0, state);
        }
        // With later states beyond it, Redo passes through it to reach them.
        if let Some(id) = stayed
            && self.redo.first().is_some_and(|state| state.id == id)
        {
            self.end_legacy();
            self.clear_last_record();
            self.kept_source = Some(id);
        }
        changed
    }

    /// Give the redo state at `redo[k]`, or with `None` the held state, the document `doc`.
    fn replace_undone_doc(&mut self, k: Option<usize>, doc: Arc<Document>) {
        let state = match k {
            Some(k) => self.redo.get_mut(k),
            None => self.held_undone.as_mut(),
        };
        let Some(state) = state else { return };
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&state.doc);
            tiles.add(&doc);
        }
        if let Some(saved) = self.last_record.as_mut().and_then(|r| r.redo_before.iter_mut().find(|saved| saved.id == state.id)) {
            saved.doc = doc.clone();
        }
        state.doc = doc;
        self.changed();
    }

    /// Step back like [`History::undo`] but drop the current document instead of making it
    /// redoable: the current state is deleted while the redo states (later states in the
    /// list) stay. Returns the document to make current and the layers it targeted.
    pub fn drop_current(&mut self) -> Option<(Arc<Document>, LayerTarget)> {
        let prev = match self.undo.pop_back() {
            Some(prev) => prev,
            None if self.can_use_hidden_history() => {
                let prev = self.hidden_undo.take()?;
                Self::take_counted_state(&mut self.hidden_redo, &mut self.tiles);
                prev
            }
            None => return None,
        };
        self.changed();
        self.end_legacy();
        self.clear_last_record();
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&prev.doc);
        }
        self.current_label = prev.label;
        self.current_layers = prev.layers.clone();
        self.watched_left = self.watched.is_some();
        self.current_id = prev.id;
        let dropped = std::mem::replace(&mut self.current_visibility, prev.visibility);
        let color_samplers = std::mem::replace(&mut self.current_color_samplers, prev.color_samplers);
        self.note_color_sampler_change(color_samplers.is_some());
        self.current_stroke_ends = prev.stroke_ends;
        // The next later state now follows `prev`.
        if let Some(next) = self.redo.last_mut() {
            merge_ids(&mut next.visibility, &dropped);
            next.color_samplers = combine_sampler_changes(color_samplers, next.color_samplers.take());
        }
        Some((prev.doc, prev.layers))
    }

    /// Take back the most recent [`History::record`] exactly, for a compound command whose later
    /// part failed: the document it replaced becomes current again, the current document is
    /// dropped. Later states moved by a non-linear record or needed to undo a History panel
    /// click go back to the redo side. States dropped for the record by the state limit or the
    /// byte budget also go back, including the previous hidden undo state at limit one. Returns
    /// `None` (changing nothing) when something else changed the list since that record, e.g. an
    /// undo. The caller then falls back to [`History::undo`].
    pub fn rollback(&mut self) -> Option<(Arc<Document>, LayerTarget)> {
        self.changed();
        let held = self.last_record.as_ref()?;
        if self.undo.len().saturating_add(held.evicted.len()) <= held.moved + usize::from(held.stand_in) {
            return None;
        }
        let LastRecord {
            before,
            moved,
            mut redo_before,
            evicted,
            hidden_before,
            merged_visibility_before,
            visibility_capture_before,
            kept_source_before,
            color_samplers,
            undo_or_redo_before,
            selected_from_before,
            stand_in,
            replaced,
            before_label: _,
            evicted_parent,
        } = self.last_record.take()?;
        // States whose document was rewritten for the step read as they did before it (tiles stay as counted: the
        // rewrite kept the pixels).
        let listed = self.undo.iter_mut().chain(&mut self.redo).chain(&mut self.held_undone);
        let cleared = self.cleared.iter_mut().flat_map(|c| c.undo.iter_mut().chain(&mut c.redo));
        for state in listed.chain(cleared) {
            if let Some((_, original)) = replaced.iter().find(|(id, _)| *id == state.id) {
                state.doc = original.clone();
            }
        }
        self.end_legacy();
        self.undo_or_redo_last = undo_or_redo_before;
        self.selected_from = selected_from_before;
        // #31119: the hidden earlier state a limit-one record kept goes with the record; the
        // evicted state it was made from is put back below.
        Self::take_counted_state(&mut self.hidden_undo, &mut self.tiles);
        if self.max_states <= 1 {
            self.hidden_undo = hidden_before;
            if let (Some(state), Some(tiles)) = (&self.hidden_undo, &mut self.tiles) {
                tiles.add(&state.doc);
            }
        }
        self.visibility_capture = visibility_capture_before;
        self.note_color_sampler_change(color_samplers.is_some());
        if !redo_before.is_empty() {
            // A row that is no longer the brush source is not put back.
            if kept_source_before != self.brush_source {
                redo_before.retain(|state| Some(state.id) != kept_source_before);
            }
            // The record took the discarded states' tiles out of the counter, except the kept
            // source's, which stayed in `redo`: the rows put back are counted in place of those.
            if let Some(tiles) = &mut self.tiles {
                for state in &self.redo {
                    tiles.remove(&state.doc);
                }
                for state in &redo_before {
                    tiles.add(&state.doc);
                }
            }
            self.redo = redo_before;
            self.kept_source = None;
        }
        // The state a linear record kept as the source follows the state before the record again.
        if self.kept_source.is_some()
            && let Some(kept) = self.redo.last_mut()
        {
            kept.color_samplers = combine_sampler_changes(color_samplers, kept.color_samplers.take());
        }
        // Put each back where it was taken off, the last one taken off first. One dropped after its document was
        // rewritten gets its own back first.
        for EvictedState { index, mut state, following_samplers } in evicted.into_iter().rev() {
            if let Some((_, original)) = replaced.iter().find(|(id, _)| *id == state.id) {
                state.doc = original.clone();
            }
            if let Some((change, following)) = following_samplers.zip(self.undo.get_mut(index)) {
                following.color_samplers = change;
            }
            if let Some(tiles) = &mut self.tiles {
                tiles.add(&state.doc);
            }
            self.undo.insert(index.min(self.undo.len()), state);
        }
        for (id, orig_vis) in merged_visibility_before {
            if let Some(state) = self.undo.iter_mut().find(|s| s.id == id) {
                state.visibility = orig_vis;
            }
        }
        // The state a record added after the moved ones for the current document: it is gone, not moved back.
        if stand_in
            && let Some(state) = self.undo.pop_back()
            && let Some(tiles) = &mut self.tiles
        {
            tiles.remove(&state.doc);
        }
        for _ in 0..moved {
            // Tiles stay counted: they only move back to the redo side.
            let state = self.undo.pop_back()?;
            self.redo.push(state);
        }
        // A non-linear record released the kept source (#12844); back on the later side, and still
        // the source, it is kept again, as before the record.
        if kept_source_before.is_some_and(|id| self.brush_source == Some(id) && self.redo.iter().any(|state| state.id == id)) {
            self.kept_source = kept_source_before;
        }
        let prev = self.undo.pop_back()?;
        if let Some(tiles) = &mut self.tiles {
            tiles.remove(&prev.doc);
        }
        self.current_label = prev.label;
        self.current_layers = prev.layers.clone();
        self.current_visibility = prev.visibility;
        self.current_stroke_ends = prev.stroke_ends;
        self.current_color_samplers = prev.color_samplers;
        // Taking back a later step that failed is no move: only the followed state's own rollback leaves it.
        self.watched_left |= self.watched == Some(self.current_id);
        // The chain reads as before the record: the state taken back has no link, and the oldest one it pushed out is back.
        self.parents.remove(&self.current_id);
        self.parents.extend(evicted_parent);
        self.current_id = prev.id;
        // The document the record replaced, not the listed state's: that one may read differently on purpose
        // ([`History::replace_state_documents`]).
        Some((before, prev.layers))
    }

    /// The document the most recent [`History::record`] replaced, while [`History::rollback`]
    /// can still take that record back.
    pub fn recorded_before(&self) -> Option<Arc<Document>> {
        self.last_record.as_ref().map(|held| held.before.clone())
    }

    /// Keep identifiers consumed by a completed compound operation reserved when its history
    /// is consolidated from an earlier snapshot. Removed rows must not name a later state.
    pub fn reserve_ids_from(&mut self, later: &Self) {
        self.changed();
        self.next_id = self.next_id.max(later.next_id);
    }

    /// Forget the redo states, e.g. after undoing half of a compound step that failed, or after the
    /// History panel deleted a state. The source state a step had kept goes with them: the
    /// source is then gone until another is set (#12844). A recorded step takes the different path
    /// of [`History::discard_later_states`], which keeps its source.
    pub fn clear_redo(&mut self) {
        self.changed();
        self.end_legacy();
        if !self.redo.is_empty() || self.hidden_redo.is_some() || self.last_record.as_ref().is_some_and(|record| !record.redo_before.is_empty()) {
            self.clear_last_record();
        }
        if let Some(tiles) = &mut self.tiles {
            for state in &self.redo {
                tiles.remove(&state.doc);
            }
        }
        self.redo.clear();
        Self::take_counted_state(&mut self.hidden_redo, &mut self.tiles);
        self.kept_source = None;
    }

    /// Take the state kept as the History Brush's source (#12844) off the list again: another row
    /// or a snapshot became the source, or Purge › Histories left no state source to keep it for.
    fn drop_kept_source(&mut self) {
        let Some(kept) = self.kept_source.take() else { return };
        if let Some(tiles) = &mut self.tiles
            && let Some(state) = self.redo.iter().find(|state| state.id == kept)
        {
            tiles.remove(&state.doc);
        }
        self.redo.retain(|state| state.id != kept);
    }

    /// The same release as [`Self::drop_kept_source`], for a pending Clear: while the Clear can be
    /// undone its own states are what history holds, so its kept row and its tiles go together
    /// (#12844).
    fn drop_cleared_kept_source(cleared: &mut Cleared, tiles: &mut Option<tiles::Tiles>) {
        let Some(kept) = cleared.kept_source.take() else { return };
        if let Some(tiles) = tiles
            && let Some(state) = cleared.redo.iter().find(|state| state.id == kept)
        {
            tiles.remove(&state.doc);
        }
        cleared.redo.retain(|state| state.id != kept);
    }

    /// Forget every past and redo state (Edit › Purge › Histories). The History Brush's source
    /// goes back to the default, the oldest state held (now the current one): a source set on a
    /// state the purge removed would otherwise leave no source.
    pub fn clear(&mut self) {
        self.changed();
        self.purge_generation = self.purge_generation.wrapping_add(1);
        self.last_record = None;
        self.current_visibility.clear();
        self.current_color_samplers = None;
        self.undo.clear();
        self.redo.clear();
        self.tiles = None;
        self.cleared = None;
        self.held_undone = None;
        self.held_hidden = false;
        self.step_run = None;
        self.hidden_undo = None;
        self.hidden_redo = None;
        self.undo_or_redo_last = false;
        self.selected_from = SelectedFrom::None;
        self.reset_brush_source();
    }

    /// Make the History Brush's source the default again (the oldest state held), pinning no state
    /// and letting go of any state a step kept only because it was the source (#12844).
    pub fn reset_brush_source(&mut self) {
        self.changed();
        self.brush_source = None;
        self.brush_source_snapshot = None;
        self.drop_kept_source();
    }

    /// History panel › Clear History: take every state but the current one off the list without
    /// changing the document. Unlike [`Self::clear`] (Edit › Purge › Histories) it is undoable:
    /// the next [`Self::undo`] puts the states back, and the next recorded step forgets them.
    /// The History Brush's source goes back to the default until that undo, as in [`Self::clear`].
    /// Returns false (and changes nothing) when there are no listed past or redo states and no
    /// limit-one hidden Undo or Redo to clear.
    pub fn clear_states(&mut self) -> bool {
        self.changed();
        let has_hidden = self.max_states <= 1 && (self.hidden_undo.is_some() || self.hidden_redo.is_some());
        if self.undo.is_empty() && self.redo.is_empty() && !has_hidden {
            return false;
        }
        self.clear_states_including_empty();
        true
    }

    /// Preserve a Clear already accepted during an action when its command-local rows fold
    /// into this captured history, which may have no rows. Ordinary empty Clear still refuses.
    pub fn preserve_action_clear(&mut self, later: &Self) {
        self.changed();
        if later.is_cleared() && !self.is_cleared() {
            self.clear_states_including_empty();
        }
    }

    /// Apply an accepted Clear to an empty captured history as well as populated histories, preserving its boundary.
    fn clear_states_including_empty(&mut self) {
        self.end_legacy();
        let undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        let hidden_undo = self.hidden_undo.take();
        let hidden_redo = self.hidden_redo.take();
        let brush_source = self.brush_source.take();
        let brush_source_snapshot = self.brush_source_snapshot.take();
        let kept_source = self.kept_source.take();
        self.cleared = Some(Box::new(Cleared { undo, redo, hidden_undo, hidden_redo, brush_source, brush_source_snapshot, kept_source }));
        self.last_record = None;
        self.tiles = None;
    }

    /// Whether the last change to the list was Clear History (so undo restores the states).
    pub fn is_cleared(&self) -> bool {
        self.cleared.is_some()
    }

    /// Every undo, redo and legacy held state, including hidden states that Undo Clear can restore.
    fn held_states(&self) -> impl Iterator<Item = &HistoryState> {
        let (undo, redo, hidden_undo, hidden_redo) = match &self.cleared {
            Some(c) => (&c.undo, &c.redo, &c.hidden_undo, &c.hidden_redo),
            None => (&self.undo, &self.redo, &self.hidden_undo, &self.hidden_redo),
        };
        undo.iter().chain(redo).chain(&self.held_undone).chain(hidden_undo).chain(hidden_redo)
    }

    /// Every document history holds, what a rollback or a taken back Clear History needs included.
    pub fn documents(&self) -> impl Iterator<Item = &Arc<Document>> {
        let listed = self.undo.iter().chain(&self.redo).chain(&self.held_undone).chain(self.hidden_undo.iter()).chain(self.hidden_redo.iter());
        let cleared = self.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo).chain(c.hidden_undo.iter()).chain(c.hidden_redo.iter()));
        let last = self.last_record.iter().flat_map(|r| {
            r.evicted
                .iter()
                .map(|e| &e.state.doc)
                .chain(r.hidden_before.iter().map(|s| &s.doc))
                .chain(r.redo_before.iter().map(|s| &s.doc))
                .chain([&r.before])
                .chain(r.replaced.iter().map(|(_, doc)| doc))
        });
        listed.chain(cleared).map(|s| &s.doc).chain(last)
    }

    /// Swaps each document `replacement` gives another for, for a change that is no step and so
    /// must be in every state a step can lead to. The replacements keep the documents' pixels and
    /// embedded contents: the memory figures don't change.
    pub fn replace_documents(&mut self, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
        let listed =
            self.undo.iter_mut().chain(&mut self.redo).chain(&mut self.held_undone).chain(self.hidden_undo.iter_mut()).chain(self.hidden_redo.iter_mut());
        let cleared =
            self.cleared.iter_mut().flat_map(|c| c.undo.iter_mut().chain(&mut c.redo).chain(c.hidden_undo.iter_mut()).chain(c.hidden_redo.iter_mut()));
        let last = self.last_record.iter_mut().flat_map(|r| {
            let (before, replaced) = (&mut r.before, r.replaced.iter_mut().map(|(_, doc)| doc));
            r.evicted
                .iter_mut()
                .map(|e| &mut e.state.doc)
                .chain(r.hidden_before.iter_mut().map(|s| &mut s.doc))
                .chain(r.redo_before.iter_mut().map(|s| &mut s.doc))
                .chain([before])
                .chain(replaced)
        });
        for doc in listed.chain(cleared).map(|s| &mut s.doc).chain(last) {
            if let Some(new) = replacement(doc) {
                *doc = new;
            }
        }
        self.changed();
    }

    /// [`History::replace_documents`] for a step whose own earlier state is meant to read differently from the
    /// document the step replaced: the states change, but [`History::rollback`] of the last record still gives back
    /// the replaced document and the states it dropped, exactly, and every state this changed has its own document
    /// again (by state id, so states that shared a document each get it back).
    pub fn replace_state_documents(&mut self, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
        let listed = self.undo.iter_mut().chain(&mut self.redo).chain(&mut self.held_undone);
        let cleared = self.cleared.iter_mut().flat_map(|c| c.undo.iter_mut().chain(&mut c.redo));
        let mut replaced = Vec::new();
        for state in listed.chain(cleared) {
            if let Some(new) = replacement(&state.doc) {
                replaced.push((state.id, std::mem::replace(&mut state.doc, new)));
            }
        }
        // Every state that took another document gets its own back with the rollback, those that shared one included.
        if let Some(held) = &mut self.last_record {
            held.replaced.extend(replaced);
        }
        self.changed();
    }

    /// After a non-linear [`History::record`] that moved later states after the state it replaced, adds a state for
    /// `current`, the document that record made, just before the current one. Undo of the step then lands on a
    /// document that reads as the current one, and the moved states stay as they were, earlier in the list. The state
    /// is named like the state the record replaced, as that one is in linear history, also when the record dropped
    /// that state for the state limit, so the list shows the step's name once. It counts against [`History::max_states`] like any state: the oldest
    /// states go for it, and a rollback puts them back. Returns whether it added the state: `false` (changing
    /// nothing) in linear history, when the record moved no state, when something else changed the list since the
    /// record, and when it already did. A [`History::rollback`] of the record takes the added state off again. Its
    /// id is a new one: the current state keeps its own.
    pub fn stand_in_for_current(&mut self, current: Arc<Document>) -> bool {
        // The name the record kept of the state it replaced: that state may be gone from the list by now (dropped for
        // the state limit), or a pinned source may stand where it was.
        let (label, mut evicted, mut merged_visibility_before) = match &mut self.last_record {
            Some(held) if held.moved > 0 && !held.stand_in => {
                held.stand_in = true;
                (held.before_label.clone(), std::mem::take(&mut held.evicted), std::mem::take(&mut held.merged_visibility_before))
            }
            _ => return false,
        };
        self.changed();
        if let Some(tiles) = &mut self.tiles {
            tiles.add(&current);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        // The state keeps what the step left on the current one, which now stands for no step of its own.
        self.undo.push_back(HistoryState {
            label,
            doc: current,
            layers: self.current_layers.clone(),
            visibility: std::mem::take(&mut self.current_visibility),
            color_samplers: self.current_color_samplers.take(),
            stroke_ends: self.current_stroke_ends,
            id,
        });
        self.evict_over_limit(&mut evicted, &mut merged_visibility_before);
        if let Some(held) = &mut self.last_record {
            held.evicted = evicted;
            held.merged_visibility_before = merged_visibility_before;
        }
        true
    }

    /// Approximate unique pixel bytes held by history (tiles not shared with `current`).
    pub fn unique_bytes(&self, current: &Document) -> usize {
        let mut seen = HashSet::new();
        tile_bytes(current, &mut seen);
        self.held_states().map(|s| tile_bytes(&s.doc, &mut seen)).sum()
    }

    /// Pixel bytes of `current` plus the tiles only history holds, embedded smart object contents
    /// included (what [`History::trim`] bounds by [`History::max_bytes`]).
    pub fn pixel_bytes(&self, current: &Document) -> usize {
        if let Some(tiles) = &self.tiles {
            return usize::try_from(tiles.bytes_with(current)).unwrap_or(usize::MAX);
        }
        let mut seen = HashSet::new();
        let own = tile_bytes(current, &mut seen);
        self.held_states().fold(own, |n, s| n.saturating_add(tile_bytes(&s.doc, &mut seen)))
    }

    /// Bytes of the tiles only `extra` documents hold (History panel snapshots, #4530): not
    /// `current`'s and not any state's. 0 without `extra`. The states are not walked then, nor
    /// while a byte budget keeps their tiles counted (this is asked after every recorded step).
    pub fn extra_bytes(&self, current: &Document, extra: &[&Document]) -> usize {
        if extra.is_empty() {
            return 0;
        }
        let mut seen = HashSet::new();
        tile_bytes(current, &mut seen);
        if let Some(tiles) = &self.tiles {
            return extra.iter().fold(0, |n, d| n.saturating_add(tiles.bytes_besides(d, &mut seen)));
        }
        for s in self.held_states() {
            tile_bytes(&s.doc, &mut seen);
        }
        extra.iter().fold(0, |n, d| n.saturating_add(tile_bytes(d, &mut seen)))
    }

    /// [`History::unique_bytes`] less the tiles `keep` documents also hold: what clearing the
    /// history frees while they stay (Edit › Purge › Histories keeps the snapshots).
    pub fn unique_bytes_besides(&self, current: &Document, keep: &[&Document]) -> usize {
        let mut seen = HashSet::new();
        tile_bytes(current, &mut seen);
        for d in keep {
            tile_bytes(d, &mut seen);
        }
        self.held_states().fold(0, |n, s| n.saturating_add(tile_bytes(&s.doc, &mut seen)))
    }

    /// Keep pixel memory within [`History::max_bytes`]: the current document's tiles plus the
    /// tiles only history holds (newest states first), both with embedded smart object contents.
    /// The oldest undo states that don't fit are dropped; the most recent one is always kept so
    /// the last step can be undone. The History Brush's source state ([`History::set_brush_source`])
    /// is never dropped: its unique tiles are counted first, and the newest states fill what
    /// remains. Applying a state limit above one also releases hidden limit-one states. Returns
    /// how many states were dropped.
    pub fn trim(&mut self, current: &Document) -> usize {
        self.trim_with(current, &[])
    }

    /// [`History::trim`] counting the tiles (and embedded smart object contents) only `pinned`
    /// documents hold (History panel snapshots, which outlive the states) against the budget too,
    /// so they can't take memory beyond it unseen (#4530). The byte budget keeps the most recent
    /// undo state.
    pub fn trim_with(&mut self, current: &Document, pinned: &[&Document]) -> usize {
        let dropped_hidden = if self.max_states > 1 { self.drop_limit_one_states() } else { 0 };
        let dropped = self.drop_over_budget(current, pinned) + dropped_hidden;
        if dropped > 0 {
            self.changed();
        }
        dropped
    }

    /// Applying a higher state limit releases limit-one history, even without a byte budget.
    fn drop_limit_one_states(&mut self) -> usize {
        let mut dropped = 0;
        for slot in [&mut self.hidden_undo, &mut self.hidden_redo] {
            dropped += usize::from(Self::take_counted_state(slot, &mut self.tiles).is_some());
        }
        if let Some(cleared) = &mut self.cleared {
            for slot in [&mut cleared.hidden_undo, &mut cleared.hidden_redo] {
                dropped += usize::from(Self::take_counted_state(slot, &mut self.tiles).is_some());
            }
        }
        if let Some(last) = &mut self.last_record {
            dropped += usize::from(last.hidden_before.take().is_some());
        }
        if self.held_hidden {
            dropped += usize::from(Self::take_counted_state(&mut self.held_undone, &mut self.tiles).is_some());
            self.held_hidden = false;
        }
        dropped
    }

    fn drop_over_budget(&mut self, current: &Document, pinned: &[&Document]) -> usize {
        let is_cleared = self.cleared.is_some();
        // While Clear History can be undone, the cleared states are what history holds: the
        // oldest of them go first, as the list's would. The source set before it stays pinned.
        let (undo, redo, hidden_undo, hidden_redo, brush_source) = match &mut self.cleared {
            Some(c) => (&mut c.undo, &c.redo, &c.hidden_undo, &c.hidden_redo, c.brush_source),
            None => (&mut self.undo, &self.redo, &self.hidden_undo, &self.hidden_redo, self.brush_source),
        };
        if self.max_bytes == 0 || undo.len() <= 1 {
            return 0;
        }
        // An upper bound of what only `pinned` holds (some of it may be in states too): if the
        // states fit beside it, they fit.
        let pinned_bytes = if pinned.is_empty() {
            0
        } else {
            let mut seen = HashSet::new();
            tile_bytes(current, &mut seen);
            pinned.iter().fold(0usize, |n, d| n.saturating_add(tile_bytes(d, &mut seen)))
        };
        let retained = || redo.iter().rev().chain(&self.held_undone).chain(hidden_undo).chain(hidden_redo);
        // The discarded redo branch a rollback may still need (`LastRecord::redo_before`) is outside
        // the budget, as the states in `LastRecord::evicted` are: it must not decide which undo states go.
        let tiles = self.tiles.get_or_insert_with(|| {
            let mut tiles = tiles::Tiles::default();
            for state in undo.iter().chain(retained()) {
                tiles.add(&state.doc);
            }
            tiles
        });
        if tiles.fits(current, self.max_bytes.saturating_sub(pinned_bytes)) {
            return 0;
        }
        let mut seen = HashSet::new();
        let mut total = tile_bytes(current, &mut seen);
        for d in pinned {
            total = total.saturating_add(tile_bytes(d, &mut seen));
        }
        for s in retained() {
            total = total.saturating_add(tile_bytes(&s.doc, &mut seen));
        }
        // The History Brush's source is kept whatever its age, so its own tiles come first; the
        // newest states then fill what remains of the budget (the most recent one always).
        let source = brush_source.and_then(|id| undo.iter().position(|s| s.id == id));
        if let Some(state) = source.and_then(|i| undo.get(i)) {
            total = total.saturating_add(tile_bytes(&state.doc, &mut seen));
        }
        let mut keep = 0;
        for (i, s) in undo.iter().enumerate().rev() {
            if Some(i) == source {
                continue;
            }
            total = total.saturating_add(tile_bytes(&s.doc, &mut seen));
            if total > self.max_bytes && (keep >= 1 || source == Some(undo.len() - 1)) {
                break;
            }
            keep += 1;
        }
        let mut kept: VecDeque<HistoryState> = VecDeque::with_capacity(keep + 1);
        let mut dropped = 0;
        for (i, state) in std::mem::take(undo).into_iter().enumerate().rev() {
            if Some(i) == source || kept.len() < keep + usize::from(source.is_some_and(|j| j > i)) {
                kept.push_front(state);
            } else {
                if source.is_some_and(|s| s < i) && !state.visibility.is_empty() {
                    match kept.front_mut() {
                        Some(next) => {
                            if let Some(held) = &mut self.last_record
                                && !held.merged_visibility_before.iter().any(|(id, _)| *id == next.id)
                            {
                                held.merged_visibility_before.push((next.id, next.visibility.clone()));
                            }
                            merge_ids(&mut next.visibility, &state.visibility);
                        }
                        None if !is_cleared => merge_ids(&mut self.current_visibility, &state.visibility),
                        None => {}
                    }
                }
                tiles.remove(&state.doc);
                dropped += 1;
                // Held for a rollback of the step that pushed them out. Taking them off from the
                // highest index down keeps each index valid, so a rollback can insert them back.
                let after_source = source.is_some_and(|source| source < i);
                let following = if after_source { kept.front_mut() } else { None };
                if after_source && following.is_none() && !is_cleared {
                    self.current_color_samplers = combine_sampler_changes(state.color_samplers.clone(), self.current_color_samplers.take());
                }
                let evicted = EvictedState::new(i, state, following);
                if let Some(held) = &mut self.last_record {
                    held.evicted.push(evicted);
                }
            }
        }
        *undo = kept;
        dropped
    }
}

/// Add the ids of `from` that `into` lacks.
fn merge_ids(into: &mut Vec<LayerId>, from: &[LayerId]) {
    for id in from {
        if !into.contains(id) {
            into.push(*id);
        }
    }
}

/// Bytes of the pixel tiles of `doc` (layers, masks, fill caches, smart filter masks, alpha channels, selection) and the
/// embedded contents of its smart objects not already in `seen`.
fn tile_bytes(doc: &Document, seen: &mut HashSet<usize>) -> usize {
    let mut n = 0usize;
    tiles::blocks(doc, |ptr, len| {
        if seen.insert(ptr) {
            n = n.saturating_add(len);
        }
    });
    n
}

#[cfg(test)]
mod history_limit_one_tests;
#[cfg(test)]
mod history_states_limit_tests;
#[cfg(test)]
mod tests;
