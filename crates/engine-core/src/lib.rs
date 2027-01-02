//! The PhotoCraft engine façade: open documents, history, and the command registry.
//!
//! Every user-visible action is a command with a stable id (Photoshop-style, such as
//! `layer.newAdjustmentLayer.invert`) and JSON parameters. Every frontend goes through the same
//! [`Session::execute`] entry point: the egui UI, the CLI, the remote-control channel and the MCP
//! server. This is what makes the UI swappable and the app fully scriptable.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod action_history;
mod actions_record;
pub mod adjust_params;
pub mod allocation;
pub mod brush_defs;
pub mod build_info;
pub mod canvas_geom;
mod channel_clip;
mod clip_group;
pub mod color_channels;
pub mod content_sampling;
mod crop_fill;
mod damage;
pub mod display_color;
pub mod doc_path;
pub mod document_fonts;
pub mod filter_layer;
pub mod filters;
pub mod filters_ext;
mod group_options;
pub mod guide_layout;
pub mod hidden_target;
pub mod history_source;
pub mod hooks;
pub mod inspect;
pub mod installed_profiles;
pub mod jobs;
pub mod keymap_defs;
pub mod layer_place;
pub mod layer_style;
pub mod link_watch;
pub mod malloc_tuning;
pub mod memory;
pub mod memory_gate;
pub mod menu_sets;
pub mod new_layer;
mod param_check;
pub use param_check::{check_command_parameter_keys, is_incomplete};
pub mod param_schema;
pub mod pixel_fill;
mod pixels;
pub mod prefs;
pub mod preset_store;
pub mod presets;
pub mod proof_sim;
pub mod sampler_readout;
mod scratch;
#[cfg(not(target_arch = "wasm32"))]
pub use scratch::system_temp_dir;
pub mod select_mask_edits;
pub mod shell_commands;
pub mod shortcut_sets;
mod silent_path;
mod slots;
pub mod snap;
mod state;
pub use variables_cmds::{
    DATA_SET_ENCODINGS, DATA_SET_FILE_MISSING, DATA_SET_LAYER_LOCKED, DATA_SET_PARSE_FAILED, DataSetsExportReport, ImportProblem, StoppedDataSet,
    data_set_preview, data_sets_problem, decode_data_sets, export_data_sets_report_with, export_data_sets_with, import_data_sets_text,
};
pub use video_cmds::render_video_with;

use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
pub use photocraft_ops::StrokeEnds;
use photocraft_ops::{History, LayerTarget};
use serde_json::Value;

pub use commands::{CommandSpec, command_specs};
pub use photocraft_doc as doc;
/// What a frontend that goes over the undone states ([`History::rework_undone`]) does with each.
pub use photocraft_ops::UndoneState;
pub use photocraft_paint as paint;
pub use photocraft_paint::BrushSettings;
#[cfg(not(target_arch = "wasm32"))]
pub use scratch::CliScratch;

pub mod cmd;
mod doc_state;
pub mod error;
mod install;
pub mod registry;
mod session;
mod type_info_context;

pub use actions_record::ActionRecording;
pub use cmd as commands;
pub use cmd::actions_cmds;
pub use cmd::actions_edit_cmds;
pub use cmd::adjust_cmds;
pub use cmd::analysis_cmds;
pub use cmd::artboard_cmds;
pub use cmd::asset_library_cmds;
pub use cmd::atn_cmds;
pub use cmd::automate_cmds;
pub use cmd::background_cmds;
pub use cmd::before_image_cmds;
pub use cmd::brush_preset_cmds;
pub use cmd::channel_cmds;
pub use cmd::color_cmds;
pub use cmd::color_to_alpha_cmds;
pub use cmd::contour_lib_cmds;
pub use cmd::cutout_cmds;
pub use cmd::distort_cmds;
pub use cmd::document_preset_cmds;
pub use cmd::edit_cmds;
pub use cmd::edit_menu_cmds;
pub use cmd::export_preset_cmds;
pub use cmd::exr_cmds;
pub use cmd::extra_cmds;
pub use cmd::file_cmds;
pub use cmd::float_cmds;
pub use cmd::font_library_cmds;
pub use cmd::frame_cmds;
pub use cmd::fx_view_cmds;
pub use cmd::fx_visibility_cmds;
pub use cmd::gallery_cmds;
pub use cmd::generative_cmds;
pub use cmd::gradient_fill_cmds;
pub use cmd::group_view_cmds;
pub use cmd::history_cmds;
pub use cmd::history_menu_cmds;
pub use cmd::history_options_cmds;
pub use cmd::history_select_cmds;
pub use cmd::history_source_cmds;
pub use cmd::image_cmds;
pub use cmd::layer_cleanup;
pub use cmd::layer_copy_cmds;
pub use cmd::layer_label_cmds;
pub use cmd::layer_list_cmds;
pub use cmd::layer_mask_props_cmds;
pub use cmd::layer_menu_cmds;
pub use cmd::layer_multi_cmds;
pub use cmd::layer_nav_cmds;
pub use cmd::lens_cmds;
pub use cmd::magnetic_cmds;
pub use cmd::mask_view_cmds;
pub use cmd::migrate_cmds;
pub use cmd::mode_cmds;
pub use cmd::multichannel_cmds;
pub use cmd::pattern_cmds;
pub use cmd::pattern_fill_cmds;
pub use cmd::perspective_crop_cmds;
pub use cmd::photo_cmds;
pub use cmd::plugin_cmds;
pub use cmd::preset_import_cmds;
pub use cmd::print_cmds;
pub use cmd::render_cmds;
pub use cmd::sample_cmds;
pub use cmd::select_extra_cmds;
pub use cmd::selection_cmds;
pub use cmd::slice_cmds;
pub use cmd::smart_cmds;
pub use cmd::smartselect_cmds;
pub use cmd::solid_fill_cmds;
pub use cmd::style_asl_cmds;
pub use cmd::swatch_cmds;
pub use cmd::symmetry_cmds;
pub use cmd::timeline_cmds;
pub use cmd::transform_cmds;
pub use cmd::type_cmds;
pub use cmd::type_dynamic_cmds;
pub use cmd::type_edit_steps;
pub use cmd::type_extra_cmds;
pub use cmd::type_match_font_cmds;
pub use cmd::type_restyle;
pub use cmd::type_spell_cmds;
pub use cmd::variables_cmds;
pub use cmd::vector_cmds;
pub use cmd::video_cmds;
pub use cmd::vp_cmds;
pub use cmd::warp_cmds;
pub use cmd::web_cmds;
pub use cmd::wia_cmds;
pub use doc_state::{CopiedShapeAttributes, CopiedStyle, DocState, DocStateInputs, FollowedPreset, Opening, PRECHECKED, RoleModel, ToolState, selected_in};
pub use error::{EngineError, Result};
pub use install::{command_tables, install, register, session};
pub use session::fix_selection;
use session::restore_target;
pub use session::{DocInstance, UseOrder, move_item};
pub(crate) use session::{carry_visibility, visibility_changes};
pub use state::LiveCommit;

/// A type layer for [`Session::refresh_type_layers`]: in the open document, or in its first
/// History snapshot (the document as opened) when `first_snapshot`. The caller picks each against
/// that version of the layer, which may differ from the open one or be gone from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeLayerRef {
    pub doc: photocraft_doc::DocId,
    pub layer: LayerId,
    pub first_snapshot: bool,
}

/// The pixels of a raster layer (typically one a command just created), as an error instead
/// of a panic if the layer has none.
pub fn pixels_mut(l: &mut photocraft_doc::Layer) -> Result<&mut photocraft_raster::Surface> {
    let id = l.id;
    l.surface_mut().ok_or_else(|| EngineError::Other(format!("layer {id:?} has no pixels")))
}

/// The active document's active layer, for `enabled` predicates.
/// Why a pixel edit is refused when the active layer is the empty Background row of a Multichannel
/// document ([`photocraft_doc::Document::is_multichannel_inks_only`]): the image lives in the ink
/// channels, and that row never shows a pixel, so an edit of it would report success and change
/// nothing (#18164). A targeted channel is edited instead.
pub fn ink_background_refusal(s: &Session) -> Option<&'static str> {
    let d = s.active()?;
    (d.doc.is_multichannel_inks_only() && d.active_layer.is_some_and(|id| d.doc.is_background(id)))
        .then_some("the image of a Multichannel document is in its channels; target a channel to edit it")
}

pub fn active_layer_of(s: &Session) -> std::result::Result<&photocraft_doc::Layer, String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| "no active layer".into())
}

/// Identity of a smart object source recorded in [`SmartSourceScaleMap`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SmartSourceKey {
    Bytes(u64),
    Linked { path: String, size: Option<photocraft_geom::Size> },
}

/// Resample lineage, transform, and decoded pixel size recorded for a smart object source.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SmartSourceScaleRecord {
    pub lineage: u64,
    pub scale: [f64; 4],
    pub size: photocraft_geom::Size,
}

/// Resample transform and decoded pixel size recorded per source identity for one
/// `(parent_doc, smart_contents_id)` pair.
#[derive(Clone, Debug, Default)]
pub(crate) struct SmartSourceScaleMap {
    /// Latest provenance by source identity (used for linked/PSD sources and fallback lookup).
    pub by_source: std::collections::HashMap<SmartSourceKey, SmartSourceScaleRecord>,
    /// Allocation-bound provenance for embedded `Arc<Vec<u8>>` payloads keyed by `Arc::as_ptr`
    /// while a weak reference remains alive, so saving identical `.pcraft` bytes at different
    /// resample scales preserves each version's baseline across parent Undo, Move, and transforms
    /// without pinning evicted byte buffers in memory.
    pub by_arc: std::collections::HashMap<usize, (std::sync::Weak<Vec<u8>>, SmartSourceScaleRecord)>,
}

/// A package folder's name for a document name ([`Session::package_folder_name`]).
pub type PackageFolderName = std::sync::Arc<dyn Fn(&str) -> String + Send + Sync>;

#[derive(Default)]
pub struct Session {
    /// The open documents, each in a `Tracked`: views key on its revision, which every write moves.
    docs: Vec<craft_tracked::Tracked<DocState>>,
    /// An SVG opened by [`Session::start_open`] and its variants draws at this × its own size
    /// (the Open SVG dialog's answer, #8910); `None` is its own size. The UI sets it around the
    /// one open it answers.
    pub svg_open_scale: Option<f32>,
    /// The version of that SVG whose size the dialog showed: the next open refuses any other,
    /// and takes this. The UI sets it around the one open it answers.
    pub svg_open_source: Option<jobs::SourceFingerprint>,
    /// Each open document's native save cache, shared with its save workers; dropped when the document closes.
    pcraft_caches: std::collections::HashMap<photocraft_doc::DocId, photocraft_io::PcraftExportCache>,
    documents_generation: u64,
    /// Which admission of its ID each open document is: ids are not unique over time (a copy of a
    /// closed document keeps the ID), so a clone preview mapping that names a document by ID alone
    /// could read a later holder of it. Never reused; dropped when the document closes.
    open_serials: std::collections::HashMap<photocraft_doc::DocId, u64>,
    last_open_serial: u64,
    /// Override Open belongs only to one Batch scratch session, never to caller preferences.
    pub(crate) batch_open: Option<state::BatchOpen>,
    /// Import diagnostics retained by a Batch scratch that suppresses only profile prompts.
    pub(crate) batch_open_notices: Option<Vec<Value>>,
    /// Frozen RAW workflow settings for one noninteractive Batch input.
    pub(crate) batch_raw_open: Option<prefs::RawDefaults>,
    /// The Image Processor's unconfirmed first-RAW preview belongs to its captured run,
    /// never to another processor call (including a nested script/action).
    image_processor_raw_preview: Option<photocraft_doc::DocId>,
    /// Admitted document identities in opening order, independent of visual-tab reordering.
    open_document_order: Vec<photocraft_doc::DocId>,
    /// Documents in the order they were last active, most recent last: closing the active one goes
    /// back along it.
    used_order: Vec<photocraft_doc::DocId>,
    /// The opening each open document id belongs to: an id that was closed and opened again is a new opening.
    document_instances: std::collections::HashMap<photocraft_doc::DocId, DocInstance>,
    /// The number the next opening takes ([`Self::document_instances`]).
    next_document_instance: u64,
    /// Openings that were closed to put a document under a new id, with the opening that took their place.
    /// An order of use taken before gives the replacement the old document's place.
    replaced_documents: Vec<(DocInstance, DocInstance)>,
    /// The document the last close closed and the one it picked as a stop-gap (a neighbouring tab of a floating window
    /// or pane), with the order of use as it was before the pick: [`Session::discard_provisional_use`] takes the pick
    /// back out of the order.
    provisional_use: Option<(photocraft_doc::DocId, photocraft_doc::DocId, Vec<photocraft_doc::DocId>)>,
    /// Documents whose close keeps the neighbouring-tab choice: the shell's floating windows and arranged panes.
    neighbour_close_documents: Vec<photocraft_doc::DocId>,
    active: Option<usize>,
    /// Monotonic counter, bumped whenever a different document becomes active (including a
    /// switch away and back inside one pass). UI work that must not cross documents (control
    /// screenshots, automation input) binds to it.
    active_generation: u64,
    /// The document id [`Self::active_generation`] was last bumped for.
    active_doc_for_generation: Option<photocraft_doc::DocId>,
    /// Change marker: advances at least once whenever the active document or layer changes through
    /// the `Session` API (commands via `execute`, `start` and finished jobs, `select_layer`,
    /// `restore_layer_selection`, `layer_multi_cmds::set_selection`, `set_active_layer`, undo / redo /
    /// rollback, document switches). Compare two readings for equality to know whether anything
    /// changed in between; it is not an exact count of operations (one operation may advance it
    /// more than once). Calling `DocState::set_active_layer` directly bypasses it.
    active_layer_changes: u64,
    pub tools: ToolState,
    /// Typed, one-shot destination brush for the desktop's deferred tool-preset preflight. This
    /// keeps loaded tile resources out of JSON command parameters.
    pub(crate) staged_tool_preset_brush_base: Option<(String, photocraft_paint::BrushSettings)>,
    /// Log of executed commands (for action recording and debugging).
    pub journal: Vec<(String, Value)>,
    /// A composite filter is running inline on its individual Multichannel plates.
    filtering_all_inks: bool,
    /// What each filter last ran with, by command id (#27720).
    pub(crate) last_runs: std::collections::HashMap<String, filters::LastRun>,
    /// The dialog whose OK is being run (#30820).
    pub(crate) dialog_run: filters::DialogRun,
    /// Text layer changed by the last journal entry, for folding Type tool keystrokes.
    typed_layer: Option<(photocraft_doc::DocId, LayerId)>,
    /// Coalescing key of the command being executed.
    pub coalesce_request: Option<String>,
    /// The coalescing key of every command run while it is set, whatever key its params name: their
    /// edits are one history step, named after the last of them (`filters::one_step`).
    pub(crate) shared_step: Option<String>,
    /// Set by the Type tools only while their gesture makes the layer a typing session edits
    /// (#17921). `type.create` is refused in Indexed Color, Bitmap and Multichannel documents, but
    /// the tools still edit and show their text on that working layer there, and their commit
    /// decides what it becomes. No command, action, script or automation request sets it.
    pub type_tool_working_layer: bool,
    /// Set by the app only while it applies its open Warp box: a box opened while its layer was shown
    /// still commits after the layer was hidden, which `edit.transform.warp` otherwise refuses
    /// (#28115). On a type layer that covers its `move` too, also in a box opened on a layer
    /// already hidden, as Free Transform moves one. No command, action, script or automation
    /// request sets it.
    pub committing_warp_box: bool,
    /// The hidden layer an open Type Mask of the active document works on, which is no type layer of the document. The
    /// UI sets it before each command it runs.
    pub type_mask_layer: Option<LayerId>,
    /// The layer of the active document whose text is open for editing. Like [`Self::type_mask_layer`], the UI sets it
    /// before each command it runs; no command, action, script or automation request does.
    pub edited_text_layer: Option<LayerId>,
    /// The new layer a Type tool is deleting because it keeps nothing of it (nothing typed, or a Type Mask cancelled).
    /// Set by the app only around that `layer.delete`, which no Lock All, the layer's own or a group's, then stops (#30489). No command, action, script or automation
    /// request sets it.
    pub type_tool_dropping_layer: Option<LayerId>,
    /// Lazily allocated query-only scope for a live Type Mask's synchronous script reads.
    type_info_context: Option<type_info_context::State>,
    /// The outer action's original document/history states, independent of command transactions.
    action_history: Option<action_history::ActionHistory>,
    /// Weak leases expire when every copy of a suspended continuation is abandoned.
    paused_action_history: Vec<std::sync::Weak<()>>,
    /// The document whose working samples an open Liquify dialog has captured.
    profile_conversion_owner: Option<(photocraft_doc::DocId, std::sync::Weak<()>)>,
    /// Tests observe the actual scratch-session boundary without retaining it or changing output.
    #[cfg(test)]
    batch_history_observer: Option<fn(&Session)>,
    /// Pixels copied with Edit › Copy / Cut (shared by all documents, like Photoshop).
    pub clipboard: craft_tracked::Tracked<Option<state::Clip>>,
    /// The image the next `filter.vanishingPoint` pastes in place of [`Self::clipboard`] for a
    /// paste with no `layer` (a workspace given back after a cancelled commit keeps the image it
    /// showed, though the clipboard changed meanwhile). The command takes it; `None` reads the
    /// clipboard. Whatever a call leaves is dropped when its dispatch ends, so a refused call
    /// (including one refused before the command runs) leaves nothing for the next one.
    pub vanishing_paste: Option<photocraft_raster::Surface>,
    /// Layer › Layer Style › Copy Layer Style: the effects and the Blending Options
    /// ([`CopiedStyle`]: layer opacity, blend mode, fill opacity, Advanced Blending, Blend If, channels).
    pub style_clipboard: craft_tracked::Tracked<Option<CopiedStyle>>,
    /// Shape path context menu: copied vector fill and stroke styles.
    pub path_fill_clipboard: Option<photocraft_doc::Fill>,
    /// Complete stroke (`None` for a shape without one) and the source layer's Align Edges setting.
    pub path_stroke_clipboard: Option<(Option<photocraft_doc::ShapeStroke>, bool)>,
    /// Path components copied with Path Selection (`path.copyComponents`, #7321), and the pixel
    /// clipboard's revision then: Paste adds them to a path while no pixels were copied since.
    pub path_clipboard: Option<(photocraft_doc::Path, craft_tracked::Revision)>,
    /// Pixels were copied after `path_clipboard` and have since left the pixel clipboard (an imported
    /// image that went stale was dropped): the components are still older than that copy. Cleared by
    /// the next component copy.
    pub path_clipboard_overtaken: bool,
    /// Layers panel row menu › Copy Shape Attributes (#18487).
    pub shape_attributes_clipboard: Option<CopiedShapeAttributes>,
    /// Open Edit Contents documents and the smart objects they update.
    pub smart_links: Vec<state::SmartLink>,
    /// Resample transform and decoded pixel size recorded per source identity for each
    /// `(parent_doc, smart_contents_id)` so closing and reopening Edit Contents preserves the
    /// scale baseline across parent Undo and repeated saves. Dropped when the parent closes.
    pub(crate) smart_source_scales: std::collections::HashMap<(photocraft_doc::DocId, photocraft_doc::SmartContentsId), SmartSourceScaleMap>,
    /// Monotonic lineage id separating independent Edit Contents / Replace Contents / Relink
    /// histories under the same `(parent_doc, smart_contents_id)`.
    pub(crate) next_smart_lineage: u64,
    /// Lineage id for each open Edit Contents child document in [`Self::smart_links`], kept
    /// off [`state::SmartLink`] so its public struct layout stays unchanged.
    pub(crate) smart_link_lineages: std::collections::HashMap<photocraft_doc::DocId, u64>,
    /// The file each embedded smart object's contents were placed from (File › Place Embedded,
    /// Open as Smart Object), by document and contents (ids can repeat across documents): the folder Edit Contents resolves their relative
    /// links against (#12239). Session state only. The entry also points at the embedded bytes it was
    /// recorded for, without keeping them in memory: Edit Contents uses it only while the object
    /// still holds those very bytes, so Replace Contents, Relink and Convert to Linked end it, and
    /// Undo of that step (the history holds the bytes) brings it back.
    pub smart_origins: Vec<state::SmartOrigin>,
    /// Type › Save Default Type Styles: the named character and paragraph styles Load Default Type Styles adds
    /// to a document (#27923). New type does not start from them. Only a set no preset store has: with a store
    /// attached the set is a file (`preset_store::TYPE_STYLES_FILE`, #28284) and this is `None`, unless
    /// writing it when the store was attached failed.
    pub default_type_styles: Option<photocraft_doc::TextStyles>,
    /// The font store `type.resolveMissingFonts` with `download` installs missing families from
    /// (#7532). `None` is the suite's store in the user's folder (native builds); tests put a
    /// stand-in here.
    pub font_store: Option<Arc<dyn craft_font_manager::store::Installer>>,
    /// Type layers whose document was busy with a background job when a font installed by
    /// `type.resolveMissingFonts` arrived: they keep their fallback-font pixels until they are
    /// redrawn. The next install retries them, and so does the desktop shell's installed-font
    /// follow-up (which takes them from here).
    pub stale_type_layers: Vec<TypeLayerRef>,
    /// Quick Mask Options (colour, opacity, colour indicates) used when entering Quick Mask.
    pub quick_mask_options: state::QuickMaskOptions,
    /// Colour channel the running command may change (a single colour channel is targeted).
    color_restrict: Option<state::Restriction>,
    /// Smart object whose filter mask the running command edits (`"target":"filterMask"`): each
    /// edit re-renders it, in the same history step.
    filter_mask_layer: Option<LayerId>,
    /// Edit › Preferences, keyboard shortcuts, menu and toolbar customisation (see `prefs`).
    pub prefs: prefs::PrefsStore,
    /// Edit menu state: Fade source, custom shape library (see `edit_menu_cmds`).
    pub edit_state: state::EditState,
    /// The pattern library (Window › Patterns; see `pattern.*`).
    pub patterns: state::PatternLibrary,
    /// Image › Analysis: Measurement Log and Select Data Points (see `analysis_cmds`).
    pub analysis: state::AnalysisState,
    /// File menu state: Lock Slices, Image Assets, last Print / Save for Web settings, script
    /// event log (see `automate_cmds`).
    pub file_menu: state::FileMenuState,
    /// Action recording and playback: the recording target, depths and step counters.
    pub recording: ActionRecording,
    /// Gate for every command the session runs, including the ones a command runs on its own
    /// behalf and `actions.play` steps. Untrusted sessions (MCP, the control channel) install
    /// the same check a top-level request sees. `None` runs everything, which is what a local
    /// UI and `photocraft-cli run` do.
    pub authorize: Option<fn(&str, &serde_json::Value) -> Result<()>>,
    /// The gate automation runs under in this process (the desktop's policy). An action
    /// automation wrote ([`actions_cmds::Action::automation`]) plays under it when no gate is
    /// installed, as when the user presses its key, so it never gets the user's file access.
    /// `None` when there is no automation policy to keep (headless sessions gate everything
    /// with `authorize`).
    pub automation_gate: Option<fn(&str, &serde_json::Value) -> Result<()>>,
    /// The name File › Package gives the package folder of a document named by its argument: the
    /// app installs its interface translation of "{name} Folder" (#13098). `None` writes the
    /// English "<name> Folder", as scripts and the CLI do. It is a closure, not a function, so it
    /// carries the language it was made for: Batch hands it to its background worker thread, where
    /// the app's per-thread current language would be English.
    pub package_folder_name: Option<PackageFolderName>,
    /// The layers the app's Layers panel lists while its filter is on, set for one `select.allLayers`, which takes
    /// only these (#27747). It is no param, so the recorded step stays `{}` and follows the filter it is played under.
    /// `None` without a panel or a filter: every layer.
    pub listed_layers: Option<std::collections::HashSet<LayerId>>,
    /// Background jobs (see [`jobs`]).
    jobs: jobs::Jobs,
    /// The installed crates' session slots ([`Session::slot_or_default`]).
    slots: slots::Slots,
    /// Color Sampler points dropped by the last canvas-size change (crop, Canvas Size, Image Size,
    /// rotation), for the status message. Read with [`Session::take_samplers_removed`].
    samplers_removed: usize,
    /// The canvas-geometry map the next [`Session::edit`] applies to the Color Sampler points (crop,
    /// Canvas Size, Image Size, rotation set it just before their edit). Consumed by the edit.
    sampler_map: Option<photocraft_geom::Affine>,
    /// The same edit's map in edge coordinates, for the painting symmetry (Image Rotation maps the
    /// samplers' pixel centres instead). Consumed by the edit.
    symmetry_map: Option<photocraft_geom::Affine>,
    /// The canvas change the next [`Session::edit`] makes, for the document's before image
    /// ([`DocState::before_image`]). Consumed by the edit.
    canvas_step: Option<before_image_cmds::CanvasStep>,
    /// Each open document's linked smart objects' files: size and modification time when last
    /// seen ([`link_watch`]).
    pub link_stamps: std::collections::HashMap<(u64, String), state::Stamp>,
    /// The stamps being taken on a worker thread ([`LinkWatchExt::start_link_scan`](crate::link_watch::LinkWatchExt::start_link_scan)).
    pub link_scan: Option<state::LinkScan>,
    /// Each open document's linked smart objects' files that were not there when last looked at
    /// ([`LinkWatchExt::missing_links`](crate::link_watch::LinkWatchExt::missing_links)). Written only when the set changes, so its revision says when the list did.
    link_missing: craft_tracked::Tracked<std::collections::HashSet<(u64, String)>>,
    /// Each open document's linked files whose stamp the document recorded differs from the one
    /// last seen, as of the last look or open: only its revision is read, so the Layers panel
    /// rebuilds when a look alone changes which layers are out of date
    /// ([`LinkWatchExt::out_of_date_links`](crate::link_watch::LinkWatchExt::out_of_date_links)).
    link_out_of_date: craft_tracked::Tracked<std::collections::HashSet<(u64, String)>>,
    /// A finished live stroke offered to the `paint.stroke` / `paint.pencil` that commits it
    /// (`photocraft_engine_paint::brush_cmds::LiveStrokeExt` and `retouch_cmds::LiveRetouchExt` offer it).
    pub live_commit: Option<state::LiveCommit>,
    /// Documents a background open decoded but held back until the user answers the profile
    /// prompt ([`ColorState::open_question`](color_cmds::ColorState::open_question)): `(id,
    /// document, source read-only)`. The shell takes them with [`Session::take_held_open`].
    held_opens: Vec<(u64, Document, bool)>,
    next_held_open: u64,
    /// The identity of the file an interactive open of a raw read, taken from the handle the import decoded
    /// (`(id, identity)`): the open's result names it, and the shell takes it with [`Session::take_source_file`].
    source_files: Vec<(u64, photocraft_io::FileIdentity)>,
    next_source_file: u64,
    pub(crate) pending_preflights: Vec<jobs::PendingPsdPreflight>,
    next_pending_preflight: u64,
    /// Shared native memory supervision, owned and stopped by the last session using it.
    scratch_runtime: Option<scratch::Runtime>,
    /// [`photocraft_raster::spill::epoch`] when History's byte limits were last applied: a
    /// scratch disk that pauses or resumes changes the limit ([`Session::sync_scratch_state`]).
    scratch_epoch: u64,
    /// The document before the latest [`Session::edit`] of the running command, which
    /// [`Session::hint_damage`] grows a hint by (a feathered mask's halo, #11351) and, in debug and
    /// test builds, checks it against. Set by `edit`, taken by `hint_damage`, dropped when the
    /// command ends.
    hint_before: Option<Arc<Document>>,
    /// Damage hints that missed a tile their edit changed ([`Session::hint_damage`]): each one a
    /// command reporting too narrow a redraw area (#4053). Counted in debug and test builds only;
    /// tests read it.
    pub damage_misses: usize,
    /// Commands that left the whole document to redraw (`last_damage` None) while changing under
    /// 25 % of it ([`Session::dispatch`]). Counted in debug and test builds only; tests read it.
    pub whole_redraws: usize,
}

#[cfg(test)]
mod actions_record_purge_tests;
#[cfg(test)]
mod add_noise_lab_tests;
#[cfg(test)]
mod alpha_channel_default_name_tests;
#[cfg(test)]
mod bitmap_new_channel_tests;
#[cfg(test)]
mod bitmap_quick_mask_tests;
#[cfg(test)]
mod blur_filter_kernel_tests;
#[cfg(test)]
mod box_blur_empty_layer_tests;
#[cfg(test)]
mod clear_guides_greyed_tests;
#[cfg(test)]
mod clone_source_closed_document_tests;
#[cfg(test)]
mod clouds_multichannel_tests;
#[cfg(test)]
mod compare_before_image_tests;
#[cfg(test)]
mod deinterlace_empty_layer_tests;
#[cfg(test)]
mod deinterlace_modes_tests;
#[cfg(test)]
mod difference_clouds_lab_tests;
#[cfg(test)]
mod diffuse_lock_transparency_tests;
#[cfg(test)]
mod displace_map_depth_tests;
#[cfg(test)]
mod displace_map_modes_tests;
#[cfg(test)]
mod displace_map_transparency_tests;
#[cfg(test)]
mod embed_all_linked_tests;
#[cfg(test)]
mod fill_layer_mode_tests;
#[cfg(test)]
mod fill_quick_mask_opacity_rounding_tests;
#[cfg(test)]
mod filter_document_modes_tests;
#[cfg(test)]
mod filter_gallery_layer_state_tests;
#[cfg(test)]
mod filters_adjustment_mask_tests;
#[cfg(test)]
mod filters_empty_layer_tests;
#[cfg(test)]
mod gallery_step_names_tests;
#[cfg(test)]
mod group_layers_starts_open_tests;
#[cfg(test)]
mod group_modes_gray_lab16_tests;
#[cfg(test)]
mod group_modes_rgb32_lab8_tests;
#[cfg(test)]
mod guides_from_shape_tests;
#[cfg(test)]
mod image_assets_default_sizes_tests;
#[cfg(test)]
mod image_assets_duplicate_order_tests;
#[cfg(test)]
mod image_assets_empty_layer_tests;
#[cfg(test)]
mod image_assets_extension_case_tests;
#[cfg(test)]
mod image_assets_invalid_values_tests;
#[cfg(test)]
mod image_assets_question_mark_tests;
#[cfg(test)]
mod last_filter_dialog_values_tests;
#[cfg(test)]
mod locked_group_child_message_tests;
#[cfg(test)]
mod minimum_empty_layer_tests;
#[cfg(test)]
mod minimum_lock_transparency_tests;
#[cfg(test)]
mod minimum_radius_limits_tests;
#[cfg(test)]
mod motion_blur_empty_layer_tests;
#[cfg(test)]
mod new_group_name_counter_tests;
#[cfg(test)]
mod new_group_open_group_tests;
#[cfg(test)]
mod new_layer_name_counter_tests;
#[cfg(test)]
mod offset_background_fill_tests;
#[cfg(test)]
mod offset_empty_layer_tests;
#[cfg(test)]
mod offset_lock_transparency_tests;
#[cfg(test)]
mod path_blur_no_paths_tests;
#[cfg(test)]
mod quick_mask_exit_all_white_tests;
#[cfg(test)]
mod quick_mask_history_name_tests;
#[cfg(test)]
mod reduce_noise_empty_layer_tests;
#[cfg(test)]
mod save_selection_name_text_tests;
#[cfg(test)]
mod save_selection_soft_edge_tests;
#[cfg(test)]
mod smart_object_bicubic_variants_tests;
#[cfg(test)]
mod smart_object_interpolation_preference_tests;
#[cfg(test)]
mod surface_blur_script_values_tests;
#[cfg(test)]
mod vanishing_point_selection_tests;

#[cfg(test)]
mod crystallize_last_size_tests;
#[cfg(test)]
mod extrude_script_values_tests;
#[cfg(test)]
mod hsb_hsl_target_tests;
#[cfg(test)]
mod ntsc_colors_channel_target_tests;
#[cfg(test)]
mod raw_develop_list_range_tests;
#[cfg(test)]
mod reduce_noise_modes_tests;
#[cfg(test)]
mod second_keys_zoom_actions_tests;
#[cfg(test)]
mod sharpen_edges_32_bit_tests;
#[cfg(test)]
mod stylize_32_bit_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tiles_modes_tests;
#[cfg(test)]
mod wave_script_clamp_tests;

#[cfg(test)]
mod box_blur_script_radius_tests;
#[cfg(test)]
mod dense_budget_tests;
#[cfg(test)]
mod despeckle_32_bit_tests;
#[cfg(test)]
mod new_layer_cmyk_neutral_tests;
#[cfg(test)]
mod offset_selection_tests;
#[cfg(test)]
mod trace_contour_selection_tests;

#[cfg(test)]
mod clone_source_link_tests;
pub mod command_hints;
#[cfg(test)]
mod crystallize_script_values_tests;
#[cfg(test)]
mod menu_sets_tests;

#[cfg(test)]
mod add_noise_script_amount_tests;
#[cfg(test)]
mod black_white_layer_unclamped_weights_tests;
#[cfg(test)]
mod blur_gallery_history_name_tests;
#[cfg(test)]
mod color_halftone_last_values_tests;
#[cfg(test)]
mod color_halftone_script_radius_tests;
#[cfg(test)]
mod crystallize_seed_tests;
#[cfg(test)]
mod diffuse_empty_layer_tests;
#[cfg(test)]
mod dust_and_scratches_script_values_tests;
#[cfg(test)]
mod extrude_last_values_tests;
#[cfg(test)]
mod guide_color_at_creation_tests;
#[cfg(test)]
mod maximum_radius_clamp_tests;
#[cfg(test)]
mod mezzotint_seed_tests;
#[cfg(test)]
mod smart_blur_bit_depth_tests;
#[cfg(test)]
mod unsharp_mask_script_values_tests;

#[cfg(test)]
mod smart_blur_quality_default_tests;

#[cfg(test)]
mod guides_from_hidden_layer_tests;
#[cfg(test)]
mod high_pass_lab16_channel_target_tests;
#[cfg(test)]
mod solarize_lab_tests;
#[cfg(test)]
mod vanishing_point_modes_tests;

#[cfg(test)]
mod place_bitmap_refused_tests;
#[cfg(test)]
mod place_menu_mode_tests;
#[cfg(test)]
mod pointillize_last_size_tests;
#[cfg(test)]
mod vector_mask_load_empty_tests;

#[cfg(test)]
mod median_lock_transparency_tests;

#[cfg(test)]
mod blur_more_transparency_tests;

#[cfg(test)]
mod wind_modes_tests;

#[cfg(test)]
mod raw_filter_selection_area_tests;

#[cfg(test)]
mod smart_sharpen_zero_tests;
