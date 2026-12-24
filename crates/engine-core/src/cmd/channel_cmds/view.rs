use super::planes::color_count;
use super::{ColorMode, DocState, Document, Serialize, Session};

// ---------------------------------------------------------------------------------------------
// View state

/// What pixel commands edit (Channels panel click / ⌘2…⌘9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase", tag = "kind", content = "index")]
pub enum ChannelTarget {
    /// The layers (all colour channels). In Quick Mask mode this edits the Quick Mask.
    #[default]
    Composite,
    /// One colour channel of the active layer (index into the pixel format's colour channels).
    Color(usize),
    /// An alpha or spot channel (index into [`Document::channels`]).
    Alpha(usize),
    /// The active layer's layer mask.
    LayerMask,
    /// The active layer's vector mask.
    VectorMask,
}

/// Per-document Channels panel state: the target and the eye toggles. Not part of history.
#[derive(Clone, Debug, Default, PartialEq, Serialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub target: ChannelTarget,
    /// Selected native colour components; empty retains the legacy single target.
    pub selected_colors: Vec<usize>,
    /// Hidden colour channels (missing entries are visible).
    pub color_hidden: Vec<bool>,
    /// Visible alpha channels (missing entries are hidden).
    pub alpha_visible: Vec<bool>,
    pub quick_mask_hidden: bool,
    /// Every ink of a Multichannel document is targeted together, as every colour channel is while
    /// the composite is targeted in RGB (#19850). `target` is then the first ink, and pixel commands
    /// run on each ink plate in turn (`ink_fan_out`). Targeting a row clears it.
    pub all_inks: bool,
    /// The ink channel targeted when a Multichannel document entered Quick Mask, targeted
    /// again on exit (#19853).
    #[serde(skip)]
    pub before_quick_mask: Option<ChannelTarget>,
    /// `all_inks` as it was when Quick Mask was entered, so leaving it gives every ink back (#19850).
    #[serde(skip)]
    pub all_inks_before_quick_mask: bool,
    /// ⌥-click view of the active layer's mask (#196); see [`crate::mask_view_cmds`].
    pub layer_mask: Option<crate::mask_view_cmds::LayerMaskView>,
    /// The adjustment layer whose own icon, not its mask, is the Layers panel's target (the
    /// document tab reads "RGB"): targeting the composite sets it, targeting a mask clears it.
    /// Painting and filling still edit the mask (#4298); only Define Brush Preset and Define
    /// Pattern read it (#18822).
    pub adjustment_icon: Option<photocraft_doc::LayerId>,
    /// The document's saved and spot channels when the view was last fitted to it, which the indices above count
    /// ([`Self::follow`]). An ink in `before_quick_mask` that is not among them comes last.
    #[serde(skip)]
    pub channels: Vec<photocraft_doc::ChannelId>,
}

impl ChannelView {
    /// The refusal for a command that reads one channel from the Channels target while every ink
    /// of a Multichannel document is targeted (#19850): the target is then all of the inks, and
    /// the command has no defined result for them, so it names no channel rather than picking the
    /// first ink. Naming a channel in the call still works.
    pub(crate) fn refuse_all_inks(&self, cmd: &str) -> Result<(), super::EngineError> {
        if self.all_inks {
            return Err(super::EngineError::BadParams { cmd: cmd.into(), msg: "every ink is targeted; target one channel (or name it) first".into() });
        }
        Ok(())
    }

    /// Regular alpha channels share the layer-mask swatches; spot channels keep the pixel pair.
    pub fn targets_alpha_swatches(&self, doc: &Document) -> bool {
        matches!(self.target, ChannelTarget::Alpha(i) if doc.channels.get(i).is_some_and(|channel| channel.spot.is_none()))
    }

    pub fn color_selection(&self, count: usize) -> Option<crate::color_channels::ColorChannels> {
        crate::color_channels::from_view(self, count)
    }
    pub fn color_visible(&self, k: usize) -> bool {
        !self.color_hidden.get(k).copied().unwrap_or(false)
    }
    pub fn alpha_shown(&self, i: usize) -> bool {
        self.alpha_visible.get(i).copied().unwrap_or(false)
    }
    pub fn set_color_visible(&mut self, k: usize, v: bool) {
        if self.color_hidden.len() <= k {
            self.color_hidden.resize(k + 1, false);
        }
        self.color_hidden[k] = !v;
    }
    pub fn set_alpha_visible(&mut self, i: usize, v: bool) {
        if self.alpha_visible.len() <= i {
            self.alpha_visible.resize(i + 1, false);
        }
        self.alpha_visible[i] = v;
    }
    /// Number of visible colour channels out of `colors`.
    pub fn visible_colors(&self, colors: usize) -> usize {
        (0..colors).filter(|k| self.color_visible(*k)).count()
    }
    /// True when the canvas shows just the normal composite (nothing extra to draw).
    pub fn is_plain(&self, doc: &Document) -> bool {
        let colors = color_count(doc);
        self.visible_colors(colors) == colors
            && !(0..doc.channels.len()).any(|i| self.alpha_shown(i))
            && (doc.quick_mask.is_none() || self.quick_mask_hidden)
            && self.shown_layer_mask(doc).is_none()
    }
    /// Fits the view to `doc`, the document after a change or in another of its states: the eyes and the targets go with
    /// their own channels, wherever those are now (#27562). A target that is gone leaves the composite with every colour
    /// channel shown.
    fn follow(&mut self, doc: &Document) {
        let were = std::mem::replace(&mut self.channels, doc.channel_ids());
        // The same channels, or more after them: every index still holds.
        if were.len() <= self.channels.len() && were.iter().zip(&self.channels).all(|(was, now)| was.is(now)) {
            return;
        }
        let place = |i: usize| were.get(i).and_then(|was| self.channels.iter().position(|now| now.is(was)));
        let mut visible = vec![false; self.channels.len()];
        for i in (0..were.len()).filter(|i| self.alpha_shown(*i)).filter_map(place) {
            visible[i] = true;
        }
        let moved = |target: ChannelTarget| match target {
            ChannelTarget::Alpha(i) => place(i).map(ChannelTarget::Alpha),
            other => Some(other),
        };
        let (target, saved) = (moved(self.target), self.before_quick_mask.and_then(moved));
        // A mode change takes the inks away, and Undo brings them back: the saved one stays known.
        if let (Some(ChannelTarget::Alpha(i)), None) = (self.before_quick_mask, saved)
            && let Some(ink) = were.get(i)
        {
            self.before_quick_mask = Some(ChannelTarget::Alpha(self.channels.len()));
            self.channels.push(ink.clone());
        } else {
            self.before_quick_mask = saved;
        }
        self.alpha_visible = visible;
        self.target = target.unwrap_or_else(|| {
            self.color_hidden.clear();
            ChannelTarget::Composite
        });
    }
    /// The layer mask shown on the canvas (#196) and how, if its layer still has a mask.
    pub fn shown_layer_mask<'a>(&self, doc: &'a Document) -> Option<(&'a photocraft_doc::LayerMask, crate::mask_view_cmds::MaskViewMode)> {
        let v = self.layer_mask?;
        Some((crate::mask_view_cmds::viewed_mask(doc.layer(v.layer)?, v.filter)?, v.mode))
    }
}

pub use crate::state::QuickMaskOptions;

/// Keep the view valid after the document changed (undo, deleted channels, mode changes).
pub(crate) fn fix_view(st: &mut DocState) {
    let doc = st.doc.clone();
    st.channel_view.follow(&doc);
    let n = st.doc.channels.len();
    let colors = color_count(&st.doc);
    let quick = st.doc.quick_mask.is_some();
    let active = st.active_layer.and_then(|id| st.doc.layer(id));
    let missing_layer_mask = active.is_none_or(|l| l.mask.is_none());
    let missing_vector_mask = active.is_none_or(|l| l.vector_mask.is_none());
    let multichannel = st.doc.mode == ColorMode::Multichannel;
    let st_inks: Vec<bool> = st.doc.channels.iter().map(|c| c.spot.is_some()).collect();
    {
        let v = &mut st.channel_view;
        v.alpha_visible.truncate(n);
        if v.all_inks && !(multichannel && matches!(v.target, ChannelTarget::Alpha(i) if st_inks.get(i).copied().unwrap_or(false))) {
            v.all_inks = false;
        }
        v.color_hidden.truncate(colors);
        v.selected_colors.retain(|k| *k < colors);
        if !quick || v.before_quick_mask.is_none() {
            v.all_inks_before_quick_mask = false;
        }
        if !quick {
            v.before_quick_mask = None;
        }
        match v.target {
            ChannelTarget::Alpha(i) if i >= n => v.target = ChannelTarget::Composite,
            ChannelTarget::Color(k) if k >= colors || colors < 2 => v.target = ChannelTarget::Composite,
            ChannelTarget::LayerMask if missing_layer_mask => {
                v.target = ChannelTarget::Composite;
            }
            ChannelTarget::VectorMask if missing_vector_mask => {
                v.target = ChannelTarget::Composite;
            }
            _ => {}
        }
        if v.color_selection(colors).is_some_and(|selected| selected.len() == colors) {
            v.target = ChannelTarget::Composite;
        }
        if !matches!(v.target, ChannelTarget::Color(_)) {
            v.selected_colors.clear();
        }
    }
    crate::mask_view_cmds::fix(st);
    // An alpha/spot eye, Quick Mask, or the active layer's mask can be the only thing on the
    // canvas (so R, G and B can all be off). Otherwise the colour channels come back.
    let active = st.active_layer;
    let shown = {
        let doc = &st.doc;
        let v = &st.channel_view;
        (0..n).any(|i| v.alpha_shown(i)) || (quick && !v.quick_mask_hidden) || active.is_some_and(|id| doc.layer(id).is_some_and(|l| l.mask.is_some()))
    };
    if st.channel_view.visible_colors(colors) == 0 && !shown {
        st.channel_view.color_hidden.clear();
    }
}

/// Bump the revision for a view-only change without dirtying a clean document. The channels
/// shown change the picture, so the whole canvas is drawn again.
pub(super) fn touch(st: &mut DocState) {
    st.bump_view_revision(!st.is_dirty());
    st.last_damage = None;
    st.record_damage();
}

// ---------------------------------------------------------------------------------------------
// Channel names and formats

/// The mode used to label channel rows. Indexed documents expose one palette index
/// channel even though their editable pixel surfaces are stored as RGB.
pub fn display_mode(doc: &Document) -> ColorMode {
    if doc.mode == ColorMode::Indexed { ColorMode::Indexed } else { doc.pixel_format().mode }
}

/// Colour channel names of a document mode (the rows under the composite).
pub fn color_names(mode: ColorMode) -> &'static [&'static str] {
    match mode {
        ColorMode::Cmyk => &["Cyan", "Magenta", "Yellow", "Black"],
        ColorMode::Lab => &["Lightness", "a", "b"],
        ColorMode::Grayscale => &["Gray"],
        ColorMode::Indexed => &["Index"],
        _ => &["Red", "Green", "Blue"],
    }
}

/// Name of the composite row.
pub fn composite_name(mode: ColorMode) -> &'static str {
    match mode {
        ColorMode::Cmyk => "CMYK",
        ColorMode::Lab => "Lab",
        ColorMode::Grayscale => "Gray",
        ColorMode::Indexed => "Index",
        _ => "RGB",
    }
}

// ---------------------------------------------------------------------------------------------
// Undo of a step that targets the channel it creates

/// Before New Channel or Calculations (Result: New Channel), which target the channel they make:
/// the history state the step starts from and the channel view then.
pub(crate) fn view_before_step(s: &Session) -> Option<(u64, ChannelView)> {
    let st = s.active()?;
    Some((st.history.row_id(st.history.past_len())?, st.channel_view.clone()))
}

/// After that step: undoing it (leaving the state it made for the one it started from) brings
/// `before`'s view back (#14683). Kept for the step, so undo after redo brings it back again. The
/// views of steps history no longer holds are dropped. Redo leaves the view alone; for a step that
/// has set its final view by now, use [`keep_view_for_undo_and_redo`].
pub(crate) fn keep_view_for_undo(s: &mut Session, before: Option<(u64, ChannelView)>) {
    keep_view(s, before, None);
}

/// The change a step made to the channel view, which redo makes again to the view the user has
/// then, so a target or eye set after the undo stays (#20748). To stay with their channels they need
/// no change here ([`ChannelView::follow`]).
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub(crate) enum RedoView {
    /// New Spot Channel: the channel it made is shown.
    Show(photocraft_doc::ChannelId),
    /// Enter Quick Mask in Multichannel: a targeted ink is saved and the Quick Mask targeted.
    EnterQuickMask,
    /// Exit Quick Mask in Multichannel: the saved ink is targeted again.
    ExitQuickMask,
    /// A step that sets the whole view after its edit (Image › Mode › Multichannel): redo brings
    /// that view back.
    Whole(Box<ChannelView>),
    /// Steps that share one history row (the same `coalesce` key): redo makes each change in turn.
    Sequence(Vec<RedoView>),
}

impl RedoView {
    fn apply(&self, v: &mut ChannelView, doc: &Document) {
        v.follow(doc);
        match *self {
            Self::Show(ref made) => {
                if let Some(i) = v.channels.iter().position(|channel| channel.is(made)) {
                    v.set_alpha_visible(i, true);
                }
            }
            Self::EnterQuickMask => {
                let ink = doc.mode == ColorMode::Multichannel && matches!(v.target, ChannelTarget::Alpha(_));
                v.before_quick_mask = ink.then_some(v.target);
                v.all_inks_before_quick_mask = ink && v.all_inks;
                v.all_inks = false;
                v.target = ChannelTarget::Composite;
                v.quick_mask_hidden = false;
            }
            Self::ExitQuickMask => {
                let ink = v.before_quick_mask.take();
                let every_ink = std::mem::take(&mut v.all_inks_before_quick_mask);
                if let Some(ink) = ink
                    && v.target == ChannelTarget::Composite
                    && doc.mode == ColorMode::Multichannel
                    && matches!(ink, ChannelTarget::Alpha(i) if i < doc.channels.len())
                {
                    v.target = ink;
                    v.all_inks = every_ink;
                }
            }
            Self::Whole(ref view) => v.clone_from(view),
            Self::Sequence(ref steps) => steps.iter().for_each(|step| step.apply(v, doc)),
        }
    }

    /// This change, then `next`, as one change.
    fn then(self, next: Self) -> Self {
        let mut steps = match self {
            Self::Sequence(steps) => steps,
            one => vec![one],
        };
        match next {
            Self::Sequence(more) => steps.extend(more),
            one => steps.push(one),
        }
        Self::Sequence(steps)
    }
}

/// Like [`keep_view_for_undo`], and redoing the step makes `redo`'s change to the view again.
pub(crate) fn keep_view_for_undo_and_redo(s: &mut Session, before: Option<(u64, ChannelView)>, redo: RedoView) {
    keep_view(s, before, Some(redo));
}

fn keep_view(s: &mut Session, before: Option<(u64, ChannelView)>, redo: Option<RedoView>) {
    let (Some(st), Some((mut from, view))) = (s.active_mut(), before) else { return };
    let past = st.history.past_len();
    let Some(to) = st.history.row_id(past) else { return };
    // A step that coalesced into the row before it (`from` is that row) leaves the view the row
    // started from to undo, and redo makes both changes.
    if from == to {
        if let Some(kept) = st.undo_channel_views.iter_mut().find(|(_, kept_to, ..)| *kept_to == to) {
            kept.3 = match (kept.3.take(), redo) {
                (Some(first), Some(next)) => Some(first.then(next)),
                (first, next) => first.or(next),
            };
            return;
        }
        // The steps it joined kept no view: undo leaves their row for the one before it.
        let Some(start) = past.checked_sub(1).and_then(|row| st.history.row_id(row)) else { return };
        from = start;
    }
    let history = &st.history;
    // While an action plays that makes one state, its steps that fell off the list stay for that.
    let acting = history.captured_visibility().is_some();
    st.undo_channel_views.retain(|(_, kept_to, ..)| *kept_to != to && (acting || history.row_of(*kept_to).is_some()));
    st.undo_channel_views.push((from, to, view, redo));
}

/// Undo just left the state `left` for the current one: when that undid a step with a kept view,
/// target and show the channels it did. The current state need not be the one the step started from:
/// Allow Non-Linear History adds a step after the later states, and states can leave the list.
pub(crate) fn restore_view_after_undo(st: &mut DocState, left: Option<u64>) {
    let Some(left) = left else { return };
    let Some((_, _, view, _)) = st.undo_channel_views.iter().find(|(_, to, ..)| *to == left) else { return };
    st.channel_view = view.clone();
    fix_view(st);
}

/// Redo just left the state `left`, any state, for the current one: when that redid a step that kept its change
/// to the view, make that change again to the current view, and the rest of the view stays. Call
/// before the view is checked against the redone document.
pub(crate) fn restore_view_after_redo(st: &mut DocState, left: Option<u64>) {
    let Some(id) = st.history.row_id(st.history.past_len()).filter(|id| Some(*id) != left) else { return };
    let Some(redo) = st.undo_channel_views.iter().find(|(_, to, ..)| *to == id).and_then(|(.., redo)| redo.clone()) else { return };
    let doc = st.doc.clone();
    redo.apply(&mut st.channel_view, &doc);
}

/// The states `gone` leave the history (a deleted one, or an action's steps for its one state), so the step from `from` to
/// `to` stands for theirs too: Undo of it brings back the view of the first of them that kept one, and redo makes all their
/// changes. With Allow Non-Linear History some can be steps to other states: those before the last that started from a state
/// that stays.
pub(crate) fn join_views(st: &mut DocState, gone: impl Fn(u64) -> bool, (from, to): (Option<u64>, Option<u64>)) {
    let (mut joined, kept): (Vec<_>, Vec<_>) =
        std::mem::take(&mut st.undo_channel_views).into_iter().partition(|(_, made, ..)| Some(*made) == to || gone(*made));
    st.undo_channel_views = kept;
    // A later state has a higher id.
    joined.sort_by_key(|(_, made, ..)| *made);
    let first = joined.iter().rposition(|(began, ..)| !gone(*began)).unwrap_or(0);
    let mut steps = joined.into_iter().skip(first);
    let (Some(from), Some(to), Some((.., view, redo))) = (from, to, steps.next()) else { return };
    let redo = redo.into_iter().chain(steps.filter_map(|(.., redo)| redo)).reduce(RedoView::then);
    st.undo_channel_views.push((from, to, view, redo));
}
