use super::before_image_cmds::BeforeImage;
use super::{Arc, Document, History, LayerId, LayerTarget, channel_cmds, float_cmds, history_cmds, symmetry_cmds};

/// Identity 2×2 linear canvas transform in [`photocraft_geom::Affine::m`]'s `[a, b, c, d]` layout.
pub(crate) const IDENTITY_SCALE_MATRIX: [f64; 4] = [1.0, 0.0, 0.0, 1.0];

/// The ⌥-click solo state: the layer shown alone and every layer's visibility before.
pub type ShowOnly = (LayerId, Vec<(LayerId, bool)>);

/// A history step that renamed the layer the saved solo state names (`extra_cmds::retarget_show_only_in_step`).
#[derive(Debug, Clone, craft_ui_macros::PlainData)]
pub(crate) struct SoloStep {
    /// The ids of the history states the step started from and made.
    pub start: u64,
    pub end: u64,
    /// The saved solo state before the step and the one it left.
    pub before: Option<ShowOnly>,
    pub after: Option<ShowOnly>,
    /// The id the step renamed, and the one it gave.
    pub from: LayerId,
    pub to: LayerId,
    /// Whether the layer was visible before the step (under `from`) and right after it (under `to`), so undo and redo
    /// can tell a later, unrecorded visibility change from the step's own.
    pub shown: (Option<bool>, Option<bool>),
}

/// One opening of a document. A file opened again, or in another session, can have the same document and layer ids;
/// this is never handed out twice in a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct Opening(u64);

impl Opening {
    fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// Per-document editing state. Plain data: the session holds each in a `Tracked`, whose revision moves with every
/// write, view state included.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct DocState {
    inputs: DocStateInputs,
    selected_cache: SelectedOrder,
    pub history: History,
    /// Anchor of range selection (the last plainly or command-clicked layer).
    pub layer_anchor: Option<LayerId>,
    pub path: Option<String>,
    /// Original filename supplied when this document was admitted from bytes, when it has no path.
    /// Transient session metadata, not part of the document or its history.
    pub source_filename: Option<String>,
    /// Original native RAW file buffer, taken once by interactive open completion before development.
    pub opening_raw_source: Option<Arc<Vec<u8>>>,
    /// The file an Edit Contents document's contents were embedded from, when it has no `path` of
    /// its own: relative links inside resolve against it (#12239). It is not a Save path.
    pub link_base: Option<String>,
    /// An Affinity document (or its preview) must not acquire the native source as its Save path.
    pub source_read_only: bool,
    /// Counts the edit steps: save state ([`Self::is_dirty`]) and damage measure from it. Views key on the `Tracked`
    /// revision the session holds the state in, which also moves with view state.
    pub revision: u64,
    pub saved_revision: u64,
    /// The saved and spot channels in the file, by name: File › Revert reads the same channels again.
    pub(crate) saved_channels: Vec<(String, photocraft_doc::ChannelId)>,
    /// How many saves and copies have written the document's own file. Who compares it across a span learns whether
    /// the file was rewritten meanwhile, also by a copy, which leaves [`Self::saved_revision`] alone.
    pub own_file_writes: u64,
    /// Whether another document's save may have written over this one's file, which is not known yet. Until it is, the
    /// document reads as unsaved and [`Self::file_to_save`] is `None`; `path` and `saved_revision` stay as they are.
    pub file_in_question: bool,
    /// How much of `revision` came from view-only changes (channel eyes, targeting): pixel caches can ignore those.
    pub view_revision: u64,
    /// How much of `revision` came from changes that leave the document as it is: a change of the layer selection, a
    /// redraw of type layers whose font arrived later. See [`Self::document_revision`].
    pub quiet_revision: u64,
    /// Area changed since revision [`DocState::damage_from`] (None = assume everything changed):
    /// the latest revision's, or a whole command's when it made several.
    pub last_damage: Option<photocraft_geom::Rect>,
    /// `(from, to)`: the command that moved `revision` from `from` to `to` in more than one step,
    /// whose whole span `last_damage` covers. Written only by `Session::dispatch`; any later
    /// revision makes it stale, so [`DocState::damage_from`] falls back to one revision.
    pub(crate) damage_span: Option<(u64, u64)>,
    /// Bounded revision spans; unknown damage remains unknown when spans are combined.
    damage_log: std::collections::VecDeque<(u64, u64, Option<photocraft_geom::Rect>)>,
    /// Coalescing key of the latest history step (see [`Session::execute`]'s `coalesce` param).
    pub coalesce: Option<String>,
    /// The open type editing session's changes inside its one history state, for Undo and Redo
    /// while it is open (`type.editStep`, #16374). Not history.
    pub type_steps: crate::type_edit_steps::TypeSteps,
    /// Channels panel: targeted channel and eye toggles (view state, not history).
    pub channel_view: channel_cmds::ChannelView,
    /// The channel views undo brings back, by the step they belong to: the ids of the history
    /// states New Channel or Calculations started from and made (#14683), and the changes to the view redo makes again, in order. View state, not history.
    /// Without a view (Add Layer Mask, #31478), undo leaves the view alone.
    pub(crate) undo_channel_views: Vec<(u64, u64, Option<channel_cmds::ChannelView>, Vec<channel_cmds::RedoView>)>,
    /// The painting symmetry of the history states a step that changed it started from or made:
    /// Delete Path of the symmetry's source (#17384), New Symmetry Path and Transform Path of the
    /// symmetry (#17381), a canvas or artboard edit that moved it, and an action's single state.
    /// Undo, Redo and History panel jumps bring a reached state's back. Tool state, not history.
    pub(crate) state_symmetry: Vec<symmetry_cmds::StateSymmetry>,
    /// The history state the latest [`crate::Session::edit`] started from (the current one when it
    /// coalesced or recorded no state), for [`symmetry_cmds::edit_moved`].
    pub(crate) edit_from: Option<u64>,
    /// Cumulative 2×2 linear canvas transform applied to this document since it opened
    /// (`[1, 0, 0, 1]` until Image Size, a resampling Crop/Perspective Crop, or a rotation/flip
    /// runs), in [`photocraft_geom::Affine::m`]'s `[a, b, c, d]` layout. Retaining the full 2×2
    /// linear part preserves anisotropic scale across cancelling rotations; Edit Contents saves
    /// extract per-axis resample scale from its row norms so resampling keeps the parent frame
    /// while Canvas Size, Crop and Trim keep pixel scale.
    pub(crate) resample_scale: [f64; 4],
    /// Initial [`Self::resample_scale`] when this document opened (`IDENTITY_SCALE_MATRIX` for
    /// ordinary documents, or the restored source-scale baseline for a reopened Edit Contents
    /// child). Fallback for history states recorded before any resample change.
    pub(crate) initial_resample_scale: [f64; 4],
    /// [`Self::resample_scale`] at the document's last save to its own file, parallel to
    /// [`BeforeImage::saved`], restored by File › Revert.
    pub(crate) saved_resample_scale: [f64; 4],
    /// History-state-keyed resample transform, restored on Undo, Redo, rollback and History jumps.
    pub(crate) state_resample_scale: Vec<(u64, [f64; 4])>,
    /// Select › Isolate Layers and the Layers panel filter's Selected type (#10882): the layers selected when it was
    /// turned on and those made since (#27799), which that type lists (empty = off; view state).
    pub isolated_layers: Vec<LayerId>,
    /// View › Show Active Layer Only (#9705): the canvas draws only the active layer, the groups
    /// that hold it and its clipping base ([`crate::select_extra_cmds::active_layer_only`]). View
    /// state: no layer's visibility changes, no history, not saved, and the Layers panel lists
    /// every layer.
    pub active_layer_only: bool,
    /// Painting symmetry preset or sampled path (tool state, not document pixels).
    pub symmetry: Option<symmetry_cmds::PaintingSymmetry>,
    /// The layers that left [`Self::isolated_layers`] because the document no longer held them: an undo or redo that
    /// brings one back lists it again. View state, not history.
    pub(crate) isolated_removed: Vec<LayerId>,
    /// The symmetry Symmetry Off last turned off, which Last Used Symmetry brings back (#17379).
    /// Tool state, like `symmetry`.
    pub last_symmetry: Option<symmetry_cmds::PaintingSymmetry>,
    /// Hide Symmetry: the canvas leaves the axis out; strokes still mirror (#17380). View state, no
    /// history; Last Used Symmetry shows the axis again.
    pub symmetry_hidden: bool,
    /// Layers panel: layers whose effects list is collapsed under their row (the fx triangle;
    /// view state, not history). A file opens with every list collapsed; new effects follow the
    /// Expand New Effects panel option.
    pub fx_collapsed: Vec<LayerId>,
    /// ⌥-click on a layer's eye (`layer.showOnly`): the layer shown alone and every layer's
    /// visibility before, so the next ⌥-click restores it (view state, not history).
    pub show_only: Option<ShowOnly>,
    /// The Layer Comps panel's trash button left no comp selected; applying or selecting one ends it (#30484).
    /// View state, not history.
    pub no_comp_selected: bool,
    /// The saved solo state undo and redo bring back across a conversion that renames the layer it names
    /// (`extra_cmds::retarget_show_only_in_step`): the ids of the history states the step started from and made, the
    /// state before it and the one it left, and the layer id it renamed. View state, not history.
    pub(crate) undo_show_only: Vec<SoloStep>,
    /// A floating selection (`select.float`): the cut piece and where it floats, until dropped
    /// (view state: the document is unchanged until `select.drop`).
    pub floating: Option<float_cmds::Floating>,
    /// Color Sampler points (`view.colorSamplers.*`, #1046): numbered sample positions in document
    /// pixel coordinates. Per-document view state, discarded when the document closes.
    /// Sampler commands record changes to this list in History.
    pub color_samplers: Vec<[f64; 2]>,
    /// How each of them reads in the Info panel ([`Self::sampler_readout`]). View state, not history.
    pub(crate) sampler_readouts: crate::sampler_readout::SamplerReadouts,
    /// Layer Mask Display Options (`channel.options {"channel":"mask"}`): this document's rubylith
    /// colour and opacity, for all its layer masks. Not history: undo leaves it.
    pub mask_overlay: photocraft_doc::MaskOverlay,
    /// Whether the document holds [`Self::mask_overlay`] itself: its file had it, or a value was
    /// confirmed in it or in another document since it opened. `Session::sync_mask_overlays` then
    /// writes it into the document, so a save keeps it. Until then the document is left as opened.
    pub mask_overlay_own: bool,
    /// History panel snapshots, oldest first (`history.newSnapshot`, #2966): the first (id 0) is
    /// the document as opened (unless History Options › Automatically Create First Snapshot is
    /// off). Kept for the session only, as in Photoshop: not history states,
    /// and not saved with the document. Changed only through [`DocState::snapshots_mut`].
    snapshots: Vec<history_cmds::Snapshot>,
    /// See [`DocState::snapshots_generation`].
    snapshots_generation: u64,
    /// The id the next snapshot gets; ids are never reused, so deleting one keeps the others.
    pub(crate) next_snapshot: u64,
    /// The snapshot the latest save added (History Options › Automatically Create New Snapshot
    /// When Saving), so saving an unchanged document again doesn't add a duplicate row.
    pub(crate) save_snapshot: Option<u64>,
    /// The snapshot set as the History Brush's source (`history.setSource {snapshot}`); `None`:
    /// the source is a state ([`DocState::source_state_id`]) or the default
    /// ([`crate::history_source_cmds::source`]).
    pub(crate) source_snapshot: Option<u64>,
    /// The state id chosen as the History Brush's source (`history.setSource {state}`, or the state
    /// `image.duplicate` starts its copy on, which is not the document as opened); `None`: no state
    /// was set, so the default applies (#12845). The history keeps the state it names past its
    /// own time; Edit › Purge › Histories clears it along with the states it removed.
    pub(crate) source_state_id: Option<u64>,
    /// The snapshot holding the document as opened (`DocState::new`), `None` when History Options ›
    /// Automatically Create First Snapshot was off when the document was admitted. It is the
    /// History Brush's default source (#12845); deleting that snapshot leaves the default empty.
    pub(crate) open_snapshot: Option<u64>,
    /// Names the user gave layers (Rename Layer, Duplicate Layer's Name, `type.edit`'s name): a
    /// type layer keeps such a name although it looks like a copy's ("Title copy 2"), while a
    /// name Duplicate Layer made still follows the text (#9023). Kept for the session only.
    pub(crate) typed_names: std::collections::HashMap<LayerId, String>,
    /// Type layers that still carry the Type tool's provisional "Layer N" name (`type.create`'s
    /// `provisionalName`): text edits leave it alone, even when the text happens to read the same,
    /// until a `type.edit` with `name` (the first commit) replaces it (#12047). Kept for the session only.
    pub(crate) provisional_names: std::collections::HashSet<LayerId>,
    /// The provisional "Layer N" name each such layer was given, kept after the first commit has
    /// named it: Undo can bring the name back (the commit's rename can be a state of its own), and
    /// a layer that reads it again follows its text at the next edit like an automatic name
    /// (#12047). Kept for the session only.
    pub(crate) provisional_given: std::collections::HashMap<LayerId, String>,
    /// The id the Background had when Layer > New > Layer from Background turned it into a layer with a new id
    /// (#12621). The next Layer > New > Background from Layer gives the new Background that id, so a History Brush
    /// source from before both steps finds the Background again (#17804). Kept for the session only.
    pub(crate) former_background: Option<LayerId>,
    /// Which opening of the document this is.
    pub opening: Opening,
    /// The new id Layer > New > Layer from Background gave the layer whose old id is
    /// [`Self::former_background`]: the Art History Brush (not measured) still finds that layer
    /// under its old id in a source from before the step, as before #12621. Kept for the session only.
    pub(crate) layer_from_background: Option<LayerId>,
    /// The count of steps whose damage was not empty: pixel thumbnails (the Channels panel's composite and colour
    /// rows) change only when it moves, so a selection-only or view-only step keeps them. Written only by
    /// `Session::dispatch` and the job apply path.
    pub pixel_revision: u64,
    /// The document as opened or created, for a compare view ([`DocState::before_image`]).
    pub(crate) before: BeforeImage,
}

/// Read-only document and layer selection inputs. Mutations go through `DocState` methods.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct DocStateInputs {
    /// The current document.
    pub doc: Arc<Document>,
    /// The primary layer for single-layer commands.
    pub active_layer: Option<LayerId>,
    /// The raw selection in selection order. Undo and redo restore it with the target state.
    pub selected_layers: Vec<LayerId>,
}

/// The selected layers in document order ([`DocState::selected_layers`]), built on the first read after a write.
#[derive(Clone, Debug, Default)]
struct SelectedOrder(std::sync::OnceLock<Vec<LayerId>>);

// The order is a pure function of the document and the raw selection: every write to either goes through a
// `DocState` method that drops it (`doc_mut`, `set_active_layer`, `selection_mut`), and readers get the same answer
// whether it is built or not. So a shared reference can't change what readers see.
impl craft_tracked::PlainData for SelectedOrder {}

impl std::ops::Deref for DocState {
    type Target = DocStateInputs;
    fn deref(&self) -> &Self::Target {
        &self.inputs
    }
}

/// The saved and spot channels of `doc` by name, as its file holds them.
pub(crate) fn channels_by_name(doc: &Document) -> Vec<(String, photocraft_doc::ChannelId)> {
    doc.channels.iter().map(|channel| (channel.name.clone(), channel.id.clone())).collect()
}

impl DocState {
    /// The id layer `id` was first made under, when Layer > New > Layer from Background (#12621) or Background from
    /// Layer (#17804) has since put it under `id` ([`Document::first_ids`]). Undo and redo bring it back with the layer.
    pub fn first_id(&self, id: LayerId) -> Option<LayerId> {
        self.doc.first_ids.get(&id).copied()
    }

    /// The file stored paths resolve against: the document's own, else [`Self::link_base`].
    pub fn link_path(&self) -> Option<&str> {
        self.path.as_deref().or(self.link_base.as_deref())
    }

    /// The old id of the layer the latest Layer from Background converted, while no layer holds that id.
    pub fn id_before_layer_from_background(&self, id: LayerId) -> Option<LayerId> {
        self.former_background.filter(|_| self.layer_from_background == Some(id)).filter(|old| self.doc.layer(*old).is_none())
    }

    /// The mode or selected-channel text a document tab shows, with the sample depth when applicable.
    /// The desktop supplies its own text for temporary views such as Quick Mask or a crop preview.
    pub fn tab_mode_and_depth(&self) -> String {
        use crate::channel_cmds::ChannelTarget;
        use photocraft_doc::ColorMode;

        let mode = self.doc.mode;
        match mode {
            ColorMode::Indexed => return "Index".into(),
            ColorMode::Bitmap => return "Bitmap".into(),
            _ => {}
        }
        let multichannel = mode == ColorMode::Multichannel;
        let named_layer = self.active_layer.and_then(|id| self.doc.layer(id)).is_some_and(|layer| !self.doc.is_background(layer.id));
        // A Multichannel title with every ink targeted, which the composite target also means, names the
        // first ink, followed by dots when there are several: "Cyan/8..." (#28473). Outside Multichannel, a Background
        // title names the document mode, except for a spot channel targeted in a flat RGB document
        // (#28473; an alpha channel and the other modes were not measured). Several selected colour
        // components are named by the first one in panel order, followed by dots: "a/8..." (#28561).
        let colors = self.channel_view.color_selection(channel_cmds::color_count(&self.doc)).filter(|_| named_layer);
        let flat_rgb = mode == ColorMode::Rgb && matches!(self.doc.layers.as_slice(), [layer] if self.doc.is_background(layer.id));
        let every_ink = multichannel && (self.channel_view.all_inks || self.channel_view.target == ChannelTarget::Composite);
        let mut inks = self.doc.channels.iter().filter(|channel| channel.spot.is_some()).map(|channel| channel.name.as_str());
        let channel = match self.channel_view.target {
            _ if every_ink => inks.next(),
            ChannelTarget::Alpha(index) if flat_rgb => {
                self.doc.channels.get(index).filter(|channel| channel.spot.is_some()).map(|channel| channel.name.as_str())
            }
            _ if !named_layer && !multichannel => None,
            ChannelTarget::Alpha(index) => self.doc.channels.get(index).map(|channel| channel.name.as_str()),
            ChannelTarget::Color(_) => colors.and_then(|colors| colors.indices().next()).and_then(|first| channel_cmds::color_names(mode).get(first).copied()),
            _ => None,
        };
        // In Quick Mask the composite is the mask, not the inks.
        let several_inks = every_ink && !self.channel_view.quick_mask_targeted(&self.doc) && inks.next().is_some();
        let dots = if several_inks || colors.is_some_and(|colors| colors.len() > 1) { "..." } else { "" };
        format!("{}/{}{dots}", channel.filter(|name| !name.is_empty()).unwrap_or(mode.short_name()), self.doc.depth.bits())
    }

    /// Trim the history to its budget, counting the tiles only History panel snapshots and an open type edit's steps
    /// hold against it too (#4530). Returns how many states were dropped.
    ///
    /// The opened document ([`Self::before_image`]) costs no undo state: its tiles are never counted when the states are
    /// chosen. When the tiles only it, or the last before image made from it, holds still take the document past the
    /// budget, the last image goes first and then, if that is not enough, the opened document itself is released, and
    /// `document.before` then says the opened image is gone. Tiles it shares with the document, the history or a snapshot
    /// cost nothing and keep it. The last image made, which can be made again, also goes whenever a state was dropped.
    pub fn trim_history(&mut self) -> usize {
        let snaps: Vec<&Document> = self.snapshots.iter().map(|s| &*s.doc).chain(self.type_steps.documents().map(|d| &**d)).collect();
        let dropped = self.history.trim_with(&self.inputs.doc, &snaps);
        if dropped > 0 {
            self.before.release();
        }
        let max = self.history.max_bytes;
        if max > 0 && self.before.opened().is_some() {
            // Within the limit, which is the usual case, one count settles it.
            let over = |this: &Self| {
                let with = this.bytes_counting(true);
                with > max && with > this.bytes_counting(false)
            };
            if over(self) {
                self.before.release();
                if over(self) {
                    self.before.release_opened();
                }
            }
        }
        dropped
    }

    /// After a step that [`History::record`] recorded in non-linear history with later states in front of it, adds the
    /// state [`History::stand_in_for_current`] describes for the current document. The state keeps the symmetry in
    /// force, as every state does, and the history is trimmed to its limits. Returns whether it added the state.
    pub fn add_stand_in_state(&mut self) -> bool {
        if !self.history.stand_in_for_current(self.doc.clone()) {
            return false;
        }
        let stand_in = self.history.past_len().checked_sub(1).and_then(|i| self.history.row_id(i));
        symmetry_cmds::state_made(self, stand_in, self.symmetry.clone());
        self.record_resample_scale(stand_in, self.resample_scale);
        self.trim_history();
        true
    }

    /// Pixel bytes of the document, the tiles only its history holds and the tiles only its
    /// History panel snapshots, open type edit's steps and the kept opened document hold; embedded smart object contents
    /// count too.
    pub fn memory_bytes(&self) -> usize {
        self.bytes_counting(true)
    }

    /// [`Self::memory_bytes`], with the tiles only the kept opened document and its last before image hold when
    /// `with_before`.
    fn bytes_counting(&self, with_before: bool) -> usize {
        let before = if with_before { self.before.documents() } else { Vec::new() };
        let snaps: Vec<&Document> =
            self.snapshots.iter().map(|s| &*s.doc).chain(self.type_steps.documents().map(|d| &**d)).chain(before.iter().map(|d| &**d)).collect();
        self.history.pixel_bytes(&self.inputs.doc).saturating_add(self.history.extra_bytes(&self.inputs.doc, &snaps))
    }

    pub fn new(mut doc: Document, path: Option<String>) -> Self {
        // A copy of another document starts its own canvas changes.
        doc.canvas_state = Default::default();
        let active_layer = doc.top_layer();
        let mut history = History::default();
        let target = LayerTarget { active: active_layer, selected: active_layer.into_iter().collect() };
        history.set_current_layers(target.clone());
        let saved_channels = channels_by_name(&doc);
        // Spot channels open visible, printing over the composite; alpha channels open hidden. The
        // only ink of a Multichannel document is its picture, so it opens visible too.
        let lone_ink = channel_cmds::is_lone_ink(&doc);
        let channel_view = channel_cmds::ChannelView {
            alpha_visible: (0..doc.channels.len()).map(|i| lone_ink || photocraft_compose::multichannel::is_overprint_spot(&doc, i)).collect(),
            channels: doc.channel_ids(),
            ..Default::default()
        };
        let mask_overlay = doc.mask_overlay.unwrap_or_default();
        let mask_overlay_own = doc.mask_overlay.is_some();
        let doc = Arc::new(doc);
        // Photoshop's first snapshot: the document as opened, named after it, so the History
        // panel's top row can always bring it back (#2966). It is also the History Brush's default
        // source (#12845).
        let before = BeforeImage::new(doc.clone());
        let first = history_cmds::Snapshot { id: 0, name: doc.name.clone(), doc: doc.clone(), layers: target, resample_scale: IDENTITY_SCALE_MATRIX };
        // A document whose active symmetry path came with it mirrors across it from the start (#17376).
        let symmetry = symmetry_cmds::active_in(&doc);
        Self {
            inputs: DocStateInputs { doc, active_layer, selected_layers: active_layer.into_iter().collect() },
            selected_cache: SelectedOrder::default(),
            history,
            layer_anchor: active_layer,
            path,
            source_filename: None,
            opening_raw_source: None,
            link_base: None,
            source_read_only: false,
            revision: 1,
            saved_revision: 1,
            saved_channels,
            own_file_writes: 0,
            file_in_question: false,
            view_revision: 0,
            quiet_revision: 0,
            last_damage: None,
            damage_span: None,
            damage_log: Default::default(),
            coalesce: None,
            type_steps: Default::default(),
            channel_view,
            undo_channel_views: Vec::new(),
            state_symmetry: Vec::new(),
            edit_from: None,
            resample_scale: IDENTITY_SCALE_MATRIX,
            initial_resample_scale: IDENTITY_SCALE_MATRIX,
            saved_resample_scale: IDENTITY_SCALE_MATRIX,
            state_resample_scale: Vec::new(),
            isolated_layers: Vec::new(),
            active_layer_only: false,
            isolated_removed: Vec::new(),
            symmetry,
            last_symmetry: None,
            symmetry_hidden: false,
            fx_collapsed: Vec::new(),
            show_only: None,
            no_comp_selected: false,
            undo_show_only: Vec::new(),
            floating: None,
            color_samplers: Vec::new(),
            sampler_readouts: Default::default(),
            mask_overlay,
            mask_overlay_own,
            snapshots: vec![first],
            snapshots_generation: next_snapshots_generation(),
            next_snapshot: 1,
            save_snapshot: None,
            source_snapshot: None,
            source_state_id: None,
            // The id `DocState::new` gives the document-as-opened snapshot above; session's
            // `add_document` clears it when Automatically Create First Snapshot is off.
            open_snapshot: Some(0),
            typed_names: Default::default(),
            provisional_names: Default::default(),
            provisional_given: Default::default(),
            former_background: None,
            opening: Opening::next(),
            layer_from_background: None,
            pixel_revision: 0,
            before,
        }
    }
    /// The History panel snapshots, oldest first.
    pub fn snapshots(&self) -> &[history_cmds::Snapshot] {
        &self.snapshots
    }
    /// The snapshots to change: [`Self::snapshots_generation`] moves.
    pub fn snapshots_mut(&mut self) -> &mut Vec<history_cmds::Snapshot> {
        self.snapshots_generation = next_snapshots_generation();
        &mut self.snapshots
    }
    /// A number that identifies the snapshot list: every [`Self::snapshots_mut`] takes a fresh
    /// one, clones keep it, and no two lists that differ share one. With
    /// [`photocraft_ops::History::generation`] it says when the History panel's rows change.
    pub fn snapshots_generation(&self) -> u64 {
        self.snapshots_generation
    }
    /// The current document.
    pub fn doc(&self) -> &Arc<Document> {
        &self.inputs.doc
    }
    /// Consume the state and return its document without cloning its Arc.
    pub fn into_document(self) -> Arc<Document> {
        self.inputs.doc
    }
    /// Mutable access invalidates the ordered selection, including on document replacement.
    pub fn doc_mut(&mut self) -> &mut Arc<Document> {
        self.selected_cache.0.take();
        &mut self.inputs.doc
    }

    /// Per-axis scale of child pixel coordinates in initial source units: the column norms of the
    /// inverse 2×2 linear canvas transform `M^{-1}` (`[hypot(m1, m3), hypot(m0, m2)] / |det M|`).
    /// Normalizes columns before evaluating `sin_theta` and the inverse column norms so extreme
    /// cumulative scales (e.g. `1e±160`) never underflow or overflow intermediate products, while
    /// singular, nearly collinear, or non-finite matrices return `None`.
    pub(crate) fn inverse_axis_scale(m: [f64; 4]) -> Option<[f64; 2]> {
        let col0 = m[0].hypot(m[1]);
        let col1 = m[2].hypot(m[3]);
        if !col0.is_finite() || !col1.is_finite() || col0 <= 0.0 || col1 <= 0.0 {
            return None;
        }
        let (u0, u1) = (m[0] / col0, m[1] / col0);
        let (v0, v1) = (m[2] / col1, m[3] / col1);
        let sin_theta = (u0 * v1 - u1 * v0).abs();
        if !sin_theta.is_finite() || sin_theta <= 1e-12 {
            return None;
        }
        let sx = (u1 / col1).hypot(v1 / col0) / sin_theta;
        let sy = (u0 / col1).hypot(v0 / col0) / sin_theta;
        (sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0).then_some([sx, sy])
    }

    /// Sets the opening resample transform baseline for a reopened Edit Contents child document,
    /// updating its initial snapshot and current state before any edits occur.
    pub(crate) fn set_initial_resample_scale(&mut self, scale: [f64; 4]) {
        self.initial_resample_scale = scale;
        self.resample_scale = scale;
        self.saved_resample_scale = scale;
        for snap in &mut self.snapshots {
            snap.resample_scale = scale;
        }
        self.state_resample_scale.clear();
    }

    /// The resample transform recorded for history state `id`, or [`Self::initial_resample_scale`]
    /// if that state predates any resample change.
    pub(crate) fn resample_scale_for(&self, id: u64) -> [f64; 4] {
        self.state_resample_scale.iter().find(|(kept, _)| *kept == id).map_or(self.initial_resample_scale, |(_, scale)| *scale)
    }

    /// Updates [`Self::resample_scale`] through a canvas geometry map by composing the 2×2 linear
    /// part (`a * current` in [`photocraft_geom::Affine::mul`] convention): pure translations leave
    /// it unchanged, flips and rotations preserve pixel density and compose invertibly, and
    /// resampling scales it.
    pub(crate) fn apply_canvas_scale(&mut self, a: &photocraft_geom::Affine) {
        let [s0, s1, s2, s3] = self.resample_scale;
        let [a0, a1, a2, a3, ..] = a.m;
        let next = [a0 * s0 + a2 * s1, a1 * s0 + a3 * s1, a0 * s2 + a2 * s3, a1 * s2 + a3 * s3];
        if next.iter().all(|v| v.is_finite()) && Self::inverse_axis_scale(next).is_some() {
            self.resample_scale = next;
        }
    }

    /// Restores any pre-action per-state resample scale entries that temporary action steps pruned
    /// before history consolidation rebuilds from the pre-action history.
    pub(crate) fn restore_pre_action_scales(&mut self, entries: &[(u64, [f64; 4])]) {
        for &(id, scale) in entries {
            if !self.state_resample_scale.iter().any(|(kept, _)| *kept == id) {
                self.state_resample_scale.push((id, scale));
            }
        }
    }

    /// Records `before` on state `from` and the current [`Self::resample_scale`] on the current
    /// history state, pruning states no longer kept by history.
    pub(crate) fn record_resample_scale(&mut self, from: Option<u64>, before: [f64; 4]) {
        let after = self.resample_scale;
        if self.state_resample_scale.is_empty() && before == self.initial_resample_scale && after == self.initial_resample_scale {
            return;
        }
        let held: std::collections::HashSet<u64> = self.history.kept_ids().collect();
        self.state_resample_scale.retain(|(id, _)| held.contains(id));
        let to = self.history.row_id(self.history.past_len());
        for (id, scale) in [(from, before), (to, after)] {
            let Some(id) = id else { continue };
            match self.state_resample_scale.iter_mut().find(|(kept, _)| *kept == id) {
                Some(entry) => entry.1 = scale,
                None => self.state_resample_scale.push((id, scale)),
            }
        }
    }

    /// Restores [`Self::resample_scale`] for the current history state after Undo, Redo, rollback,
    /// deleting the current state, or a History panel jump.
    pub(crate) fn restore_resample_scale(&mut self) {
        if self.state_resample_scale.is_empty() {
            self.resample_scale = self.initial_resample_scale;
            return;
        }
        let Some(current) = self.history.row_id(self.history.past_len()) else { return };
        self.resample_scale = self.resample_scale_for(current);
    }
    /// The active layer, if any.
    pub fn active_layer(&self) -> Option<LayerId> {
        self.inputs.active_layer
    }
    /// Set the active layer and invalidate the held ordered selection. Another layer starts on its mask, not on an
    /// adjustment layer's icon (#18822).
    pub fn set_active_layer(&mut self, active: Option<LayerId>) {
        if self.inputs.active_layer != active {
            self.selected_cache.0.take();
            self.inputs.active_layer = active;
            self.channel_view.adjustment_icon = None;
        }
    }
    /// The raw selection in selection order.
    pub fn selection(&self) -> &[LayerId] {
        &self.inputs.selected_layers
    }
    /// Mutate the raw selection, invalidating the held ordered selection before access.
    pub fn selection_mut(&mut self) -> &mut Vec<LayerId> {
        self.selected_cache.0.take();
        &mut self.inputs.selected_layers
    }
    /// Selected layers in bottom-to-top document order, including the active layer.
    /// Missing IDs are skipped; if the active layer is not in the raw selection, only it is used.
    /// The first read after a mutation builds the held slice; later reads reuse it.
    pub fn selected_layers(&self) -> &[LayerId] {
        self.selected_cache.0.get_or_init(|| selected_in(&self.inputs.doc, self.inputs.active_layer, &self.inputs.selected_layers))
    }
    pub fn is_layer_selected(&self, id: LayerId) -> bool {
        self.active_layer == Some(id) || (self.active_layer.is_some_and(|a| self.selected_layers.contains(&a)) && self.selected_layers.contains(&id))
    }
    pub fn is_dirty(&self) -> bool {
        self.file_in_question || !self.at_saved_revision()
    }
    /// The file a Save that names none may write.
    pub fn file_to_save(&self) -> Option<&str> {
        self.path.as_deref().filter(|_| !self.file_in_question)
    }
    /// Whether nothing was edited since the last save, also while the file is in question.
    pub fn at_saved_revision(&self) -> bool {
        self.revision == self.saved_revision
    }
    /// Whether the step from `before` to the current document leaves a clean document clean:
    /// it changed nothing but the selection (#6865). Making, changing or dropping a selection
    /// (marquee, lasso, Magic Wand, Quick / Object Selection, Select › …) is a history step but
    /// not an edit, so it neither marks the file modified nor makes closing ask to save.
    pub(crate) fn keeps_clean(&self, before: &Document) -> bool {
        self.at_saved_revision() && crate::damage::selection_only_change(before, &self.doc)
    }
    /// Damage since `revision`, or `None` when a revision is missing or has unknown damage.
    pub fn damage_since(&self, revision: u64) -> Option<photocraft_geom::Rect> {
        if revision == self.revision {
            return Some(photocraft_geom::Rect::EMPTY);
        }
        let mut at = revision;
        let mut total = photocraft_geom::Rect::EMPTY;
        for &(from, to, damage) in &self.damage_log {
            if to <= at {
                continue;
            }
            if from > at || to > self.revision {
                return None;
            }
            let damage = damage?;
            total = if total.is_empty() {
                damage
            } else if damage.is_empty() {
                total
            } else {
                total.union(&damage)
            };
            at = to;
            if at == self.revision {
                return Some(total);
            }
        }
        None
    }

    fn record_damage_span(&mut self, from: u64, to: u64, damage: Option<photocraft_geom::Rect>) {
        while self.damage_log.back().is_some_and(|(_, end, _)| *end > from) {
            self.damage_log.pop_back();
        }
        const MAX_SPANS: usize = 64;
        if self.damage_log.len() == MAX_SPANS {
            self.damage_log.pop_front();
        }
        self.damage_log.push_back((from, to, damage));
    }

    /// Record the current revision conservatively until its damage has been determined.
    pub fn record_unknown_damage(&mut self) {
        self.last_damage = None;
        self.record_damage_span(self.revision.saturating_sub(1), self.revision, None);
    }

    /// Record the latest revision or command span after its damage has been determined.
    pub fn record_damage(&mut self) {
        // Keep the effect reach at the time of the edit: later pixel-neutral revisions can
        // change which effects are visible without changing this already-painted damage.
        // The existing growth walk is recursive, so refuse a bounded answer on hostile depth.
        fn bounded(layers: &[photocraft_doc::Layer], depth: usize) -> bool {
            depth < 256 && layers.iter().all(|layer| layer.children().is_none_or(|children| bounded(children, depth + 1)))
        }
        let damage = self.last_damage.and_then(|r| {
            if r.is_empty() {
                Some(r)
            } else if bounded(&self.doc.layers, 0) {
                Some(crate::damage::grow_by_effects(&self.doc, r))
            } else {
                None
            }
        });
        self.record_damage_span(self.damage_from(), self.revision, damage);
    }

    /// The revision [`DocState::last_damage`] is measured from: the revision before the command
    /// that made it, or the previous revision. A canvas that showed any revision from this one
    /// up to (not including) `revision` needs only `last_damage` redrawn.
    pub fn damage_from(&self) -> u64 {
        match self.damage_span {
            Some((from, to)) if to == self.revision => from,
            _ => self.revision.saturating_sub(1),
        }
    }
    /// Move to the next revision; `keep_clean` (from [`Self::keeps_clean`]) moves the saved
    /// revision with it.
    pub(crate) fn bump_revision(&mut self, keep_clean: bool) {
        self.revision += 1;
        self.record_unknown_damage();
        if keep_clean {
            self.saved_revision = self.revision;
        }
    }
    /// The revision without the changes that leave the document as it is (a layer selection, a type layer redrawn for
    /// its font): it differs between two readings only when the document, or a view setting saved with it, changed in
    /// between, with a history state or without one (a new timeline, Content Credentials).
    pub fn document_revision(&self) -> u64 {
        self.revision.wrapping_sub(self.quiet_revision)
    }
    /// Move to the next revision for a change of the layer selection, which is not an edit:
    /// readers keyed on the revision follow it, a clean document stays clean, and no pixels need
    /// drawing again.
    pub(crate) fn bump_selection_revision(&mut self) {
        self.quiet_revision += 1;
        self.bump_revision(self.at_saved_revision());
        self.last_damage = Some(photocraft_geom::Rect::EMPTY);
        self.record_damage();
    }
    /// Move to the next revision for a view-only change (channel eyes, a history state deleted,
    /// Layers panel isolation): readers keyed on the revision follow it, pixel caches ignore it
    /// through `view_revision`, and no pixels need drawing again. `keep_clean` as for
    /// [`Self::bump_revision`].
    pub(crate) fn bump_view_revision(&mut self, keep_clean: bool) {
        self.view_revision += 1;
        self.bump_revision(keep_clean);
        self.last_damage = Some(photocraft_geom::Rect::EMPTY);
        self.record_damage();
    }
    /// The next revision after a move to another history state. `view_only`: the two states share
    /// one document (a step that edited only the Color Samplers), so only the view moved.
    pub(crate) fn finish_history_move(&mut self, view_only: bool, keep_clean: bool, damage: Option<photocraft_geom::Rect>) {
        if view_only {
            self.bump_view_revision(self.at_saved_revision());
        } else {
            self.bump_revision(keep_clean);
            self.last_damage = damage;
            self.record_damage();
        }
    }
    /// The targeted layers, as history stores them with each state.
    pub(crate) fn layer_target(&self) -> LayerTarget {
        LayerTarget { active: self.active_layer, selected: self.selected_layers.clone() }
    }
}

fn next_snapshots_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A brush preset the shell refers to by name and occurrence, kept on that preset while the library is edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowedPreset {
    /// The name and occurrence it was noted under.
    pub noted: (String, usize),
    /// Its name and occurrence now; `None` once the preset is gone.
    pub now: Option<(String, usize)>,
}

/// App-wide tool state that commands read (foreground colour, brush…).
#[derive(Clone, Debug)]
pub struct ToolState {
    pub foreground: [f32; 4],
    pub background: [f32; 4],
    /// Tracked, so a view that shows the brush keys on its revision: every write through `&mut` moves it.
    pub brush: craft_tracked::Tracked<photocraft_paint::BrushSettings>,
    /// Brush presets (built-ins plus user presets; see `brush.presets.*`), tracked as the brush is.
    pub presets: craft_tracked::Tracked<Arc<Vec<photocraft_paint::BrushPreset>>>,
    /// Bumped whenever `presets` changes ([`PresetStoreExt::brush_presets_changed`](crate::preset_store::PresetStoreExt::brush_presets_changed)); the preset store
    /// syncs when it moves.
    pub presets_rev: u64,
    /// Mixer Brush paint carried between strokes.
    pub mixer: photocraft_paint::mixer::MixerState,
    /// The coalescing key of the running `tools.setBrush` gesture and the brush before it, so the
    /// gesture journals as one call ([`brush_cmds::coalesce_journal`]).
    pub brush_gesture: Option<(String, photocraft_paint::BrushSettings)>,
    /// Name of the preset the current brush was last picked from. Kept across later edits (the
    /// preset stays "the current brush" so `brush.presets.update` can overwrite it); cleared when
    /// the brush is reset or the preset is gone.
    pub current_preset: Option<String>,
    /// The presets the other tools' brushes were picked from, by tool (the shell's name for it):
    /// a tool switch puts `current_preset` aside here and takes the incoming tool's back (#9014).
    /// Renames and deletes keep them in step with the library like `current_preset`
    /// ([`Self::rename_preset_refs`], [`Self::forget_missing_presets`]). Each is the tool, the
    /// preset's name and which of the presets of that name it is, as `current_preset_occurrence`.
    pub tool_presets: Vec<(String, String, usize)>,
    /// The presets of the shell's recently used brushes: library edits keep the ones that share a name on their own
    /// preset, as `tool_presets`, and the shell takes the result over. A rename adds the preset when it is not here, and
    /// so does a deletion that leaves no preset of its name, so a view's selection of it ends.
    pub followed_presets: Vec<FollowedPreset>,
    /// The pattern of the preset picked last, when it was saved with Include Pattern: the shell takes it after the
    /// command and gives it to the Pattern Stamp if that is the active tool (#28230). A later pick of a preset without
    /// a pattern, or whose pattern the library no longer has, keeps it pending, so a script that picks several presets
    /// in one command ends with the last pattern the library has.
    pub picked_pattern: Option<String>,
    /// The Eraser mode of the preset picked last that has one, for the shell to take as `picked_pattern` (#28241).
    pub picked_eraser_mode: Option<photocraft_paint::PresetEraserMode>,
    /// Picks still pending named both Eraser modes, so the mode changed on the way to `picked_eraser_mode`, even when
    /// that is the mode the Eraser already has (#28241).
    pub picked_eraser_mode_switched: bool,
    /// Which case-insensitive name match was picked. Commands given only a name pick the first.
    pub current_preset_occurrence: usize,
    /// The remembered group (None for a factory brush) and occurrence within it,
    /// waiting for the asynchronously loaded library.
    pub pending_preset_entry: Option<(Option<String>, usize)>,
    /// Bumped whenever `brush` or `current_preset` changes ([`ToolState::brush_changed`]). The
    /// last-brush persistence watches it instead of comparing the brush itself, so an unchanged
    /// brush costs a counter compare per frame, not a clone and serialise.
    pub brush_rev: u64,
    /// The revision whose value is in `Preferences::last_brush` (a restored one counts as saved):
    /// [`brush_rev`](Self::brush_rev) == `brush_saved_rev` means there is nothing new to write.
    pub brush_saved_rev: u64,
    /// A layer mask is the edit target ([`ToolState::target_mask`]).
    pub mask_targeted: bool,
    /// One alpha channel, spot channel or ink is using the layer-mask swatch pair without targeting a layer mask.
    pub alpha_swatches: bool,
    /// The foreground/background pair of the edit target that isn't current: the layer pixels'
    /// colours while a mask is targeted, the mask's while the pixels are (#2166).
    pub other_colors: [[f32; 4]; 2],
    /// Colours picked as CMYK, newest last: the sRGB colour that stands for them and the ink
    /// values chosen. The tool colours are stored as sRGB, and an sRGB round trip does not give
    /// back what was typed (100/0/0/0 cyan is outside sRGB), so a CMYK document is filled with
    /// the inks the person picked (#4196). Matched by colour, so it follows a swap, a reset or a
    /// mask pair without bookkeeping.
    pub cmyk_picks: Vec<([f32; 3], [f32; 4])>,
    /// CMYK ink associations for the current foreground/background pair
    /// and the alternate pair used while targeting masks.
    /// Each association also records its RGB stand-in.
    pub cmyk_roles: CmykRoles,
    /// The model values the current foreground (0) and background (1) were picked as, with their RGB: black keeps its
    /// hue and saturation across a reopen of the picker while its RGB is unchanged (#19690), and a colour picked in a
    /// Lab document keeps its L, a and b (#19720).
    pub model_roles: RolePair,
    /// [`model_roles`](Self::model_roles) of [`other_colors`](Self::other_colors), so a visit to a mask keeps them.
    pub other_model_roles: RolePair,
    /// The active document is in Quick Mask ([`ToolState::quick_mask`]).
    pub quick_mask_on: bool,
    /// The pair Quick Mask put aside, with its CMYK roles: the Quick Mask pair outside Quick
    /// Mask, the pixel (or layer mask) pair inside it (#17490).
    pub quick_mask_aside: ([[f32; 4]; 2], CmykPair),
    /// The [`model_roles`](Self::model_roles) of [`quick_mask_aside`](Self::quick_mask_aside).
    pub quick_mask_aside_models: [Option<RoleValues>; 2],
    /// Every ink of the active document is targeted, and there are two or more ([`ToolState::several_channels`]).
    pub several_on: bool,
    /// The pair that isn't current of the two that switch with `several_on`, with its CMYK roles:
    /// the several-channels pair while it is off, the pixel pair while it is on (#28469).
    pub several_aside: ([[f32; 4]; 2], CmykPair),
    /// The [`model_roles`](Self::model_roles) of [`several_aside`](Self::several_aside).
    pub several_aside_models: [Option<RoleValues>; 2],
    /// How many "Sampled Brush N" defaults Define Brush Preset stored in this session, which gives the next N. Deleting
    /// or renaming those presets doesn't lower it, and is not saved to settings (#18228).
    pub sampled_brushes: u32,
}

/// The colour model a role's kept values ([`ToolState::model_roles`]) are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleModel {
    /// H 0..360, S and B 0..100.
    Hsb,
    /// L 0..100, a and b -128..127.
    Lab,
}

/// A role's RGB, and the model and values it was picked as ([`ToolState::model_roles`]).
pub type RoleValues = ([f32; 3], RoleModel, [f32; 3]);
/// The values one foreground/background pair was picked as.
pub type RolePair = [Option<RoleValues>; 2];

/// Native CMYK inks associated with each color role.
pub type CmykRoles = [CmykPair; 2];
/// Native CMYK inks of one foreground/background pair.
pub type CmykPair = [Option<([f32; 3], [f32; 4])>; 2];
impl ToolState {
    /// How many CMYK picks are remembered.
    pub const CMYK_PICKS: usize = 8;

    /// Remember that sRGB colour `rgb` was picked as the inks `cmyk` (each 0..1).
    pub fn remember_cmyk(&mut self, rgb: [f32; 3], cmyk: [f32; 4]) {
        self.cmyk_picks.retain(|(c, _)| *c != rgb);
        self.cmyk_picks.push((rgb, cmyk));
        let extra = self.cmyk_picks.len().saturating_sub(Self::CMYK_PICKS);
        self.cmyk_picks.drain(..extra);
    }

    /// The inks `rgb` was picked as, if it was picked as CMYK.
    pub fn picked_cmyk(&self, rgb: [f32; 3]) -> Option<[f32; 4]> {
        self.cmyk_picks.iter().rev().find(|(c, _)| *c == rgb).map(|(_, k)| *k)
    }

    /// Store the native inks for the current foreground (0) or background (1).
    pub fn remember_role_cmyk(&mut self, role: usize, inks: [f32; 4]) {
        let color = if role == 0 { self.foreground } else { self.background };
        self.cmyk_roles[0][role] = Some(([color[0], color[1], color[2]], inks));
    }

    /// Return native inks only while their associated RGB still matches.
    pub fn picked_role_cmyk(&self, role: usize) -> Option<[f32; 4]> {
        let color = if role == 0 { self.foreground } else { self.background };
        let rgb = [color[0], color[1], color[2]];
        self.cmyk_roles[0][role].filter(|(stored_rgb, _)| *stored_rgb == rgb).map(|(_, inks)| inks)
    }

    /// Clear an association when its colour is explicitly replaced.
    pub fn clear_role_cmyk(&mut self, role: usize) {
        self.cmyk_roles[0][role] = None;
    }

    /// Store the `model` values the current foreground (0) or background (1) was picked as.
    pub fn remember_role_model(&mut self, role: usize, model: RoleModel, values: [f32; 3]) {
        let color = if role == 0 { self.foreground } else { self.background };
        self.model_roles[role] = Some(([color[0], color[1], color[2]], model, values));
    }

    /// The model and values a role was picked as, only while its RGB still matches.
    pub fn picked_role_model(&self, role: usize) -> Option<(RoleModel, [f32; 3])> {
        let color = if role == 0 { self.foreground } else { self.background };
        self.model_roles[role].filter(|(rgb, ..)| *rgb == [color[0], color[1], color[2]]).map(|(_, model, values)| (model, values))
    }

    /// Resolve an explicitly supplied RGB colour only when its native inks
    /// are unambiguous. Never choose arbitrarily between two different
    /// foreground/background separations with the same displayed RGB.
    pub fn matching_cmyk(&self, rgb: [f32; 3]) -> Option<[f32; 4]> {
        let foreground = [self.foreground[0], self.foreground[1], self.foreground[2]] == rgb;
        let background = [self.background[0], self.background[1], self.background[2]] == rgb;

        match (foreground, background) {
            (true, true) => {
                let a = self.picked_role_cmyk(0);
                let b = self.picked_role_cmyk(1);
                if a == b { a } else { None }
            }
            (true, false) => self.picked_role_cmyk(0),
            (false, true) => self.picked_role_cmyk(1),
            (false, false) => self.picked_cmyk(rgb),
        }
    }
    /// Photoshop's colour pair for a layer mask that has none yet: white foreground, black
    /// background (reveal-paint first).
    pub const MASK_COLORS: [[f32; 4]; 2] = [[1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]];

    /// The pixel colour pair a fresh session starts with: black foreground, white background.
    pub const PIXEL_COLORS: [[f32; 4]; 2] = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]];

    /// The swatches as `Preferences::tool_colors` keeps them: the pixel pair, the mask pair and the CMYK picks.
    pub fn saved_colors(pairs: [[[f32; 4]; 2]; 2], cmyk_picks: &[([f32; 3], [f32; 4])]) -> serde_json::Value {
        let [[foreground, background], [mask_foreground, mask_background]] = pairs;
        serde_json::json!({
            "foreground": foreground, "background": background,
            "maskForeground": mask_foreground, "maskBackground": mask_background,
            "cmykPicks": cmyk_picks,
        })
    }

    /// Note that `brush` or `current_preset` changed. Every setter of either (commands and the
    /// shell's tool-switch paths) calls this; the last-brush persistence only serialises when the
    /// revision has moved since the stored value ([`Self::brush_saved_rev`]).
    pub fn brush_changed(&mut self) {
        self.brush_rev = self.brush_rev.wrapping_add(1);
    }

    /// Preset `old` is now called `new`: the current brush and the other tools' brushes picked
    /// from it follow the new name.
    pub fn rename_preset_refs(&mut self, old: &str, new: &str) {
        for (_, name, _) in self.tool_presets.iter_mut().filter(|(_, n, _)| n.eq_ignore_ascii_case(old)) {
            *name = new.to_string();
        }
        if self.current_preset.as_ref().is_some_and(|c| c.eq_ignore_ascii_case(old)) {
            self.current_preset = Some(new.to_string());
            self.brush_changed();
        }
    }

    /// The only preset called `old` is now called `new`: the shell learns the new name whether it followed the preset
    /// or not, because a view may have it selected. [`preserve_selection`](crate::brush_preset_cmds::preserve_selection)
    /// follows the presets that share a name.
    pub(crate) fn follow_rename(&mut self, old: &str, new: &str) {
        let mut known = false;
        for followed in &mut self.followed_presets {
            if let Some((name, _)) = followed.now.as_mut().filter(|(name, _)| name.eq_ignore_ascii_case(old)) {
                *name = new.to_owned();
                known = true;
            }
            known |= followed.noted.0 == old;
        }
        if !known {
            self.followed_presets.push(FollowedPreset { noted: (old.to_owned(), 0), now: Some((new.to_owned(), 0)) });
        }
    }

    /// After presets were deleted: a brush picked from one no longer comes from a preset, so a
    /// later preset of the same name is not taken for it.
    pub fn forget_missing_presets(&mut self) {
        let presets = &self.presets;
        let exists = |n: &str| presets.iter().any(|p| p.name.eq_ignore_ascii_case(n));
        self.tool_presets.retain(|(_, n, _)| exists(n));
        for followed in self.followed_presets.iter_mut().filter(|f| f.now.as_ref().is_some_and(|(n, _)| !exists(n))) {
            followed.now = None;
        }
        if self.current_preset.as_deref().is_some_and(|c| !exists(c)) {
            self.current_preset = None;
            // The remembered brush names the preset it was picked from: the name went away.
            self.brush_changed();
        }
    }

    /// Whether the current target uses the swatches that layer masks and a single alpha channel, spot channel or ink share.
    pub fn mask_swatches_active(&self) -> bool {
        self.mask_targeted || self.alpha_swatches
    }

    /// Switch the layer-mask target. Returns whether it changed.
    pub fn target_mask(&mut self, mask: bool) -> bool {
        let changed = self.mask_targeted != mask;
        self.target_mask_with_alpha(mask, self.alpha_swatches);
        changed
    }

    /// Switch swatch banks atomically when the channel target and layer-mask target change together.
    pub(crate) fn target_mask_with_alpha(&mut self, mask: bool, alpha: bool) {
        let was_mask_swatches = self.mask_swatches_active();
        self.mask_targeted = mask;
        self.alpha_swatches = alpha;
        if self.mask_swatches_active() == was_mask_swatches {
            return;
        }
        // With every ink targeted or in Quick Mask the pixel or mask pair is the one put aside; the current pair stays.
        if self.several_on || self.quick_mask_on {
            let ((pair, roles), models) = if self.several_on {
                (&mut self.several_aside, &mut self.several_aside_models)
            } else {
                (&mut self.quick_mask_aside, &mut self.quick_mask_aside_models)
            };
            std::mem::swap(&mut self.other_colors, pair);
            std::mem::swap(&mut self.cmyk_roles[1], roles);
            std::mem::swap(&mut self.other_model_roles, models);
            return;
        }
        std::mem::swap(&mut self.model_roles, &mut self.other_model_roles);
        self.cmyk_roles.swap(0, 1);
        let [fg, bg] = std::mem::replace(&mut self.other_colors, [self.foreground, self.background]);
        self.foreground = fg;
        self.background = bg;
    }

    /// Enter or leave Quick Mask. As in the reference application, Quick Mask keeps its own
    /// app-wide foreground/background pair (white / black until one is picked): entering puts
    /// the current pair aside and brings the Quick Mask pair back, leaving restores the pair
    /// unchanged (#17490). Not kept between sessions. Returns whether the state changed.
    pub fn quick_mask(&mut self, on: bool) -> bool {
        if self.quick_mask_on == on {
            return false;
        }
        self.quick_mask_on = on;
        std::mem::swap(&mut self.model_roles, &mut self.quick_mask_aside_models);
        let (pair, roles) = &mut self.quick_mask_aside;
        std::mem::swap(&mut self.foreground, &mut pair[0]);
        std::mem::swap(&mut self.background, &mut pair[1]);
        std::mem::swap(&mut self.cmyk_roles[0], roles);
        true
    }

    /// Every ink of the active document became the target, or stopped being it. As in the reference
    /// application, two or more targeted inks have an app-wide foreground/background pair of their
    /// own (black / white until one is picked), apart from the pixel pair and from the one a single
    /// channel uses (#28469). Not kept between sessions. Returns whether the state changed.
    pub fn several_channels(&mut self, on: bool) -> bool {
        if self.several_on == on {
            return false;
        }
        self.several_on = on;
        // Quick Mask's pair stays the current one; the switch happens in the pair it put aside.
        if self.quick_mask_on {
            std::mem::swap(&mut self.several_aside, &mut self.quick_mask_aside);
            std::mem::swap(&mut self.several_aside_models, &mut self.quick_mask_aside_models);
            return true;
        }
        std::mem::swap(&mut self.model_roles, &mut self.several_aside_models);
        let (pair, roles) = &mut self.several_aside;
        std::mem::swap(&mut self.foreground, &mut pair[0]);
        std::mem::swap(&mut self.background, &mut pair[1]);
        std::mem::swap(&mut self.cmyk_roles[0], roles);
        true
    }

    /// Whether the current swatches are kept for this session only: the Quick Mask pair, or the one
    /// of every ink together. [`outer_pair`](Self::outer_pair) is then the pair that is stored.
    pub fn session_pair_shown(&self) -> bool {
        self.quick_mask_on || self.several_on
    }

    /// The pixel or mask pair and its CMYK roles, also while Quick Mask or every ink together
    /// ([`session_pair_shown`](Self::session_pair_shown)) put it aside, for what stores the swatches.
    pub fn outer_pair(&self) -> ([[f32; 4]; 2], CmykPair) {
        if self.several_on {
            return self.several_aside;
        }
        if self.quick_mask_on { self.quick_mask_aside } else { ([self.foreground, self.background], self.cmyk_roles[0]) }
    }
}

impl Default for ToolState {
    fn default() -> Self {
        Self {
            foreground: Self::PIXEL_COLORS[0],
            background: Self::PIXEL_COLORS[1],
            // Photoshop's Brush tool starts at 10 % Smoothing.
            brush: craft_tracked::Tracked::new(photocraft_paint::BrushSettings {
                smoothing: photocraft_paint::brush::Smoothing { amount: 0.1, ..Default::default() },
                ..Default::default()
            }),
            presets: craft_tracked::Tracked::new(photocraft_paint::presets::builtin_shared()),
            presets_rev: 0,
            mixer: Default::default(),
            brush_gesture: None,
            current_preset: None,
            tool_presets: Vec::new(),
            followed_presets: Vec::new(),
            picked_pattern: None,
            picked_eraser_mode: None,
            picked_eraser_mode_switched: false,
            current_preset_occurrence: 0,
            pending_preset_entry: None,
            brush_rev: 0,
            brush_saved_rev: 0,
            mask_targeted: false,
            alpha_swatches: false,
            other_colors: Self::MASK_COLORS,
            cmyk_picks: Vec::new(),
            cmyk_roles: [[None; 2]; 2],
            model_roles: [None; 2],
            other_model_roles: [None; 2],
            quick_mask_on: false,
            quick_mask_aside: (Self::MASK_COLORS, [None; 2]),
            quick_mask_aside_models: [None; 2],
            several_on: false,
            several_aside: (Self::PIXEL_COLORS, [None; 2]),
            several_aside_models: [None; 2],
            sampled_brushes: 0,
        }
    }
}

/// Layer › Layer Style › Copy Layer Style: the effects and the Blending Options, as Photoshop
/// copies them (Paste Layer Style puts them all on each target).
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct CopiedStyle {
    pub effects: photocraft_doc::Effects,
    pub blend: photocraft_color::BlendMode,
    /// The layer opacity set by Paste Layer Style.
    pub opacity: f32,
    pub fill: f32,
    pub advanced: photocraft_doc::AdvancedBlending,
    pub blend_if: photocraft_doc::BlendIf,
    pub excluded_channels: u32,
    /// The colour mode it was copied in: Blend If's channel ranges and the channel restrictions
    /// only carry over to a document in the same mode.
    pub mode: photocraft_color::ColorMode,
    /// The patterns its effects use (texture, pattern overlay, pattern stroke): Paste Layer Style
    /// adds the ones the target document lacks, so the effects there still find them.
    pub patterns: Vec<photocraft_doc::Pattern>,
    /// The resolution of the document it was copied in: Paste Layer Style keeps the printed size of the effects.
    pub resolution_dpi: f32,
}

/// Copy Shape Attributes (#18487): a shape layer's fill and stroke, each `None` when it had none (pasting that
/// clears the target's), and the document patterns they refer to, which a paste into another document brings along.
#[derive(Clone, Debug)]
pub struct CopiedShapeAttributes {
    pub fill: Option<photocraft_doc::Fill>,
    pub stroke: Option<photocraft_doc::ShapeStroke>,
    pub patterns: Vec<photocraft_doc::Pattern>,
}

/// The commands whose [`Session::precheck`] is complete: it accepts what `execute` does (Free
/// Transform applies its box before these, and only when they will run), but for the group
/// nesting limit ([`photocraft_doc::MAX_GROUP_DEPTH`]): grouping layers already that deep is
/// refused only as the edit is made. Layer via Copy and
/// Cut aren't: whether they have anything to copy (a selection over transparent pixels, a group
/// or fill layer) is known only when they run.
pub const PRECHECKED: &[&str] = &["layer.new.layer", "layer.new.group", "layer.new.groupFromLayers", "layer.new.layerFromBackground"];

/// The selected layers of `doc` whose active layer is `active` and whose selection set is `selected`, in bottom-to-top
/// order ([`DocState::selected_layers`]), taken from the document's layer index rather than a walk, for a reader that holds the document without its editing state.
pub fn selected_in(doc: &Document, active: Option<LayerId>, selected: &[LayerId]) -> Vec<LayerId> {
    let Some(active) = active else { return Vec::new() };
    let set: &[LayerId] = if selected.contains(&active) { selected } else { std::slice::from_ref(&active) };
    // Paths from the document's layer index order layers as the walk does (depth-first, bottom-to-top).
    let index = doc.layers.index();
    let mut ids: Vec<LayerId> = set.iter().copied().filter(|id| index.path(*id).is_some()).collect();
    ids.sort_unstable_by(|a, b| index.path(*a).cmp(&index.path(*b)));
    ids.dedup();
    ids
}

#[cfg(test)]
#[path = "ink_channel_color_pair_tests.rs"]
mod ink_channel_color_pair_tests;
#[cfg(test)]
#[path = "quick_mask_swatch_pair_tests.rs"]
mod quick_mask_swatch_pair_tests;

#[cfg(test)]
mod selected_tests {
    use super::selected_in;
    use photocraft_doc::{ColorMode, Document, Layer, LayerId, PixelFormat, SampleType, Size};

    fn raster(name: &str) -> Layer {
        Layer::raster(name, PixelFormat::RGBA8)
    }

    /// The answer before the layer index: filter the depth-first walk by the selection set.
    fn by_walk(doc: &Document, active: Option<LayerId>, selected: &[LayerId]) -> Vec<LayerId> {
        let Some(active) = active else { return Vec::new() };
        let set: &[LayerId] = if selected.contains(&active) { selected } else { std::slice::from_ref(&active) };
        doc.walk().into_iter().map(|(_, _, l)| l.id).filter(|id| set.contains(id)).collect()
    }

    /// `a`, group `g` (`b`, group `h` (`c`), `d`), `e`: nested groups mixed with root layers.
    fn mixed() -> (Document, Vec<LayerId>) {
        let mut doc = Document::new("t", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
        let (a, b, c, d, e) = (raster("a"), raster("b"), raster("c"), raster("d"), raster("e"));
        let h = Layer::group("h", vec![c.clone()]);
        let g = Layer::group("g", vec![b.clone(), h.clone(), d.clone()]);
        let ids = [&a, &g, &b, &h, &c, &d, &e].map(|l| l.id).to_vec();
        doc.layers = vec![a, g, e].into();
        (doc, ids)
    }

    #[test]
    fn held_selection_tracks_mutations_and_reuses_storage() {
        use super::DocState;
        use std::sync::Arc;
        let (doc, ids) = mixed();
        let mut st = DocState::new(doc, None);
        st.set_active_layer(Some(ids[0]));
        *st.selection_mut() = vec![ids[6], ids[0], ids[6], LayerId::fresh()];
        assert_eq!(st.selected_layers(), &[ids[0], ids[6]]);
        let ptr = st.selected_layers().as_ptr();
        let serial = st.doc.layers.index().serial();
        st.set_active_layer(Some(ids[0]));
        assert_eq!(st.selected_layers().as_ptr(), ptr, "setting the same active layer keeps the cache");
        for _ in 0..100 {
            assert_eq!(st.selected_layers().as_ptr(), ptr);
            assert_eq!(st.doc.layers.index().serial(), serial);
        }
        Arc::make_mut(st.doc_mut()).shift(ids[6], -2);
        assert_eq!(st.selected_layers(), &[ids[6], ids[0]]);
        Arc::make_mut(st.doc_mut()).remove(ids[6]);
        assert_eq!(st.selected_layers(), &[ids[0]]);
        st.set_active_layer(Some(ids[4]));
        assert_eq!(st.selected_layers(), &[ids[4]]);
        st.set_active_layer(None);
        assert!(st.selected_layers().is_empty());
        let (replacement, other) = mixed();
        *st.doc_mut() = Arc::new(replacement);
        st.set_active_layer(Some(other[6]));
        *st.selection_mut() = vec![other[6], other[0]];
        assert_eq!(st.selected_layers(), &[other[0], other[6]]);
    }

    #[test]
    fn selection_order_matches_the_walk_through_edits() {
        let (mut doc, ids) = mixed();
        let stale = LayerId::fresh();
        let sets: Vec<Vec<LayerId>> =
            vec![vec![ids[6], ids[4], ids[0]], vec![ids[5], ids[2], ids[1], ids[3]], vec![ids[4], ids[4], ids[0], stale], vec![ids[0]], vec![]];
        let check = |doc: &Document| {
            let first = doc.layers.index().serial();
            for set in &sets {
                for active in [None, Some(ids[0]), Some(ids[4]), Some(ids[6]), Some(stale)] {
                    assert_eq!(selected_in(doc, active, set), by_walk(doc, active, set));
                }
            }
            assert_eq!(doc.layers.index().serial(), first, "no rebuild while the document is unchanged");
        };
        check(&doc);
        // Reorder: move `e` to the bottom, then a layer inside a group.
        doc.shift(ids[6], -2);
        check(&doc);
        doc.shift(ids[5], -1);
        check(&doc);
        // Add and delete.
        doc.insert_above(Some(ids[4]), raster("new"));
        check(&doc);
        doc.remove(ids[3]);
        check(&doc);
        assert_eq!(selected_in(&doc, Some(ids[0]), &[ids[0], ids[3], ids[4]]), vec![ids[0]], "deleted layers are skipped");
    }
}

#[cfg(test)]
mod cmyk_same_rgb_diagnostic_tests {
    use serde_json::json;

    #[test]
    fn foreground_and_background_keep_distinct_inks_with_same_rgb() {
        let mut s = crate::session();

        let foreground = [0.0, 0.0, 0.0, 1.0];
        let background = [0.5, 0.5, 0.5, 1.0];

        s.execute(
            "tools.setColors",
            json!({
                "foreground": "#000000",
                "background": "#000000",
                "foregroundCmyk": foreground,
                "backgroundCmyk": background
            }),
        )
        .unwrap();

        assert_eq!(s.tools.picked_role_cmyk(0), Some(foreground));
        assert_eq!(s.tools.picked_role_cmyk(1), Some(background));

        // Swap exchanges both RGB and the native CMYK separations.
        s.execute("tools.swapColors", json!({})).unwrap();

        assert_eq!(s.tools.picked_role_cmyk(0), Some(background));
        assert_eq!(s.tools.picked_role_cmyk(1), Some(foreground));

        // Default colors must clear both native associations.
        s.execute("tools.defaultColors", json!({})).unwrap();

        assert_eq!(s.tools.picked_role_cmyk(0), None);
        assert_eq!(s.tools.picked_role_cmyk(1), None);
    }

    #[test]
    fn a_colour_picked_as_hsb_replaces_the_inks_it_was_picked_as() {
        let mut s = crate::session();
        s.execute("tools.setColors", json!({"foreground": "#000000", "foregroundCmyk": [0.0, 0.0, 0.0, 1.0]})).unwrap();
        s.execute("tools.setColors", json!({"backgroundCmyk": [0.0, 0.0, 0.0, 1.0], "background": "#000000"})).unwrap();
        s.execute("tools.setColors", json!({"foregroundHsb": [220.0, 100.0, 0.0], "backgroundLab": [0.0, 0.0, 0.0]})).unwrap();
        assert_eq!(s.tools.picked_role_cmyk(0), None, "the HSB pick replaces the foreground's inks");
        assert_eq!(s.tools.picked_role_cmyk(1), None, "the Lab pick replaces the background's inks");
        assert!(s.tools.picked_role_model(0).is_some());
    }

    #[test]
    fn a_mask_target_change_in_quick_mask_keeps_the_current_pairs_model() {
        let mut s = crate::session();
        // Each command syncs Quick Mask with the active document, so it is entered on one.
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert!(s.tools.quick_mask_on);
        s.execute("tools.setColors", json!({"foreground": "#000000", "foregroundHsb": [220.0, 100.0, 0.0]})).unwrap();
        let before = s.tools.picked_role_model(0);
        assert!(before.is_some());
        assert!(s.tools.target_mask(true));
        assert_eq!(s.tools.foreground, [0.0, 0.0, 0.0, 1.0], "Quick Mask keeps the current pair");
        assert_eq!(s.tools.picked_role_model(0), before, "and the model it was picked in");
    }

    #[test]
    fn mask_target_keeps_its_own_cmyk_associations() {
        let mut s = crate::session();

        let foreground = [0.0, 0.0, 0.0, 1.0];
        let mask_inks = [0.5, 0.5, 0.5, 1.0];

        s.execute(
            "tools.setColors",
            json!({
                "foreground": "#000000",
                "foregroundCmyk": foreground
            }),
        )
        .unwrap();

        assert!(s.tools.target_mask(true));
        assert_eq!(s.tools.picked_role_cmyk(0), None);

        s.execute(
            "tools.setColors",
            json!({
                "foreground": "#000000",
                "foregroundCmyk": mask_inks
            }),
        )
        .unwrap();

        assert_eq!(s.tools.picked_role_cmyk(0), Some(mask_inks));

        assert!(s.tools.target_mask(false));
        assert_eq!(s.tools.picked_role_cmyk(0), Some(foreground));

        assert!(s.tools.target_mask(true));
        assert_eq!(s.tools.picked_role_cmyk(0), Some(mask_inks));
    }

    #[test]
    fn mask_and_quick_mask_visits_keep_the_picked_lab() {
        let mut s = crate::session();
        s.execute("tools.setColors", json!({"foreground": "#c900ff", "foregroundLab": [50.0, 100.0, -100.0]})).unwrap();
        let picked = s.tools.picked_role_model(0);
        assert!(picked.is_some());

        s.tools.target_mask(true);
        assert_eq!(s.tools.picked_role_model(0), None, "the mask pair has its own values");
        s.tools.target_mask(false);
        assert_eq!(s.tools.picked_role_model(0), picked);

        s.tools.quick_mask(true);
        assert_eq!(s.tools.picked_role_model(0), None, "the Quick Mask pair has its own values");
        // The mask target changes while Quick Mask is on, and back.
        s.tools.target_mask(true);
        s.tools.target_mask(false);
        s.tools.quick_mask(false);
        assert_eq!(s.tools.picked_role_model(0), picked);
    }
}

#[cfg(test)]
mod damage_log_tests {
    use super::DocState;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::Document;
    use photocraft_geom::{Rect, Size};

    #[test]
    fn revision_helpers_keep_empty_damage_and_signal_view_changes() {
        let doc = Document::new("test", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
        let mut st = DocState::new(doc, None);
        let before = st.revision;
        let view = st.view_revision;
        st.bump_selection_revision();
        st.bump_view_revision(true);
        assert_eq!(st.damage_since(before), Some(Rect::EMPTY));
        assert_eq!(st.view_revision, view + 1);
        assert!(!st.is_dirty());
        // A channel view changes the displayed pixels, even though it is view-only.
        st.last_damage = None;
        st.record_damage();
        assert_eq!(st.damage_since(before), None);
    }

    #[test]
    fn document_revision_ignores_a_layer_selection_and_nothing_else() {
        let doc = Document::new("test", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
        let mut st = DocState::new(doc, None);
        let at = st.document_revision();
        st.bump_selection_revision();
        assert_eq!(st.document_revision(), at, "a selection leaves the document as it is");
        assert_ne!(st.revision, at, "but moves the revision");
        st.bump_view_revision(false);
        assert_ne!(st.document_revision(), at, "a view setting saved with the document is a change");
        let at = st.document_revision();
        st.bump_revision(false);
        assert_ne!(st.document_revision(), at, "an edit is a change");
    }

    #[test]
    fn damage_keeps_the_effect_reach_that_existed_at_the_edit() {
        let mut doc = Document::new("test", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
        let mut layer = photocraft_doc::Layer::raster("empty", photocraft_color::PixelFormat::RGBA8);
        layer.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
        doc.layers = vec![layer].into();
        let mut st = DocState::new(doc, None);
        let before = st.revision;
        let ink = Rect::new(10, 10, 12, 12);
        st.bump_revision(false);
        st.last_damage = Some(ink);
        st.record_damage();
        let with_effect = st.damage_since(before).unwrap();
        assert!(with_effect.width() > ink.width());
        // An empty layer shows no pixels, so removing its effect is pixel-neutral.
        std::sync::Arc::make_mut(st.doc_mut()).layers[0].effects.items.clear();
        st.bump_revision(false);
        st.last_damage = Some(Rect::EMPTY);
        st.record_damage();
        assert_eq!(st.damage_since(before), Some(with_effect));
    }

    #[test]
    fn deeply_nested_effect_growth_falls_back_to_full_damage() {
        let mut doc = Document::new("test", Size::new(20, 20), ColorMode::Rgb, SampleType::U8);
        let mut group = photocraft_doc::Layer::group("leaf", Vec::new());
        for _ in 0..256 {
            group = photocraft_doc::Layer::group("group", vec![group]);
        }
        doc.layers = vec![group].into();
        let mut st = DocState::new(doc, None);
        let before = st.revision;
        st.bump_revision(false);
        st.last_damage = Some(Rect::new(1, 1, 2, 2));
        st.record_damage();
        assert_eq!(st.damage_since(before), None);
    }

    #[test]
    fn damage_spans_union_and_unknown_or_evicted_spans_force_a_full_redraw() {
        let mut st = DocState::new(Document::new("test", Size::new(20, 20), ColorMode::Rgb, SampleType::U8), None);
        let start = st.revision;
        let first = Rect::new(1, 2, 4, 5);
        let second = Rect::new(8, 9, 11, 12);
        st.bump_revision(false);
        assert_eq!(st.damage_since(start), None);
        st.last_damage = Some(first);
        st.record_damage();
        st.bump_revision(false);
        st.last_damage = Some(Rect::EMPTY);
        st.record_damage();
        st.bump_revision(false);
        st.last_damage = Some(second);
        st.record_damage();
        let combined = st.damage_since(start).unwrap();
        assert_eq!(combined.intersect(&first), first);
        assert_eq!(combined.intersect(&second), second);
        st.bump_revision(false);
        assert_eq!(st.damage_since(start), None);
        for _ in 0..65 {
            st.bump_revision(false);
            st.last_damage = Some(Rect::EMPTY);
            st.record_damage();
        }
        assert_eq!(st.damage_since(start), None);
        let current = st.revision;
        st.revision += 1; // A caller bypassed the recording API.
        st.bump_revision(false);
        st.last_damage = Some(Rect::EMPTY);
        st.record_damage();
        assert_eq!(st.damage_since(current), None);
    }

    #[test]
    fn inverse_axis_scale_accepts_small_cumulative_scales_and_rejects_singular() {
        let mut st = DocState::new(Document::new("test", Size::new(20, 20), ColorMode::Rgb, SampleType::U8), None);
        let shrink = photocraft_geom::Affine::scale(1e-3);
        for _ in 0..3 {
            st.apply_canvas_scale(&shrink);
        }
        let [sx, sy] = DocState::inverse_axis_scale(st.resample_scale).expect("diag(1e-9, 1e-9) has finite inverse scales");
        assert!((sx - 1e9).abs() / 1e9 < 1e-9 && (sy - 1e9).abs() / 1e9 < 1e-9, "got [{sx}, {sy}]");

        let [small_x, small_y] = DocState::inverse_axis_scale([1e-165, 0.0, 0.0, 1e-165]).expect("diag(1e-165, 1e-165) must not underflow col0*col1");
        assert!((small_x - 1e165).abs() / 1e165 < 1e-9 && (small_y - 1e165).abs() / 1e165 < 1e-9, "got [{small_x}, {small_y}]");
        let [large_x, large_y] = DocState::inverse_axis_scale([1e160, 0.0, 0.0, 1e160]).expect("diag(1e160, 1e160) must not overflow col0*col1");
        assert!((large_x - 1e-160).abs() / 1e-160 < 1e-9 && (large_y - 1e-160).abs() / 1e-160 < 1e-9, "got [{large_x}, {large_y}]");

        assert_eq!(DocState::inverse_axis_scale([1.0, 2.0, 2.0, 4.0]), None, "singular matrix must be rejected");
        assert_eq!(DocState::inverse_axis_scale([1.0, 0.0, 1.0, 1e-13]), None, "nearly collinear matrix must be rejected");
        assert_eq!(DocState::inverse_axis_scale([f64::NAN, 0.0, 0.0, 1.0]), None, "NaN matrix must be rejected");
        assert_eq!(DocState::inverse_axis_scale([f64::INFINITY, 0.0, 0.0, 1.0]), None, "infinite matrix must be rejected");
    }
}
