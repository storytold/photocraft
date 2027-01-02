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
    /// Alpha channels whose eye was clicked (`channel.setVisible`); missing entries were not. An
    /// opened document's alpha eyes start off without anyone having switched them off, so an eye
    /// off reads as the user's only once its entry is set. Entries follow their channels.
    pub alpha_eye_set: Vec<bool>,
    /// Alpha channels whose eye the user switched off (Channel Visibility) since the last Undo. Redo
    /// of Delete Channel leaves such a lone ink hidden instead of switching it on again; an eye
    /// that is off for another reason (a row click) does not count.
    #[serde(skip)]
    pub alpha_hidden_by_user: Vec<bool>,
    pub quick_mask_hidden: bool,
    /// Quick Mask is on, but its row is not the active one: [`ChannelTarget::Composite`] means the layers, as it does
    /// outside Quick Mask. The Delete key leaves this behind when it deletes a layer in Quick Mask (#28363).
    pub quick_mask_inactive: bool,
    /// Every ink of a Multichannel document is targeted together, as every colour channel is while
    /// the composite is targeted in RGB (#19850). `target` is then the first ink, and pixel commands
    /// run on each ink plate in turn (`ink_fan_out`). Targeting a row clears it.
    pub all_inks: bool,
    /// The alpha channel targeted together with the colour channels `target` names (#28560). Read it
    /// through [`joint_alpha`]: it applies only while the Background is the active layer.
    pub joint_alpha: Option<usize>,
    /// The ink channel targeted when a Multichannel document entered Quick Mask, targeted
    /// again on exit (#19853).
    #[serde(skip)]
    pub before_quick_mask: Option<ChannelTarget>,
    /// `all_inks` as it was when Quick Mask was entered, so leaving it gives every ink back (#19850).
    #[serde(skip)]
    pub all_inks_before_quick_mask: bool,
    /// Targeting an alpha channel turned the Quick Mask eye off (#28367): it comes back on when that
    /// channel stops being the target. An eye turned off by hand stays off.
    #[serde(skip)]
    pub quick_mask_hidden_by_alpha: bool,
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
    /// The Quick Mask is what pixel commands edit: it is on and its row is the active one.
    pub fn quick_mask_targeted(&self, doc: &Document) -> bool {
        self.target == ChannelTarget::Composite && self.quick_mask_takes_composite(doc)
    }

    /// [`ChannelTarget::Composite`] means the Quick Mask here, not the layers.
    pub fn quick_mask_takes_composite(&self, doc: &Document) -> bool {
        doc.quick_mask.is_some() && !self.quick_mask_inactive
    }

    /// The colour channels become active with their eyes on, and the Quick Mask row inactive with its eye off. As
    /// targeting the composite does, a layer mask shown on the canvas ends: it would otherwise take the edits.
    fn activate_colors_in_quick_mask(&mut self) {
        self.target = ChannelTarget::Composite;
        self.layer_mask = None;
        self.selected_colors.clear();
        self.color_hidden.clear();
        self.quick_mask_inactive = true;
        self.quick_mask_hidden = true;
    }

    /// The Quick Mask row becomes the active one again, and shows again if a deletion had put it away.
    pub(super) fn activate_quick_mask(&mut self) {
        if std::mem::take(&mut self.quick_mask_inactive) {
            self.quick_mask_hidden = false;
        }
    }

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

    /// Every ink targeted, and there are at least two of them. `all_inks` alone is set for a
    /// lone ink too (the conversion of a Grayscale document, the composite of one ink with alpha
    /// channels), and one ink is a single target (#28469); alpha channels don't count.
    pub fn several_inks(&self, doc: &Document) -> bool {
        self.all_inks && doc.channels.iter().filter(|c| c.spot.is_some()).count() > 1
    }

    /// One alpha channel, spot channel or ink shares the layer-mask swatches (#28469). Every ink
    /// together, when there are several, has a pair of its own ([`crate::ToolState::several_channels`]).
    pub fn targets_alpha_swatches(&self, doc: &Document) -> bool {
        !self.several_inks(doc) && matches!(self.target, ChannelTarget::Alpha(i) if i < doc.channels.len())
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
    pub fn alpha_eye_was_set(&self, i: usize) -> bool {
        self.alpha_eye_set.get(i).copied().unwrap_or(false)
    }
    /// The user clicked alpha channel `i`'s eye.
    pub(crate) fn mark_alpha_eye_set(&mut self, i: usize) {
        if self.alpha_eye_set.len() <= i {
            self.alpha_eye_set.resize(i + 1, false);
        }
        self.alpha_eye_set[i] = true;
    }
    /// Alpha channel `i`'s eye was set by a command, not the user: forget the clicks on it.
    pub(crate) fn forget_eye_clicks(&mut self, i: usize) {
        if let Some(clicked) = self.alpha_eye_set.get_mut(i) {
            *clicked = false;
        }
        self.trim_eye_clicks();
        self.alpha_hidden_by_user.clear();
    }
    /// Drops the entries at the end that read as missing ones do, so views that mean the same are equal.
    fn trim_eye_clicks(&mut self) {
        let used = self.alpha_eye_set.iter().rposition(|clicked| *clicked).map_or(0, |last| last + 1);
        self.alpha_eye_set.truncate(used);
    }
    /// The user switched alpha channel `i`'s eye on or off: an eye switched off stays so through the
    /// redo of a Delete Channel (see [`Self::alpha_hidden_by_user`]).
    pub(crate) fn set_alpha_visible_by_user(&mut self, i: usize, v: bool) {
        self.set_alpha_visible(i, v);
        if self.alpha_hidden_by_user.len() <= i {
            self.alpha_hidden_by_user.resize(i + 1, false);
        }
        self.alpha_hidden_by_user[i] = !v;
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
        // The flags of the channels that are still there, at their new places.
        let carry = |flags: &[bool]| {
            let mut carried = vec![false; self.channels.len()];
            for i in (0..were.len()).filter(|i| flags.get(*i).copied().unwrap_or(false)).filter_map(place) {
                carried[i] = true;
            }
            carried
        };
        let visible = carry(&self.alpha_visible);
        let mut eye_set = carry(&self.alpha_eye_set);
        let mut hidden_by_user = carry(&self.alpha_hidden_by_user);
        eye_set.truncate(eye_set.iter().rposition(|set| *set).map_or(0, |last| last + 1));
        hidden_by_user.truncate(hidden_by_user.iter().rposition(|hidden| *hidden).map_or(0, |last| last + 1));
        let joint = self.joint_alpha.and_then(place);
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
        if target.is_none() {
            self.leave_alpha_target();
        }
        self.alpha_visible = visible;
        self.alpha_eye_set = eye_set;
        self.alpha_hidden_by_user = hidden_by_user;
        self.joint_alpha = joint;
        self.target = target.unwrap_or_else(|| {
            self.color_hidden.clear();
            ChannelTarget::Composite
        });
    }
    /// Target alpha channel `i` of `n` in a document with `colors` colour channels and show it alone, as a click on
    /// its row does.
    pub(super) fn target_alpha_alone(&mut self, i: usize, n: usize, colors: usize) {
        self.target = ChannelTarget::Alpha(i);
        self.all_inks = false;
        self.selected_colors.clear();
        self.adjustment_icon = None;
        self.color_hidden = vec![true; colors];
        self.alpha_visible = (0..n).map(|c| c == i).collect();
    }
    /// For Multichannel to Grayscale, where the first ink becomes the picture: with every ink targeted,
    /// the target is that plate, whichever ink stood for them.
    pub(crate) fn target_picture_plate(&mut self) {
        if std::mem::take(&mut self.all_inks) {
            self.target = ChannelTarget::Alpha(0);
        }
    }
    /// `mask`, a mask of a layer just made in `doc`, takes the target over: from a single channel, every colour channel
    /// shows, and an alpha channel that hid them all goes off the canvas (#28270). From another target, as a redo can
    /// find it, the eyes stay. A spot channel stays the target and keeps its eye, as the step itself leaves it.
    fn target_new_mask(&mut self, mask: ChannelTarget, doc: &Document) {
        if matches!(self.target, ChannelTarget::Alpha(i) if doc.channels.get(i).is_some_and(|c| c.spot.is_some())) {
            return;
        }
        let colors = color_count(doc);
        self.leave_alpha_target();
        if let ChannelTarget::Alpha(i) = self.target
            && self.visible_colors(colors) == 0
        {
            self.set_alpha_visible(i, false);
        }
        if matches!(self.target, ChannelTarget::Color(_) | ChannelTarget::Alpha(_)) {
            self.color_hidden.clear();
        }
        self.target = mask;
        self.joint_alpha = None;
        self.selected_colors.clear();
        self.adjustment_icon = None;
    }
    /// The targeted alpha channel is about to stop being the target: the Quick Mask eye it turned
    /// off comes back on (#28367).
    pub(super) fn leave_alpha_target(&mut self) {
        let hidden = std::mem::take(&mut self.quick_mask_hidden_by_alpha);
        if hidden && matches!(self.target, ChannelTarget::Alpha(_)) {
            self.quick_mask_hidden = false;
        }
    }
    /// An alpha channel that [`hides_quick_mask`] is about to become the target: the Quick Mask eye goes off with it.
    pub(super) fn hide_quick_mask_for_alpha(&mut self) {
        if !self.quick_mask_hidden {
            self.quick_mask_hidden = true;
            self.quick_mask_hidden_by_alpha = true;
        }
    }
    /// Delete Channel removed alpha channel `i`, which this view counts (`self.channels`), leaving `doc`: the other channels
    /// keep their eyes and indices ([`Self::follow`]). A deleted target leaves the composite with every colour channel
    /// shown, or, in a Multichannel document, which has no composite, a channel that is left in `doc`, the document after
    /// the deletion ([`channel_after_delete`]), shown if the deleted one was (#28413).
    pub(crate) fn remove_alpha(&mut self, i: usize, doc: &Document) {
        let shown = self.alpha_shown(i);
        let next = channel_after_delete(doc, i);
        let target_gone = self.target == ChannelTarget::Alpha(i);
        let saved_gone = self.before_quick_mask == Some(ChannelTarget::Alpha(i));
        // In Quick Mask the composite is the Quick Mask, which stays the target.
        let retarget = next.filter(|_| target_gone && doc.quick_mask.is_none());
        if target_gone {
            self.leave_alpha_target();
        }
        // Neither is among the channels that are left: they are put where they belong below.
        if retarget.is_some() {
            self.target = ChannelTarget::Composite;
        }
        if saved_gone {
            self.before_quick_mask = None;
        }
        self.follow(doc);
        if let Some(n) = next
            && shown
            && (target_gone || saved_gone)
        {
            self.set_alpha_visible(n, true);
        }
        if doc.mode == ColorMode::Multichannel && doc.channels.iter().filter(|c| c.spot.is_some()).count() <= 1 {
            // One ink is a single target, not every ink of several; alpha channels don't count.
            self.all_inks = false;
            self.all_inks_before_quick_mask = false;
        }
        if let Some(n) = retarget {
            self.target = ChannelTarget::Alpha(n);
        }
        if saved_gone {
            self.before_quick_mask = next.map(ChannelTarget::Alpha);
        }
    }
    /// Delete Channel left `doc` with one ink: that ink is the picture now, so its eye comes on
    /// (#28410); the canvas could not tell it from an ink hidden in Quick Mask otherwise. A redo
    /// (`redo`) leaves it off when the user switched it off since the undo.
    pub(crate) fn show_lone_ink(&mut self, doc: &Document, redo: bool) {
        if !is_lone_ink(doc) || (redo && self.alpha_hidden_by_user.first().copied().unwrap_or(false)) {
            return;
        }
        self.set_alpha_visible(0, true);
        self.alpha_hidden_by_user.clear();
    }
    /// The document's colour mode changed, from one with `before` colour channels to one with
    /// `after`: the new channels are not the old ones, so no index carries over (#29067). A targeted
    /// colour channel becomes the composite and every colour channel is shown. An alpha channel or a
    /// mask stays the target, and one shown without any colour channel stays shown that way.
    pub(crate) fn change_mode(&mut self, before: usize, after: usize) {
        let color = matches!(self.target, ChannelTarget::Color(_));
        let hidden = !color && self.visible_colors(before) == 0;
        if color {
            self.target = ChannelTarget::Composite;
        }
        self.selected_colors.clear();
        self.joint_alpha = None;
        self.color_hidden = if hidden { vec![true; after] } else { Vec::new() };
    }
    /// The layer mask shown on the canvas (#196) and how, if its layer still has a mask.
    pub fn shown_layer_mask<'a>(&self, doc: &'a Document) -> Option<(&'a photocraft_doc::LayerMask, crate::mask_view_cmds::MaskViewMode)> {
        let v = self.layer_mask?;
        Some((crate::mask_view_cmds::viewed_mask(doc.layer(v.layer)?, v.filter)?, v.mode))
    }
}

/// Whether targeting `t` turns the Quick Mask eye off: in Quick Mask an alpha channel is shown alone. A spot channel
/// and a Multichannel document keep the eye as it is: neither was measured (#28367).
pub(super) fn hides_quick_mask(doc: &Document, t: ChannelTarget) -> bool {
    doc.quick_mask.is_some()
        && doc.mode != ColorMode::Multichannel
        && matches!(t, ChannelTarget::Alpha(i) if doc.channels.get(i).is_some_and(|c| c.spot.is_none()))
}

/// The channel targeted after the targeted channel `i` was deleted from a Multichannel document,
/// leaving `doc`: the ink that took its place, or the last ink, or with no ink left another
/// channel. `None` in the other modes, which go back to their composite, and with nothing left.
fn channel_after_delete(doc: &Document, i: usize) -> Option<usize> {
    if doc.mode != ColorMode::Multichannel {
        return None;
    }
    let inks = || (0..doc.channels.len()).filter(|c| doc.channels[*c].spot.is_some());
    inks().find(|c| *c >= i).or_else(|| inks().next_back()).or_else(|| doc.channels.len().checked_sub(1).map(|last| i.min(last)))
}

pub use crate::state::QuickMaskOptions;

/// Whether `doc` is a Multichannel document whose only channel is an ink.
pub(crate) fn is_lone_ink(doc: &Document) -> bool {
    doc.mode == ColorMode::Multichannel && matches!(doc.channels.as_slice(), [ink] if ink.spot.is_some())
}

/// Whether alpha channel `i` can be targeted together with colour channels: only while the Background is
/// the active layer, in the RGB and Lab documents this was measured in (#28560).
pub(super) fn can_join_colors(st: &DocState, i: usize) -> bool {
    matches!(st.doc.mode, ColorMode::Rgb | ColorMode::Lab)
        && st.doc.quick_mask.is_none()
        && st.active_layer.is_some_and(|id| st.doc.is_background(id))
        && st.doc.channels.get(i).is_some_and(|channel| channel.spot.is_none())
}

/// The alpha channel targeted together with the composite or colour channels, if any.
pub fn joint_alpha(st: &DocState) -> Option<usize> {
    let view = &st.channel_view;
    view.joint_alpha.filter(|i| matches!(view.target, ChannelTarget::Composite | ChannelTarget::Color(_)) && can_join_colors(st, *i))
}

/// Keep the view valid after the document changed (undo, deleted channels, mode changes).
pub(crate) fn fix_view(st: &mut DocState) {
    let doc = st.doc.clone();
    st.channel_view.follow(&doc);
    st.channel_view.joint_alpha = joint_alpha(st);
    let n = st.doc.channels.len();
    let colors = color_count(&st.doc);
    let quick = st.doc.quick_mask.is_some();
    let active = st.active_layer.and_then(|id| st.doc.layer(id));
    let missing_layer_mask = active.is_none_or(|l| l.mask.is_none());
    let missing_vector_mask = active.is_none_or(|l| l.vector_mask.is_none());
    let multichannel = st.doc.mode == ColorMode::Multichannel;
    let st_inks: Vec<bool> = st.doc.channels.iter().map(|c| c.spot.is_some()).collect();
    let hides_target = hides_quick_mask(&st.doc, st.channel_view.target);
    {
        let v = &mut st.channel_view;
        v.alpha_visible.truncate(n);
        v.alpha_eye_set.truncate(n);
        if v.all_inks && !(multichannel && matches!(v.target, ChannelTarget::Alpha(i) if st_inks.get(i).copied().unwrap_or(false))) {
            v.all_inks = false;
        }
        v.color_hidden.truncate(colors);
        v.selected_colors.retain(|k| *k < colors);
        if !quick || v.before_quick_mask.is_none() {
            v.all_inks_before_quick_mask = false;
        }
        if !quick {
            // Entered again, also by a redo, its row is the active one and shows.
            v.activate_quick_mask();
            v.before_quick_mask = None;
        }
        // The slot no longer holds a channel that hides the Quick Mask (a history jump put a spot channel there,
        // Channel Options made it one, the mode or Quick Mask itself changed): the eye it turned off comes back (#28367).
        // While another row is the target, which a command may set for the length of an edit (the Pen tool's commit), the
        // hide stays with the alpha channel that is targeted again afterwards; only the end of Quick Mask ends it then.
        let alpha_target = matches!(v.target, ChannelTarget::Alpha(_));
        if v.quick_mask_hidden_by_alpha && ((alpha_target && !hides_target) || !quick) {
            v.leave_alpha_target();
        }
        match v.target {
            ChannelTarget::Alpha(i) if i >= n => {
                v.leave_alpha_target();
                v.target = ChannelTarget::Composite;
            }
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
    st.bump_view_revision(st.at_saved_revision());
    st.last_damage = None;
    st.record_damage();
}

// ---------------------------------------------------------------------------------------------
// Channel names and formats

/// The mode used to label channel rows. Indexed documents expose one palette index
/// channel even though their editable pixel surfaces are stored as RGB, and Bitmap
/// documents one channel of their own even though they are stored as gray.
pub fn display_mode(doc: &Document) -> ColorMode {
    if matches!(doc.mode, ColorMode::Indexed | ColorMode::Bitmap) { doc.mode } else { doc.pixel_format().mode }
}

/// Colour channel names of a document mode (the rows under the composite).
pub fn color_names(mode: ColorMode) -> &'static [&'static str] {
    match mode {
        ColorMode::Cmyk => &["Cyan", "Magenta", "Yellow", "Black"],
        ColorMode::Lab => &["Lightness", "a", "b"],
        ColorMode::Grayscale => &["Gray"],
        ColorMode::Indexed => &["Index"],
        ColorMode::Bitmap => &["Bitmap"],
        _ => &["Red", "Green", "Blue"],
    }
}

/// The name of a Duotone document's one channel, after its ink count as in the reference application (#30456):
/// Monotone for one ink, Duotone for two. `None` for any other document, and for three or four inks (not measured),
/// which keep the Gray of [`composite_name`] and [`color_names`]. Commands still take the channel as `gray`.
pub fn duotone_channel_name(doc: &Document) -> Option<&'static str> {
    match doc.duotone.as_ref().filter(|_| doc.mode == ColorMode::Duotone)?.inks.len() {
        1 => Some("Monotone"),
        2 => Some("Duotone"),
        _ => None,
    }
}

/// Name of the composite row.
pub fn composite_name(mode: ColorMode) -> &'static str {
    match mode {
        ColorMode::Cmyk => "CMYK",
        ColorMode::Lab => "Lab",
        ColorMode::Grayscale => "Gray",
        ColorMode::Indexed => "Index",
        ColorMode::Bitmap => "Bitmap",
        _ => "RGB",
    }
}

// ---------------------------------------------------------------------------------------------
// Undo of a step that targets the channel it creates

/// Before a step that changes the channel view, such as New Channel, which targets the channel it makes:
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
/// no change here ([`ChannelView::follow`]). Steps that set the whole view restore their saved view.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub(crate) enum RedoView {
    /// New Spot Channel: the channel it made is shown.
    Show(photocraft_doc::ChannelId),
    /// Delete Channel of this channel: [`ChannelView::remove_alpha`], then the eye of a lone ink comes on again
    /// ([`ChannelView::show_lone_ink`]) unless the user switched it off after the undo.
    DeleteAlpha(photocraft_doc::ChannelId),
    /// Multichannel to Grayscale: the first ink becomes the picture and leaves the channels
    /// ([`ChannelView::target_picture_plate`], then [`ChannelView::remove_alpha`]).
    FirstPlateToGray,
    /// New Channel: the channel it made is targeted and shown alone (#29057).
    TargetAlpha(photocraft_doc::ChannelId),
    /// Enter Quick Mask in Multichannel: a targeted ink is saved and the Quick Mask targeted.
    EnterQuickMask,
    /// The Delete key deleted a layer in Quick Mask: the colour channels become active (#28363).
    ActivateColors,
    /// Exit Quick Mask in Multichannel: the saved ink is targeted again.
    ExitQuickMask,
    /// Add Layer Mask, when the app targeted the mask it added: the mask is targeted again (#31478).
    TargetLayerMask,
    /// New Adjustment Layer with an alpha channel targeted: the new layer's mask is targeted ([`ChannelView::target_new_mask`]).
    TargetNewMask(ChannelTarget),
    /// Another colour mode, from one with `before` colour channels to one with `after`:
    /// [`ChannelView::change_mode`].
    ChangeMode { before: usize, after: usize },
    /// Redo restores the whole view set after an edit, such as a conversion into or out of
    /// Multichannel.
    Whole(Box<ChannelView>),
}

impl RedoView {
    fn apply(&self, v: &mut ChannelView, doc: &Document) {
        // Delete Channel and Multichannel to Grayscale read the view as it was before the removal.
        if !matches!(self, Self::DeleteAlpha(_) | Self::FirstPlateToGray) {
            v.follow(doc);
        }
        match *self {
            Self::Show(ref made) => {
                if let Some(i) = v.channels.iter().position(|channel| channel.is(made)) {
                    v.set_alpha_visible(i, true);
                }
            }
            Self::DeleteAlpha(ref deleted) => {
                // The view still counts the channel, unless an earlier change of the same state fitted it to `doc`.
                match v.channels.iter().position(|channel| channel.is(deleted)) {
                    Some(i) => v.remove_alpha(i, doc),
                    None => v.follow(doc),
                }
                v.show_lone_ink(doc, true);
            }
            Self::FirstPlateToGray => {
                v.target_picture_plate();
                v.remove_alpha(0, doc);
            }
            Self::TargetAlpha(ref made) => {
                if let Some(i) = v.channels.iter().position(|channel| channel.is(made)) {
                    v.leave_alpha_target();
                    if hides_quick_mask(doc, ChannelTarget::Alpha(i)) {
                        v.hide_quick_mask_for_alpha();
                    }
                    v.target_alpha_alone(i, doc.channels.len(), color_count(doc));
                }
            }
            Self::EnterQuickMask => {
                let ink = doc.mode == ColorMode::Multichannel && matches!(v.target, ChannelTarget::Alpha(_));
                v.before_quick_mask = ink.then_some(v.target);
                v.all_inks_before_quick_mask = ink && v.all_inks;
                v.all_inks = false;
                v.target = ChannelTarget::Composite;
                v.quick_mask_hidden = false;
                v.quick_mask_inactive = false;
            }
            Self::ActivateColors => v.activate_colors_in_quick_mask(),
            Self::ExitQuickMask => {
                let ink = v.before_quick_mask.take();
                let every_ink = std::mem::take(&mut v.all_inks_before_quick_mask);
                // Its index is checked once redo is done: a later step of the same row can still move it.
                if let Some(ink) = ink
                    && v.target == ChannelTarget::Composite
                    && doc.mode == ColorMode::Multichannel
                {
                    v.target = ink;
                    v.all_inks = every_ink;
                }
            }
            Self::TargetLayerMask => {
                v.leave_alpha_target();
                // A single channel targeted since the undo showed alone; the eyes stay otherwise.
                if matches!(v.target, ChannelTarget::Color(_) | ChannelTarget::Alpha(_)) {
                    v.color_hidden.clear();
                }
                v.target = ChannelTarget::LayerMask;
                v.selected_colors.clear();
                v.all_inks = false;
                v.adjustment_icon = None;
            }
            Self::TargetNewMask(mask) => v.target_new_mask(mask, doc),
            Self::ChangeMode { before, after } => v.change_mode(before, after),
            Self::Whole(ref view) => v.clone_from(view),
        }
    }
}

/// Like [`keep_view_for_undo`], and redoing the step makes `redo`'s change to the view again.
pub(crate) fn keep_view_for_undo_and_redo(s: &mut Session, before: Option<(u64, ChannelView)>, redo: RedoView) {
    keep_view(s, before, Some(redo));
}

/// After a step that deleted layers in Quick Mask: the colour channels are active and the Quick Mask row is not (#28363).
/// Undoing the step brings `before`'s view back, redoing it activates the colour channels again.
pub(crate) fn activate_colors_after_delete(s: &mut Session, before: Option<(u64, ChannelView)>) {
    let Some(st) = s.active_mut() else { return };
    st.channel_view.activate_colors_in_quick_mask();
    fix_view(st);
    touch(st);
    keep_view_for_undo_and_redo(s, before, RedoView::ActivateColors);
}

/// After New Adjustment Layer: the new layer's mask takes the target over from an active alpha channel (#28270). Undoing
/// the step brings `before`'s view back, redoing it targets the mask again. Quick Mask stays on, as measured; a colour or
/// spot channel stays the target, which is not measured.
pub(crate) fn target_new_mask_over_alpha(s: &mut Session, before: Option<(u64, ChannelView)>) {
    let Some(st) = s.active_mut() else { return };
    let alpha = matches!(st.channel_view.target, ChannelTarget::Alpha(i) if st.doc.channels.get(i).is_some_and(|c| c.spot.is_none()));
    if !alpha || st.doc.quick_mask.is_some() {
        return;
    }
    let mask = match st.active_layer.and_then(|id| st.doc.layer(id)) {
        Some(layer) if layer.mask.is_some() => ChannelTarget::LayerMask,
        Some(layer) if layer.vector_mask.is_some() => ChannelTarget::VectorMask,
        _ => return,
    };
    let doc = st.doc.clone();
    st.channel_view.target_new_mask(mask, &doc);
    fix_view(st);
    touch(st);
    s.set_tools_mask_target(mask == ChannelTarget::LayerMask);
    keep_view_for_undo_and_redo(s, before, RedoView::TargetNewMask(mask));
}

fn keep_view(s: &mut Session, before: Option<(u64, ChannelView)>, redo: Option<RedoView>) {
    if let (Some(st), Some((from, view))) = (s.active_mut(), before) {
        keep_step_view(st, from, Some(view), redo);
    }
}

/// The app targeted the layer mask the step just recorded added: redoing the step targets it again
/// (#31478). Undo leaves the view alone, as the mask is gone then. The app says so, as adding a mask
/// leaves the target alone where no Layers panel shows it.
pub fn target_layer_mask_on_redo(s: &mut Session) {
    let Some(st) = s.active_mut() else { return };
    // The mask folded into a step that keeps a view already (a mode change with the same `coalesce` key).
    let current = st.history.row_id(st.history.past_len());
    if let Some((.., redo)) = st.undo_channel_views.iter_mut().find(|(_, to, ..)| Some(*to) == current) {
        redo.push(RedoView::TargetLayerMask);
        return;
    }
    let from = st.history.past_len().checked_sub(1).and_then(|row| st.history.row_id(row));
    if let Some(from) = from {
        keep_step_view(st, from, None, Some(RedoView::TargetLayerMask));
    }
}

/// Keep `view` (`None`: undo leaves the view alone) for the undo of the step just recorded, which
/// started from the state `from`, and
/// `redo` for its redo. A step folded into the one before it made no state of its own (`from` is
/// the current one): undo then leaves both, for the view the first kept or else `view`, and redo
/// makes the changes of both.
pub(crate) fn keep_step_view(st: &mut DocState, mut from: u64, view: Option<ChannelView>, redo: Option<RedoView>) {
    let Some(to) = st.history.row_id(st.history.past_len()) else { return };
    if from == to {
        if st.coalesce.is_none() {
            return;
        }
        if let Some((.., kept)) = st.undo_channel_views.iter_mut().find(|(_, kept_to, ..)| *kept_to == to) {
            kept.extend(redo);
            return;
        }
        // The steps it joined kept no view: undo leaves their row for the one before it.
        let Some(earlier) = st.history.past_len().checked_sub(1).and_then(|row| st.history.row_id(row)) else { return };
        from = earlier;
    }
    let history = &st.history;
    // While an action plays that makes one state, its steps that fell off the list stay for that.
    let acting = history.captured_visibility().is_some();
    // A state a rollback can still bring back (an evicted or discarded one) keeps its entry.
    let held: std::collections::HashSet<u64> = history.kept_ids().collect();
    st.undo_channel_views.retain(|(_, kept_to, ..)| *kept_to != to && (acting || held.contains(kept_to)));
    st.undo_channel_views.push((from, to, view, redo.into_iter().collect()));
}

/// Undo just left the state `left` for the current one: when that undid a step with a kept view,
/// target and show the channels it did. The current state need not be the one the step started from:
/// Allow Non-Linear History adds a step after the later states, and states can leave the list.
pub(crate) fn restore_view_after_undo(st: &mut DocState, left: Option<u64>) {
    let Some(left) = left else { return };
    let Some((_, _, Some(view), _)) = st.undo_channel_views.iter().find(|(_, to, ..)| *to == left) else { return };
    st.channel_view = view.clone();
    // An eye switched off from here on is the user's choice, which the redo keeps.
    st.channel_view.alpha_hidden_by_user.clear();
    fix_view(st);
}

/// After a step that ended Quick Mask: when the Quick Mask row was not the active one, undoing the step leaves it so (#28363).
/// Likewise when a targeted alpha channel had turned the Quick Mask eye off: undo shows that channel alone again (#28367).
pub(crate) fn keep_inactive_row_for_undo(s: &mut Session, before: Option<(u64, ChannelView)>) {
    if before.as_ref().is_some_and(|(_, view)| keeps_quick_mask_view(view)) {
        // A step that kept its view already (a mode change keeps `ChangeMode`) keeps it: replacing the entry would lose
        // that redo change. The view it saved is the same one from before the step, so only the redo list grows.
        if let Some(st) = s.active_mut()
            && let Some(to) = st.history.row_id(st.history.past_len())
            && let Some((.., redo)) = st.undo_channel_views.iter_mut().find(|(_, kept_to, view, _)| *kept_to == to && view.is_some())
        {
            if !redo.contains(&RedoView::ExitQuickMask) {
                redo.push(RedoView::ExitQuickMask);
            }
            return;
        }
        keep_view_for_undo_and_redo(s, before, RedoView::ExitQuickMask);
    }
}

/// The change can give channels other indices. A step that set the whole view counts, for
/// example when converting into or out of Multichannel shifts the alpha channels.
fn moves_channels(change: &RedoView) -> bool {
    matches!(change, RedoView::DeleteAlpha(_) | RedoView::FirstPlateToGray | RedoView::Whole(_))
}

/// The Quick Mask view `view` had before Quick Mask ended is one undo must bring back: its row was not the active one
/// (#28363), or a targeted alpha channel had turned its eye off (#28367).
fn keeps_quick_mask_view(view: &ChannelView) -> bool {
    view.quick_mask_inactive || view.quick_mask_hidden_by_alpha
}

/// `history.selectState` just passed from the state `left` to the next one: a deletion in Quick Mask, or the end of Quick
/// Mask after one, that it takes back or makes again moves the active row as Undo and Redo do (#28363), and a channel
/// move, the layer mask a new layer took the target over to, and the entry into and end of Quick Mask are taken back or
/// made again as they do. Reads the view only, as the document follows later. `session_changed`: the step turned Quick Mask on or off, which ends the Quick Mask
/// session the inactive row belonged to, and the eye a targeted alpha channel turned off in it (#28367), as `fix_view`
/// releases both on each Undo or Redo (a jump installs only its last document, so `fix_view` never sees the states in
/// between); the step's own saved view, if any, then applies on top. A step that moved channels to other
/// indices or set the whole view, such as a conversion into or out of Multichannel, keeps the target and eyes on the
/// intended channels: going back restores the saved view and going forward replays the step's view changes, as Undo and
/// Redo do. `doc` is the document the step reached, whose channels a redone change to the view reads.
///
/// Returns whether the step was Multichannel to Grayscale taking the first plate as the picture
/// ([`RedoView::FirstPlateToGray`]): the jump then leaves the view this gives, as Undo and Redo would, not the one
/// that follows each channel to its place.
pub(crate) fn pass_quick_mask_row(st: &mut DocState, doc: &Document, left: Option<u64>, undoing: bool, session_changed: bool) -> bool {
    if session_changed {
        st.channel_view.activate_quick_mask();
        st.channel_view.leave_alpha_target();
    }
    let (Some(left), Some(id)) = (left, st.history.row_id(st.history.past_len())) else { return false };
    let (from, to) = if undoing { (id, left) } else { (left, id) };
    let Some((_, _, before, redo)) = st.undo_channel_views.iter().find(|(f, t, ..)| *f == from && *t == to) else { return false };
    let v = &mut st.channel_view;
    let moves = redo.iter().any(moves_channels);
    let first_plate = redo.contains(&RedoView::FirstPlateToGray);
    // A step kept without a view (`None`) leaves the view alone.
    let was_inactive = before.as_ref().is_some_and(keeps_quick_mask_view);
    if undoing {
        // Undoing brings the whole saved view back, as `restore_view_after_undo` does.
        let leaves = |change: &RedoView| match change {
            RedoView::ExitQuickMask | RedoView::Whole(_) => was_inactive,
            RedoView::ActivateColors | RedoView::TargetNewMask(_) | RedoView::Show(_) => true,
            _ => false,
        };
        if let Some(before) = before
            && (moves || redo.iter().any(leaves))
        {
            v.clone_from(before);
            if moves {
                // An eye switched off from here on is the user's choice, which the redo keeps.
                v.alpha_hidden_by_user.clear();
            }
        }
        return first_plate;
    }
    for change in redo {
        match change {
            // As `restore_view_after_redo` does.
            _ if moves => change.apply(v, doc),
            RedoView::ActivateColors => v.activate_colors_in_quick_mask(),
            // The end of Quick Mask gives a saved ink back as Redo does, which pairs with the entry replayed below.
            RedoView::ExitQuickMask => {
                if was_inactive {
                    v.activate_quick_mask();
                }
                change.apply(v, doc);
            }
            // Made again as Redo makes it, in the order the steps made them: entering Quick Mask takes the target from
            // a mask, and a new spot channel shows. The other changes (a deleted or new channel, a mode change) stay with
            // the document, as their undo does not give the view back; a moved channel keeps its eye and target.
            RedoView::Show(_) | RedoView::TargetNewMask(_) | RedoView::EnterQuickMask => change.apply(v, doc),
            // Redoing a step that set the whole view brings that view back, as `restore_view_after_redo` does.
            RedoView::Whole(view) if was_inactive => v.clone_from(view),
            RedoView::Whole(_)
            | RedoView::FirstPlateToGray
            | RedoView::DeleteAlpha(_)
            | RedoView::TargetAlpha(_)
            | RedoView::TargetLayerMask
            | RedoView::ChangeMode { .. } => {}
        }
    }
    first_plate
}

/// A state of a history jump was reached with `active` as its active layer: a layer or vector mask target that layer
/// lacks goes back to the composite, as `fix_view` does after each Undo or Redo.
pub(crate) fn drop_missing_mask_target(st: &mut DocState, doc: &Document, active: Option<photocraft_doc::LayerId>) {
    let layer = active.and_then(|id| doc.layer(id));
    match st.channel_view.target {
        ChannelTarget::LayerMask if layer.is_none_or(|l| l.mask.is_none()) => st.channel_view.target = ChannelTarget::Composite,
        ChannelTarget::VectorMask if layer.is_none_or(|l| l.vector_mask.is_none()) => st.channel_view.target = ChannelTarget::Composite,
        _ => {}
    }
}

/// Redo just left the state `left`, any state, for the current one: when that redid a step that kept its change
/// to the view, make that change again to the current view, and the rest of the view stays. Call
/// before the view is checked against the redone document.
pub(crate) fn restore_view_after_redo(st: &mut DocState, left: Option<u64>) {
    let Some(id) = st.history.row_id(st.history.past_len()).filter(|id| Some(*id) != left) else { return };
    let Some((.., redo)) = st.undo_channel_views.iter().find(|(_, to, ..)| *to == id) else { return };
    let doc = st.doc.clone();
    for change in redo {
        change.apply(&mut st.channel_view, &doc);
    }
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
    let (Some(from), Some(to), Some((.., mut view, mut redo))) = (from, to, steps.next()) else { return };
    for (.., later_view, later_redo) in steps {
        // A step that kept no view leaves the one before it; the view of the first step that kept one is the one to bring back.
        view = view.or(later_view);
        redo.extend(later_redo);
    }
    st.undo_channel_views.push((from, to, view, redo));
}
