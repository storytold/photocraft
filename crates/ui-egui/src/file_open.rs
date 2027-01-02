//! Opening files from disk: File › Open, Open Recent, drag-and-drop onto the window (except onto
//! a document's canvas, which places the file as a layer, a PDF of several pages as a layer per
//! page), command-line paths at launch
//! and the OS's "open these documents" requests (macOS Finder double-click, Open With, drops on the
//! Dock icon) all go through [`PhotocraftApp::open_file`], so each one names the document after the
//! file, remembers its path (File › Save writes back to it) and adds it to Open Recent. Failures
//! are shown as modal alerts and in the status bar; import warnings as a notice.

use crate::svg_open_ui::DropSlot;
use crate::{PhotocraftApp, notices};
use craft::ui::dialog::{Alert, DialogId, DialogResult, DialogStack, HostedAlert, StackDialog};
use craft::ui::runtime::drag::OsFile;
use craft::ui::runtime::windows::{WindowAction, WindowHost};
use photocraft_doc::DocId;
use photocraft_engine::EngineError;
use photocraft_engine::file_cmds::{is_template, selection_centre, untitled_name};

/// A request from the operating system, delivered by the platform shell through
/// [`Services::os_events`](crate::Services::os_events).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsEvent {
    /// Open these files (absolute paths), e.g. a Finder double-click.
    Open(Vec<String>),
    /// Quit (e.g. the Dock menu's Quit, log out): goes through the normal close path, which asks
    /// about unsaved changes.
    Quit,
}

/// Where files dropped on the window land, as in the reference app. The framework's drop targets
/// say it: the tab strip (`Slot`), the document canvas (`Canvas`) and the window (`Window`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DropTo {
    /// The active document's canvas: placed as layers (Place Embedded), each in Free Transform.
    /// `at` is the document point under the drop, which picks a frame to fill.
    Canvas {
        /// The document point under the drop.
        at: Option<[f64; 2]>,
    },
    /// The tab strip: opened with their tabs from this document position.
    Slot(usize),
    /// Anywhere else (panels, a dialog, no document): opened like File › Open.
    Window,
}

impl DropTo {
    /// What a dropped file called `name` does here. Preset files (brushes, gradients) go to their
    /// libraries wherever they land, so only a canvas drop of anything else is placed.
    pub(crate) fn route(self, name: &str) -> DropRoute {
        if matches!(self, DropTo::Canvas { .. }) && !crate::preset_files_ui::is_preset_file(name) { DropRoute::Place } else { DropRoute::Open }
    }
}

/// What a shell that reads dropped files itself does with one of them, by
/// [`PhotocraftApp::dropped_on_canvas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasDropFate {
    /// Placed on the canvas under the pointer, through [`Services::place_inbox`](crate::Services::place_inbox).
    Place,
    /// Opened, through [`Services::inbox`](crate::Services::inbox).
    Open,
    /// Neither: a placement is still being edited, and the file was refused.
    Refused,
}

/// What happens to one dropped file, by [`DropTo::route`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropRoute {
    /// Placed on the active document's canvas (File › Place Embedded), in Free Transform.
    Place,
    /// Opened like File › Open (at the drop's tab position when it landed on the tab strip).
    Open,
}

/// Where a web-build drop at `at` lands, from what the last frame drew: the canvas (a drop is
/// placed only while a document is open) and whether `at` is free of windows and dialogs above
/// the workspace (`uncovered`). No pointer, a covered one, or no canvas means [`DropTo::Window`].
/// The web build's own drop path until FW-264, and native drops the tab strip does not take (`canvas::window_drop`).
pub(crate) fn target_at(at: Option<egui::Pos2>, uncovered: bool, canvas: Option<egui::Rect>, has_document: bool) -> DropTo {
    let Some(p) = at.filter(|_| uncovered) else {
        return DropTo::Window;
    };
    // The canvas shown last frame may belong to a document closed since.
    if has_document && canvas.is_some_and(|r| r.contains(p)) {
        return DropTo::Canvas { at: None };
    }
    DropTo::Window
}

/// Why a dropped `path` can't be opened or placed when it is a folder, for a clear message in
/// place of the operating system's (Windows says "Access is denied" for reading a directory).
/// `None` for anything else, including a path that can't be inspected: the open reports that.
pub(crate) fn folder_error(path: &std::path::Path) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return Some(tl!("it is a folder, not a file; drop the files inside it instead").to_string());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = path;
    None
}

/// Log, once per drag, that files are being dragged over the window (`hovering` of them). Together
/// with the line `open_dropped` logs for a drop, it shows how far a drag got: nothing logged
/// means the operating system never offered the files to PhotoCraft (a window running as
/// administrator is not offered files from a File Explorer that isn't, #10492).
pub(crate) fn log_drag_over(ctx: &egui::Context, hovering: usize) {
    let id = egui::Id::unique("log-drag-over");
    let was = ctx.data_mut(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if (hovering > 0) != was {
        ctx.data_mut(|d| d.insert_temp(id, hovering > 0));
        if hovering > 0 {
            log::info!("{hovering} file(s) dragged over the window");
        }
    }
}

/// Whether the modifiers held when files were released pick linked placement: Alt alone.
pub(crate) fn picks_linked_place(mods: egui::Modifiers) -> bool {
    mods.alt && !(mods.ctrl || mods.shift || mods.mac_cmd || mods.command)
}

/// The keys held once a pass's raw input has been applied: the state the last of its modifier events reports, else the
/// one after the pass before. Read before the pass runs. A key let go anywhere in the batch is not counted, and
/// neither is one held at an earlier pass: the events do not say whether a key went up before or after a drop in the
/// same batch, so the ordinary drop is the answer when it is not certain.
fn pass_keys(ctx: &egui::Context, raw: &egui::RawInput) -> egui::Modifiers {
    raw.events.iter().fold(ctx.input(|i| i.modifiers), |held, event| match event {
        egui::Event::ModifiersChanged(changed) => *changed,
        _ => held,
    })
}

/// The keys held on the keyboard right now, as the operating system reports them, where the toolkit leaves them out of a
/// drop. Windows gives a file drop no key state in the events (winit reads the drop's key flags and discards them), and
/// egui learns of a key only while the window has the focus, so Alt held in the application the files come from is
/// missing from both. `None` where there is no such read, and in tests, whose keys come from their events.
#[cfg(all(windows, not(test)))]
fn native_keys() -> Option<egui::Modifiers> {
    use winsafe::{GetAsyncKeyState, co::VK};
    let (alt, ctrl, shift) = (GetAsyncKeyState(VK::MENU), GetAsyncKeyState(VK::CONTROL), GetAsyncKeyState(VK::SHIFT));
    Some(egui::Modifiers { alt, ctrl, shift, mac_cmd: false, command: ctrl })
}

#[cfg(not(all(windows, not(test))))]
fn native_keys() -> Option<egui::Modifiers> {
    None
}

/// The keys held when files from another application were released on the window (#30960).
///
/// The toolkit hands the drop over with its path only, and the drop is routed and queued passes
/// later, so the keys of a later pass may no longer be the ones held at release. The app's
/// `raw_input_hook` notes the keys of the pass that carries the files, and the drop's routing takes
/// them once ([`Self::take_released`]). Where the system tells the keyboard's state
/// ([`native_keys`]), the pass that shows the drop reads it then: it is what was held as the files
/// came in, whether the window had the focus or not. Elsewhere they are the keys the pass's events
/// leave held ([`pass_keys`]). Keys of the passes before the drop never stand in for them: a key let go
/// before the release is not counted, and one let go in the same batch as the release, whose order
/// the events do not give, keeps the ordinary drop.
#[derive(Debug, Default)]
pub(crate) struct DragKeys {
    released: Option<egui::Modifiers>,
}

impl DragKeys {
    /// Notes one pass's input (`raw`, read before the pass runs): when files were dropped on the window in it, the
    /// keys the pass leaves held ([`pass_keys`]), and the keys the system reports ([`native_keys`]).
    pub(crate) fn note_pass(&mut self, ctx: &egui::Context, raw: &egui::RawInput) {
        let dropped = !raw.dropped_files.is_empty();
        self.observe(dropped, pass_keys(ctx, raw), if dropped { native_keys() } else { None });
    }

    /// Notes one pass's input as [`Self::note_pass`] reads it. `modifiers`: the keys the pass leaves held;
    /// `native`: the keys the system reported for this pass's drop, which stand for the release when there are any.
    pub(crate) fn observe(&mut self, dropped: bool, modifiers: egui::Modifiers, native: Option<egui::Modifiers>) {
        if dropped {
            self.released = Some(native.unwrap_or(modifiers));
        }
    }

    /// The keys held at the last release noted, once: a later drop that was not noted gets `None`.
    pub(crate) fn take_released(&mut self) -> Option<egui::Modifiers> {
        self.released.take()
    }
}

/// Where a queued canvas drop goes in its document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasDropTarget {
    /// Use ordinary canvas placement without filling the selected frame.
    Canvas,
    /// Fill the frame under the pointer.
    Frame(photocraft_doc::LayerId),
    /// Place on this artboard, the active one when the files were dropped, centred on it. As in the
    /// reference application, the board under the pointer and the drop point don't matter (#22469).
    Artboard(photocraft_doc::LayerId),
    /// Centre one file on the eligible selection present at drop time (#30958).
    Selection { generation: u64, centre: (f64, f64) },
}

impl CanvasDropTarget {
    fn place_params(self, app: &PhotocraftApp, browser_drop: bool) -> serde_json::Value {
        match self {
            Self::Canvas => serde_json::json!({"frame": false}),
            Self::Frame(id) => serde_json::json!({"frame": id.0}),
            Self::Artboard(id) => serde_json::json!({"frame": false, "artboard": id.0}),
            // The browser lets Place Embedded resolve an active frame when the file arrives.
            Self::Selection { .. } if browser_drop && app.drop_frame_active() => serde_json::json!({}),
            Self::Selection { generation, centre } => {
                let unchanged = app.session.active().and_then(|st| st.doc.selection.as_ref()).is_some_and(|sel| sel.generation() == generation);
                if unchanged {
                    serde_json::json!({"frame": false, "centerOnSelection": true})
                } else {
                    // A queued file keeps its centre even if an earlier placement consumed the selection.
                    serde_json::json!({"frame": false, "center": centre})
                }
            }
        }
    }
}

/// A file dropped on the canvas, waiting its turn to be placed in the document it was dropped on
/// (queued with its [`DocId`] in `drop_places`), or one of several files chosen at once in File ›
/// Place Embedded's dialog, waiting its turn in the document the command was given in.
pub(crate) enum DropPlace {
    /// Destination captured when the file is dropped, before a later pointer move.
    At { source: Box<DropPlace>, target: CanvasDropTarget },
    /// Dropped onto the window (desktop): read from its path, or from the bytes the OS gave.
    File(OsFile),
    /// A single file with a path, dropped on the canvas with Alt alone held at its release ([`DragKeys`]):
    /// placed by Place Linked, once. A PDF is one layer with every page, never split into pages.
    LinkedFile(OsFile),
    /// Read by the shell itself (the browser reads dropped files asynchronously): its name and
    /// contents, delivered through [`Services::place_inbox`](crate::Services::place_inbox).
    Bytes(String, Vec<u8>),
    /// Chosen in File › Place Embedded's dialog (desktop), by its full path: read when its turn
    /// comes and placed as that dialog places a single file. The web's picks carry their contents
    /// and wait as [`Self::Bytes`].
    Path(String),
    /// A multi-page PDF dropped on the canvas (#13136), its pages still to be placed, the next one
    /// first: each is placed as a layer of its own with its own Free Transform, as files dropped
    /// together are, and the rest wait at the front of the queue.
    Pages { source: Box<DropPlace>, pages: Vec<u32> },
}

impl DropPlace {
    /// The file contents held while it waits for its document (a path drop holds none yet).
    fn queued_bytes(&self) -> usize {
        match self {
            Self::At { source, .. } | Self::Pages { source, .. } => source.queued_bytes(),
            Self::File(f) | Self::LinkedFile(f) => f.bytes.as_ref().map_or(0, |b| b.len()),
            Self::Path(_) => 0,
            Self::Bytes(_, bytes) => bytes.len(),
        }
    }

    /// Whether it holds its file's contents while it waits (a browser drop); a path drop is read
    /// only when its turn comes.
    fn holds_bytes(&self) -> bool {
        match self {
            Self::At { source, .. } | Self::Pages { source, .. } => source.holds_bytes(),
            Self::File(f) | Self::LinkedFile(f) => f.bytes.is_some(),
            Self::Path(_) => false,
            Self::Bytes(..) => true,
        }
    }
}

/// The most browser drops, each holding its whole file, that can wait for their document to come
/// back in view. Path drops hold only their path and aren't counted: dropping a folder's worth of
/// files on the canvas places them all.
const MAX_QUEUED_DROPS: usize = 32;
/// The most dropped file contents kept in memory while they wait: a browser drop carries its whole
/// file, and anything queued on a document in another tab stays until it is back in view.
const MAX_QUEUED_DROP_BYTES: usize = 256 * 1024 * 1024;

/// Whether the drop queue takes a browser drop of `incoming` bytes when it holds `queued` of them
/// and `bytes` in all.
fn queue_takes_drop(queued: usize, bytes: usize, incoming: usize) -> bool {
    queued < MAX_QUEUED_DROPS && bytes.saturating_add(incoming) <= MAX_QUEUED_DROP_BYTES
}

/// The most pages of one PDF dropped on the canvas that are placed, each as its own layer: the
/// PDF importer's limit for one import.
const MAX_DROPPED_PDF_PAGES: usize = 16;

/// Whether `name` is a PDF's (`.pdf`, any case). Only those are read for their pages when dropped
/// on the canvas; other artwork that is a PDF inside (`.ai`) is placed as one layer, as before.
fn is_pdf_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
}

/// The pages of a PDF with `total` pages that a canvas drop places, one layer each (#13136):
/// Preferences › File Handling's PDF page range (every page by default, as File › Open imports
/// them), the first [`MAX_DROPPED_PDF_PAGES`] of it. Also how many pages the range holds.
fn pdf_drop_range(total: u32, first_page: u32, last_page: u32) -> (Vec<u32>, usize) {
    let first = first_page.max(1);
    // A last page before the first is the first, as the importer reads the range.
    let last = if last_page == 0 { total } else { last_page.max(first).min(total) };
    let in_range = (first..=last).count();
    ((first..=last).take(MAX_DROPPED_PDF_PAGES).collect(), in_range)
}

/// Whether the shell's place inbox, holding `files` files of `bytes` bytes together, takes one more
/// of `incoming` bytes: the limits of the drop queue it is drained into, so browser reads that
/// finish between two frames can't hold more than the queue itself would.
pub fn place_inbox_takes(files: usize, bytes: usize, incoming: usize) -> bool {
    queue_takes_drop(files, bytes, incoming)
}

/// `warnings` from an import, plus one for each font family the active document's type uses that
/// isn't installed (#4559): Photoshop warns about missing fonts as a file opens, and the CLI and
/// automation already report them; the type would otherwise silently render in a fallback face.
pub(crate) fn with_missing_fonts(app: &PhotocraftApp, warnings: Vec<String>) -> Vec<String> {
    match app.session.active() {
        Some(st) => with_missing_fonts_of(&st.doc, warnings),
        None => warnings,
    }
}

/// [`with_missing_fonts`] for `doc` itself: a file held back for its profile prompt
/// (`open_prompt`) isn't the active document yet.
pub(crate) fn with_missing_fonts_of(doc: &photocraft_doc::Document, mut warnings: Vec<String>) -> Vec<String> {
    for w in photocraft_engine::type_extra_cmds::missing_font_warnings(doc) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }
    warnings
}

/// A dropped file's name ("dropped" when it has none).
fn dropped_name(f: &OsFile) -> String {
    if f.name.is_empty() { "dropped".into() } else { f.name.clone() }
}

/// `path` as the `String` file paths are carried in, or what to tell the user when its name isn't
/// valid Unicode (#6601): non-UTF-8 bytes on Linux, an unpaired surrogate on Windows. A lossy copy
/// would name another file, so Open would fail with "No such file" and Save would write a second,
/// renamed file beside the original. `saving`: the path is to be written to.
pub fn path_text(path: &std::path::Path, saving: bool) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        let line = if saving {
            tl!("{path}: the path is not valid Unicode; save under another name.")
        } else {
            tl!("{path}: the path is not valid Unicode; rename the file and open it again.")
        };
        crate::i18n::fmt(line, &[("path", &path.to_string_lossy())])
    })
}

/// The file name of `path` (the document's display name), or `path` itself when it has none.
pub fn display_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| path.to_string())
}

/// Whether the footage's type is unknown. A file named `.gif` goes to the GIF reader for its name
/// alone, which then says that the header is missing.
fn unrecognized_footage_reason(reason: &str) -> bool {
    unrecognized_open_reason(reason) || reason.ends_with("malformed GIF header")
}

/// Why the footage at `path` could not be read, without the path. `None` when the command failed
/// for another reason, such as a document that takes no video layer.
fn footage_read_reason(path: &str, error: &EngineError) -> Option<String> {
    if let EngineError::BadParams { msg, .. } = error {
        if msg == photocraft_engine::video_cmds::NOT_A_SERIES {
            return Some(tl!("This still image is not part of a numbered series.").to_string());
        }
        return Some(msg.clone());
    }
    let text = error.to_string();
    if !text.contains(path) {
        return None;
    }
    let quoted = format!("`{path}`");
    let reason = text.strip_prefix("read ").unwrap_or(&text);
    let reason = reason.strip_prefix(&quoted).or_else(|| reason.strip_prefix(path)).unwrap_or(reason);
    let reason = reason.trim_start_matches([':', ' ']);
    // A memory refusal names the file inside its sentence.
    Some(reason.replace(&format!("“{path}”"), "the file"))
}

/// Whether an import failed over the file's format or data: the reader that gave up names itself first. A file that is
/// only too large or nested too deeply says so, and so does an SVG worker the system could not start.
fn unreadable_format_reason(reason: &str) -> bool {
    let readers = [
        "codec: ",
        "PSD: ",
        "pcraft: ",
        "SVG: ",
        "XCF: ",
        "Krita: ",
        "OpenRaster: ",
        "PDN: ",
        "malformed camera raw: ",
        "unsupported camera raw: ",
        "not a camera raw file",
        "unknown file format: ",
        "unsupported: ",
    ];
    let too_much = ["memory", "limit", "exceed", "budget", "nested", "inflates past", "too large"];
    // Names the file's own text puts in a parser error ('memory' as an entity, say) say nothing about size.
    let said = outside_quotes(reason);
    // A worker the system could not start says nothing about the file, so its own reason is kept.
    let not_started = said.contains("could not start");
    readers.iter().any(|reader| reason.starts_with(reader)) && !not_started && !too_much.iter().any(|word| said.contains(word))
}

/// `text` without the parts it quotes. A mark opens a quote only when no letter or digit comes
/// before it and closes it only when none follows, so the apostrophe of "can't" or "drawing's"
/// quotes nothing. A quote that is never closed hides nothing.
fn outside_quotes(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut said = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let opens = (c == '\'' || c == '"') && (i == 0 || !chars[i - 1].is_alphanumeric());
        let close = opens.then(|| (i + 1..chars.len()).find(|&j| chars[j] == c && chars.get(j + 1).is_none_or(|n| !n.is_alphanumeric()))).flatten();
        match close {
            Some(j) => i = j + 1,
            None => {
                said.push(c);
                i += 1;
            }
        }
    }
    said
}

// Named PSD/PSB/templates deliberately keep the PSD parser's errors for direct callers. Only
// its missing file-header signature means unrecognized content; damaged internal signatures
// (8BIM, etc.) and a recognized 8BPS file's other parse errors must retain their reasons.
fn unrecognized_open_reason(reason: &str) -> bool {
    if reason == "codec: unrecognized image format" {
        return true;
    }
    let Some(signature) = reason.strip_prefix("PSD: invalid signature [").and_then(|s| s.strip_suffix("], expected 8BPS")) else {
        return false;
    };
    let mut values = signature.split(", ");
    let mut found = [0u8; 4];
    for byte in &mut found {
        let Some(text) = values.next() else { return false };
        let Ok(value) = text.parse::<u8>() else { return false };
        if text != value.to_string() {
            return false;
        }
        *byte = value;
    }
    values.next().is_none() && &found != b"8BPS"
}

/// One failed file, rendered by the shared alert. Distinct instances keep a multi-file open's
/// errors separate; a plain HostedAlert has one fixed identity and would replace the earlier file.
struct OpenFailureAlert {
    id: DialogId,
    alert: HostedAlert,
}

impl StackDialog for OpenFailureAlert {
    type Result = ();

    fn id(&self) -> DialogId {
        self.id
    }
    fn instance(&self) -> Option<DialogId> {
        Some(self.id)
    }
    fn key(&self) -> Option<&str> {
        self.alert.key()
    }
    fn json_fields(&self) -> Option<serde_json::Value> {
        self.alert.json_fields()
    }
    fn confirm(&mut self, ctx: &egui::Context) -> Option<()> {
        self.alert.confirm(ctx)
    }
    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<()>> {
        ui.push_id(self.id, |ui| self.alert.show(ui, stack)).inner
    }
}

/// Acknowledgements contain no command; drain every completed occurrence without reopening it.
pub(crate) fn take_open_alerts(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    while app.framework.dialogs.take_keyed::<OpenFailureAlert>().is_some() {}
}

impl PhotocraftApp {
    /// Open `bytes` read from the file at `path`: the document is named after the file, keeps
    /// `path` for File › Save unless it is a derivative preview, and `path` goes to the top of Open Recent. Returns the import
    /// warnings (also shown to the user).
    pub fn open_file(&mut self, path: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
        #[cfg(not(target_arch = "wasm32"))]
        self.doc_watch.forget_reading(path);
        self.open_file_placed(path, bytes, None, None)
    }

    /// [`Self::open_file`] for a file dropped on a tab slot or opened as one of a set.
    pub(crate) fn open_file_placed(
        &mut self,
        path: &str,
        bytes: &[u8],
        slot: Option<usize>,
        order: Option<crate::jobs_ui::OpenOrder>,
    ) -> Result<Vec<String>, String> {
        // Brushes/gradients go to the preset libraries (no document, no Open Recent entry).
        if let Some(r) = crate::preset_files_ui::open(self, path, bytes) {
            return r.map(|()| Vec::new());
        }
        // Read before the bytes are decoded, so the type in them lays out in its own fonts.
        let fonts = photocraft_engine::document_fonts::activate(std::path::Path::new(path));
        if self.background_jobs {
            // The path and Open Recent are recorded when the background open finishes.
            crate::jobs_ui::start_open(self, &display_name(path), Some(path.to_string()), crate::jobs_ui::bytes(bytes), slot, order)?;
            return Ok(fonts.warnings);
        }
        self.open_bytes_placed_with(&display_name(path), bytes, Some(path), slot, order, fonts.warnings)
    }

    /// Record that the active document was just opened from `path`: File › Save writes back to it
    /// (unless it's a template or derivative preview) and it goes to the top of Open Recent.
    pub(crate) fn opened_from(&mut self, path: &str) {
        self.opened_from_listed(path, Some(path));
    }

    /// [`Self::opened_from`], with `recent` the path Open Recent lists for it (`None`: not listed).
    /// An automation open is requested by a root-relative path, which names nothing outside
    /// automation, so it lists where the file is on disk instead.
    pub(crate) fn opened_from_listed(&mut self, path: &str, recent: Option<&str>) {
        if !is_template(path)
            && let Some(st) = self.session.active_mut()
            && !st.source_read_only
        {
            st.path = Some(path.to_string());
            let doc = st.doc.id;
            self.record_disk_stamp(doc, path);
            #[cfg(not(target_arch = "wasm32"))]
            self.doc_watch.opened(doc, path);
        }
        if let Some(recent) = recent {
            self.push_recent(recent);
        }
    }

    /// The name a file called `name` opens under: its own, or the first free "Untitled-N" for a
    /// template.
    pub(crate) fn open_name(&self, name: &str) -> String {
        if !is_template(name) {
            return name.to_string();
        }
        untitled_name(tl!("Untitled"), |n| self.session.documents().iter().any(|d| d.doc.name == n) || self.jobs.opens.iter().any(|o| o.name == n))
    }

    /// Open the SVG at `path` drawn at `scale` × its own size (the Open SVG dialog's answer and
    /// `file.open`'s `svgScale`, #8910), its tab at `slot`.
    pub fn open_svg_scaled(&mut self, path: &str, scale: f32, slot: Option<DropSlot>) -> Result<Vec<String>, String> {
        if !(scale.is_finite() && scale > 0.0) {
            return Err(format!("{scale} is not a size an SVG can open at"));
        }
        self.session.svg_open_scale = Some(scale);
        let r = self.open_path_placed(path, None, slot);
        self.session.svg_open_scale = None;
        r
    }

    /// Read and open the file at `path` (see [`open_file`](Self::open_file)).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(&mut self, path: &str) -> Result<Vec<String>, String> {
        self.open_path_placed(path, None, None)
    }

    /// [`Self::open_path`] for a file dropped on a tab slot or opened as one of a set: the slot
    /// and order survive an inline memory/profile prompt and the document's final placement.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_path_placed(&mut self, path: &str, slot: Option<usize>, order: Option<crate::jobs_ui::OpenOrder>) -> Result<Vec<String>, String> {
        self.open_path_guessed(path, slot, order, None)
    }

    /// [`Self::open_path_placed`] for a queued open: `guess` is the answer already asked for its file
    /// ([`crate::jobs_ui::PendingOpen::may_be_raw`]), kept by the open so the file isn't read again.
    #[cfg(not(target_arch = "wasm32"))]
    fn open_path_guessed(
        &mut self,
        path: &str,
        slot: Option<usize>,
        order: Option<crate::jobs_ui::OpenOrder>,
        guess: Option<crate::jobs_ui::RawGuess>,
    ) -> Result<Vec<String>, String> {
        if self.show_if_open(path) {
            return Ok(Vec::new());
        }
        self.doc_watch.reading(path);
        // Documents opening in the background are read on the worker too (a 2 GB PSB read
        // would block the window). ABR imports use their own bounded reader below.
        let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        // The native ABR importer bounds both its background absolute-path read
        // and the byte snapshot retained for a relative path.
        if ext == "abr"
            && let Some(result) = crate::preset_files_ui::open_path(self, path)
        {
            return result.map(|()| Vec::new());
        }
        if self.background_jobs && !crate::preset_files_ui::PRESET_EXTS.contains(&ext.as_str()) {
            crate::jobs_ui::start_open_guessed(
                self,
                &display_name(path),
                Some(path.to_string()),
                photocraft_engine::jobs::OpenSource::Path(path.to_string()),
                slot,
                order,
                guess,
            )?;
            return Ok(Vec::new());
        }
        let bytes = photocraft_format::read_file(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
        // The Open SVG dialog opens only the version it measured (#8910), checked after the read
        // here and by the worker's own open above.
        if let Some(expected) = self.session.svg_open_source.take()
            && !expected.matches_source(&photocraft_engine::jobs::OpenSource::Path(path.to_string()))
        {
            return Err(photocraft_engine::EngineError::SourceChanged { name: display_name(path) }.to_string());
        }
        self.open_file_placed(path, &bytes, slot, order)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn open_path(&mut self, path: &str) -> Result<Vec<String>, String> {
        Err(format!("cannot open paths on the web: {path}"))
    }

    /// The web has no filesystem paths: a drop read by the shell arrives as bytes.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn open_path_placed(&mut self, path: &str, _slot: Option<usize>, _order: Option<crate::jobs_ui::OpenOrder>) -> Result<Vec<String>, String> {
        Err(format!("cannot open paths on the web: {path}"))
    }

    /// Open several files, reporting each failure to the user instead of stopping. Relative paths
    /// are resolved against the working directory so the remembered path stays valid. The files
    /// open in name order ([`natural_cmp`]: `File_2` before `File_10`), and their tabs keep that
    /// order however long each takes to open in the background (#3248). Returns how many opened.
    pub fn open_paths(&mut self, paths: &[String]) -> usize {
        // They open once the scratch disks are settled (`prefs_ui::startup::recovery`).
        if crate::prefs_ui::scratch_launch_waiting(self) {
            self.prefs_rt.held_launch_files.push(paths.to_vec());
            return 0;
        }
        let mut paths: Vec<String> = paths.iter().map(|p| absolute(p)).collect();
        paths.sort_by(|a, b| natural_cmp(a, b));
        self.open_paths_in_order(&paths)
    }

    /// [`Self::open_paths`] without the name sort: the files open in the order given and the last
    /// one is the active document. File › Open uses it, so files picked together open as picked.
    pub fn open_paths_in_order(&mut self, paths: &[String]) -> usize {
        // The command line's files open before the first frame, which otherwise applies the
        // interface language: their status lines and notices would come out in English.
        crate::i18n::set_current(crate::i18n::Lang::from_pref(&self.session.prefs().interface.language));
        let paths: Vec<String> = paths.iter().map(|p| absolute(p)).collect();
        let batch = crate::jobs_ui::begin_batch(self);
        let mut opened = 0;
        for (seq, abs) in paths.iter().enumerate() {
            // Not a member of the set: its tab is already in place.
            if self.show_if_open(abs) {
                continue;
            }
            let order = crate::jobs_ui::OpenOrder { batch, seq };
            // The order travels with the open: a background tab, an inline document, or a memory
            // prompt that is answered later all place the file at its place in the set.
            match self.open_path_placed(abs, None, Some(order)) {
                Ok(_) => opened += 1,
                // At the background job limit the file waits its turn instead of failing: queued
                // batch opens start as running jobs end (#23908).
                Err(e) if crate::jobs_ui::is_job_limit_error(&e) => {
                    self.jobs.pending_opens.push_back(crate::jobs_ui::PendingOpen {
                        path: abs.clone(),
                        order: Some(order),
                        may_be_raw: crate::jobs_ui::RawGuess::of_queued_path(abs),
                    });
                }
                Err(e) => self.open_failed_in_batch(abs, &e, Some(order)),
            }
        }
        crate::jobs_ui::end_batch(self);
        opened
    }

    /// Show the document already open from the file at `path`, or its tab while it is still
    /// opening in the background, as Photoshop does, rather than open a second copy bound to the
    /// same file (#6598). True when there was one.
    pub(crate) fn show_if_open(&mut self, path: &str) -> bool {
        let canon = canonical(path);
        let same = |p: &str| same_file(p, path, canon.as_deref());
        if let Some(i) = self.session.documents().iter().position(|d| d.path.as_deref().is_some_and(same)) {
            self.session.set_active(i);
            // A file opened next in the same set, with no frame in between, starts with this
            // document's View › Snap To targets (#19610).
            crate::view_cmds::sync_snap_to(self);
            self.jobs.focus = None;
        } else if let Some(o) = self.jobs.opens.iter().find(|o| o.path.as_deref().is_some_and(|p| !is_template(p) && same(p))) {
            // A template still loading opens as another Untitled, as it does once loaded.
            self.jobs.focus = Some(o.job);
        } else if self.held_memory_prompts.iter().any(|m| m.path.as_deref().is_some_and(|p| !is_template(p) && same(p))) {
            // The file's high-memory prompt is already waiting: show it, don't queue a second
            // prompt and a second open for the same file. A template still opens again as
            // another Untitled, like one that is still loading.
            crate::open_prompt::advance_memory(self);
            self.ui.chrome.home = None;
            return true;
        } else {
            return false;
        }
        // The document count didn't change, so the Home screen wouldn't give way by itself.
        self.ui.chrome.home = None;
        true
    }

    /// Report one failed open in an OK alert, naming its source file once. Pass the source path
    /// when available so its exact prefix can be removed from filesystem read errors too.
    pub fn open_failed(&mut self, source: &str, err: &str) {
        self.open_failed_in_batch(source, err, None);
    }

    /// [`Self::open_failed`] for one member of a set opened together: its message joins the set's
    /// grouped alert instead of its own modal, shown when the set finishes (#23908). The status
    /// line still names the latest failure at once.
    pub(crate) fn open_failed_in_batch(&mut self, source: &str, err: &str, order: Option<crate::jobs_ui::OpenOrder>) {
        let msg = self.open_failure_message(source, err);
        log::warn!("{msg}");
        self.ui.status = msg.clone();
        self.ui.status_error = true;
        if let Some(order) = order
            && crate::jobs_ui::note_batch_failure(self, order, msg.clone())
        {
            return;
        }
        self.show_open_failure_alerts(vec![msg]);
    }

    /// The one alert line a failed open reports, naming its source file once (its exact prefix
    /// removed from filesystem read errors too).
    fn open_failure_message(&self, source: &str, err: &str) -> String {
        let name = display_name(source);
        let source_prefix = format!("{source}: ");
        let name_prefix = format!("{name}: ");
        // The native background importer wraps its path-prefixed read error in the file name.
        let wrapped_source_prefix = format!("{name}: {source}: ");
        let reason = (source != name)
            .then(|| err.strip_prefix(&wrapped_source_prefix))
            .flatten()
            .or_else(|| err.strip_prefix(&source_prefix))
            .or_else(|| err.strip_prefix(&name_prefix))
            .unwrap_or(err);
        if unrecognized_open_reason(reason) {
            crate::i18n::fmt(tl!("Could not open \"{name}\" because PhotoCraft does not recognize this type of file."), &[("name", &name)])
        } else {
            let template = "Couldn't open {name}: {error}";
            crate::i18n::fmt(tl!(template), &[("name", &name), ("error", reason)])
        }
    }

    /// Show a file that Layer ▸ Video Layers ▸ New Video Layer from File… could not read in an OK
    /// alert, and return the alert's text. An error that is not about the file is returned unchanged.
    pub(crate) fn footage_read_failed(&mut self, path: &str, error: &EngineError) -> String {
        let Some(reason) = footage_read_reason(path, error) else { return error.to_string() };
        let name = display_name(path);
        let message = if unrecognized_footage_reason(&reason) {
            crate::i18n::fmt(tl!("PhotoCraft cannot read \"{name}\" as footage."), &[("name", &name)])
        } else {
            let template = "PhotoCraft cannot read \"{name}\" as footage: {error}";
            crate::i18n::fmt(tl!(template), &[("name", &name), ("error", &reason)])
        };
        self.show_open_failure_alerts(vec![message.clone()]);
        message
    }

    /// Show a file that Relink to File… could not read in an OK alert, and return the alert's text (#31767). An error
    /// that is not about the file's contents is returned unchanged.
    pub(crate) fn relink_read_failed(&mut self, path: &str, error: String) -> String {
        use photocraft_engine::smart_cmds::{is_vector_artwork_reason, unreadable_contents_reason};
        let name = display_name(path);
        // Too little memory to draw the contents is told before they are read, as a sentence that names the file itself.
        if error.starts_with("Not enough memory to") {
            log::warn!("{name}: {error}");
            let message = crate::i18n::fmt(tl!("Could not relink the smart object: {error}"), &[("error", &error)]);
            self.show_open_failure_alerts(vec![message.clone()]);
            return message;
        }
        let Some(reason) = unreadable_contents_reason(path, &error) else { return error };
        log::warn!("{name}: {reason}");
        let message = if unreadable_format_reason(reason) {
            crate::i18n::fmt(tl!("Could not relink the smart object: \"{name}\" is damaged or in a format PhotoCraft cannot open."), &[("name", &name)])
        } else if is_vector_artwork_reason(reason) {
            let template =
                "Could not relink the smart object to \"{name}\": PhotoCraft cannot open AI, PDF or EPS artwork. Choose an SVG, PNG, PSD or .pcraft file.";
            crate::i18n::fmt(tl!(template), &[("name", &name)])
        } else {
            // Too large or too deeply nested, say: the file itself may be fine.
            let template = "Could not relink the smart object to \"{name}\": {error}";
            crate::i18n::fmt(tl!(template), &[("name", &name), ("error", reason)])
        };
        self.show_open_failure_alerts(vec![message.clone()]);
        message
    }

    /// Show failed opens in one OK alert, one line per file (#23908).
    pub(crate) fn show_open_failure_alerts(&mut self, failures: Vec<String>) {
        if failures.is_empty() {
            return;
        }
        let id = crate::jobs_ui::open_failure_id(self);
        self.framework.dialogs.open(OpenFailureAlert { id, alert: HostedAlert::new(Alert::new("PhotoCraft", failures.join("\n"))) });
    }

    /// Start queued batch opens while job slots are free, in the order given: a refusal at the
    /// limit keeps the file queued for the next freed slot, any other failure is reported with
    /// its set (#23908).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn drain_pending_opens(&mut self) {
        while let Some(next) = self.jobs.pending_opens.front() {
            let (path, order, guess) = (next.path.clone(), next.order, next.may_be_raw.clone());
            match self.open_path_guessed(&path, None, order, Some(guess)) {
                Ok(_) => {
                    self.jobs.pending_opens.pop_front();
                    // An open that finished without a job leaves no later event to end the batch.
                    crate::jobs_ui::end_batch(self);
                }
                Err(e) if crate::jobs_ui::is_job_limit_error(&e) => break,
                Err(e) => {
                    self.jobs.pending_opens.pop_front();
                    self.open_failed_in_batch(&path, &e, order);
                    crate::jobs_ui::end_batch(self);
                }
            }
        }
    }

    /// Queued opens only exist where paths open in the background; elsewhere the queue is empty.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn drain_pending_opens(&mut self) {}

    /// Show "Couldn't place <name>: <error>" as an error (status bar + notice).
    pub fn place_failed(&mut self, name: &str, err: &str) {
        self.failed(crate::i18n::fmt(tl!("Couldn't place {name}: {error}"), &[("name", name), ("error", err)]));
    }

    /// Log `msg` and show it as an error (status bar + notice).
    fn failed(&mut self, msg: String) {
        log::warn!("{msg}");
        notices::error(self, msg);
    }

    /// Tells that an Alt drop cannot link a file that has no path. It is placed as any other drop is,
    /// by Preferences › General's smart object choice, so the notice does not name what it becomes.
    fn warn_pathless_link(&mut self, name: &str) {
        notices::io_warnings(self, name, &[tl!("Cannot link a file without a path. PhotoCraft will place it as usual instead.").into()]);
    }

    /// Files dropped onto the window, routed by `to` ([`DropTo`]). Preset files (brushes,
    /// gradients) always go to their libraries. A native drop carries an absolute path, read in
    /// bounded reads (#375); a drop without a path carries its bytes.
    ///
    /// Files dropped together to be opened are taken in name order ([`natural_cmp`]: `page_2`
    /// before `page_10`), not the order the OS happens to list them in, and their tabs keep that
    /// order however long each takes to open in the background (#12806). Files dropped on the
    /// canvas are placed in the order they arrive.
    pub(crate) fn open_dropped(&mut self, ctx: &egui::Context, files: Vec<OsFile>, to: DropTo) {
        // Files dragged in from another app's window bring PhotoCraft to the front and give it the keyboard, as
        // Photoshop does, instead of leaving it behind the source (#5687). A drop on a floating panel's window
        // brings the main window.
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        // The keys held when the files were released, noted by the frame hook; the keys of this pass only when the drop
        // was never noted (a call that did not come from a window drop).
        let released = self.drag_keys.take_released().unwrap_or_else(|| ctx.input(|i| i.modifiers));
        let linked = files.len() == 1 && picks_linked_place(released);
        let mut files: Vec<(String, OsFile)> = files.into_iter().map(|f| (dropped_name(&f), f)).collect();
        if !matches!(to, DropTo::Canvas { .. }) {
            files.sort_by(|a, b| natural_cmp(&a.0, &b.0));
        }
        // The log tells a drop that never reached the app (the operating system, or an elevated
        // process, refused it) from one the app routed (#10492). File names stay out of it.
        log::info!("{} file(s) dropped on the window: {to:?}", files.len());
        let single_placement = matches!(files.as_slice(), [(name, _)] if to.route(name) == DropRoute::Place);
        let target = self.canvas_drop_target(to, single_placement);
        let mut slot = match to {
            DropTo::Slot(slot) => Some(slot),
            DropTo::Canvas { .. } | DropTo::Window => None,
        };
        // A separate canvas drop must neither apply a live placement nor wait unseen behind
        // it (#30964). A plain Free Transform still applies first (#4833).
        let mut refused = false;
        if matches!(to, DropTo::Canvas { .. })
            && self.ui.transform.is_some()
            && !self.place_refused()
            && files.iter().any(|(name, _)| to.route(name) == DropRoute::Place)
        {
            if self.placement_is_live() {
                // Only the files to place are refused: presets dropped with them still install.
                self.failed(tl!("Finish placing the current file or cancel before dropping another file.").to_owned());
                refused = true;
            } else {
                crate::transform_tool::commit(self);
            }
        }
        // Away from the tab strip the files are a set opened together, like File › Open's: a
        // file that opens sooner than one before it still gets its tab after it. On the strip
        // each file carries its own slot instead.
        // A waiting SVG has no tab yet, so a set dropped on the tab strip with one in it places each member as
        // it opens, by its order in the set and the tabs still open then (#8910).
        let batch = match slot {
            None => Some(crate::jobs_ui::begin_batch(self)),
            Some(at)
                if files.iter().any(|(_, f)| f.path.as_deref().filter(|p| p.is_absolute()).and_then(|p| p.to_str()).is_some_and(crate::svg_open_ui::asks)) =>
            {
                slot = None;
                Some(crate::jobs_ui::begin_drop_batch(self, at))
            }
            Some(_) => None,
        };
        for (seq, (name, f)) in files.into_iter().enumerate() {
            let source = f.path.as_deref().filter(|path| path.is_absolute()).map(|path| path.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
            let route = to.route(&name);

            if refused && route == DropRoute::Place {
                continue;
            }
            if let Some(why) = f.path.as_deref().and_then(folder_error) {
                match route {
                    DropRoute::Place => self.failed(crate::i18n::fmt(tl!("Couldn't place {name}: {error}"), &[("name", &name), ("error", &why)])),
                    DropRoute::Open => self.open_failed(&source, &why),
                }
                continue;
            }
            if route == DropRoute::Place {
                if self.refuse_place().is_some() {
                    continue;
                }
                if let Some(doc) = self.session.active().map(|st| st.doc.id) {
                    let source = if linked && f.path.as_deref().is_some_and(|path| path.is_absolute()) {
                        DropPlace::LinkedFile(f)
                    } else {
                        if linked {
                            self.warn_pathless_link(&name);
                        }
                        DropPlace::File(f)
                    };
                    self.queue_drop(doc, DropPlace::At { source: Box::new(source), target });
                }
                continue;
            }
            let order = batch.map(|batch| crate::jobs_ui::OpenOrder { batch, seq });
            match self.open_dropped_file(&f, &name, slot, order) {
                Ok(true) => slot = slot.map(|s| s + 1),
                Ok(false) => {}
                Err(e) => self.open_failed(&source, &e),
            }
        }
        if batch.is_some() {
            crate::jobs_ui::end_batch(self);
        }
    }

    /// The pointer position (where a web or window-wide drop lands), from the OS cursor service when available, falling back to egui's
    /// last-known pointer position (e.g. on Wayland).
    pub(crate) fn cursor_pos(&mut self, ctx: &egui::Context) -> Option<egui::Pos2> {
        self.services.cursor_pos.as_mut().and_then(|f| f(ctx)).or_else(|| ctx.input(|i| i.pointer.latest_pos()))
    }

    /// Which of the files called `names`, dropped onto the window just now, are placed on the
    /// canvas under the pointer rather than opened, for a shell that reads dropped files itself
    /// (the browser reads them asynchronously, so the web shell can't hand them to
    /// [`open_dropped`](Self::open_dropped)). It delivers those through
    /// [`Services::place_inbox`](crate::Services::place_inbox) and the rest through
    /// [`Services::inbox`](crate::Services::inbox). The pointer comes from
    /// [`cursor_pos`](Self::cursor_pos). While a placement is being edited, the files to place are refused
    /// ([`CanvasDropFate::Refused`]) and the others go on.
    /// A plain Free Transform is applied first (#4833). A canvas drop activates the document that
    /// canvas shows, so the active document is the one the files are placed in.
    ///
    /// `released` is the keys the shell saw held with the drop (the browser's drop event), not the keys
    /// of this pass: a single file dropped with Alt alone can't be linked without a path, so it gets a
    /// notice that it is placed as usual.
    pub fn dropped_on_canvas(&mut self, ctx: &egui::Context, names: &[String], released: egui::Modifiers) -> (Vec<CanvasDropFate>, Option<CanvasDropTarget>) {
        let at = self.cursor_pos(ctx);
        let mut to = self.drop_to(ctx, at);
        // The files go to the document the canvas shows there, which the drop activates, as on the desktop
        // (`canvas::window_drop::open`): on a pane of an n-up or Tile arrangement that pane's document; on the single
        // canvas while the active document floats, the docked document it shows (#24251).
        if matches!(to, DropTo::Canvas { .. })
            && let Some(p) = at
            && crate::canvas::window_drop::activate_shown(self, p)
        {
            to = self.drop_to(ctx, at);
        }
        let canvas = matches!(to, DropTo::Canvas { .. });
        let mut places: Vec<CanvasDropFate> =
            names.iter().map(|n| if canvas && to.route(n) == DropRoute::Place { CanvasDropFate::Place } else { CanvasDropFate::Open }).collect();
        let destination = match self.canvas_drop_target(to, matches!(places.as_slice(), [CanvasDropFate::Place])) {
            // Bytes tagged Canvas come from the Place dialog and are not split into pages.
            CanvasDropTarget::Canvas => None,
            CanvasDropTarget::Selection { .. } if self.drop_frame_active() => None,
            target => Some(target),
        };
        if places.contains(&CanvasDropFate::Place) && self.ui.transform.is_some() && !self.place_refused() {
            if self.placement_is_live() {
                // Only the files to place are refused: presets dropped with them still go on.
                self.failed(tl!("Finish placing the current file or cancel before dropping another file.").to_owned());
                for fate in places.iter_mut().filter(|fate| **fate == CanvasDropFate::Place) {
                    *fate = CanvasDropFate::Refused;
                }
            } else {
                crate::transform_tool::commit(self);
            }
        }
        if places == [CanvasDropFate::Place] && picks_linked_place(released) && !self.place_refused() {
            self.warn_pathless_link(&names[0]);
        }
        (places, destination)
    }

    /// Whether the open box is a placement the user is still editing: one whose apply has not
    /// started. While its background commit runs, the drop queues instead, and `commit` waits
    /// for the job.
    fn placement_is_live(&self) -> bool {
        self.ui.transform.as_ref().and_then(|t| t.made) == Some(crate::state::MadeLayer::Place) && crate::transform_tool::committing(self).is_none()
    }

    /// Whether the active layer is a frame or belongs to one, for browser drops with implicit frame routing.
    fn drop_frame_active(&self) -> bool {
        self.session.active().is_some_and(|st| st.active_layer.is_some_and(|id| photocraft_engine::frame_cmds::frame_of(&st.doc, id).is_some()))
    }

    /// Where the placed files in a drop go. Selection placement requires one file in the whole drop.
    fn canvas_drop_target(&self, to: DropTo, single_placement: bool) -> CanvasDropTarget {
        let DropTo::Canvas { at } = to else { return CanvasDropTarget::Canvas };
        if let Some(id) = at.and_then(|p| crate::frame_tool::frame_at(self, p)) {
            return CanvasDropTarget::Frame(id);
        }
        let board = self.session.active().and_then(|st| {
            let id = st.doc.artboard_of(st.active_layer?)?;
            st.doc.layer(id).filter(|board| board.visible).map(|_| id)
        });
        if let Some(id) = board {
            return CanvasDropTarget::Artboard(id);
        }
        // Several files at once and documents with artboards weren't measured with a selection.
        if single_placement
            && let Some(st) = self.session.active()
            && let Some(sel) = st.doc.selection.as_ref()
            && st.doc.artboards().is_empty()
            && let Some(centre) = selection_centre(&st.doc)
        {
            return CanvasDropTarget::Selection { generation: sel.generation(), centre };
        }
        CanvasDropTarget::Canvas
    }

    /// Whether a drop at the pointer ([`cursor_pos`](Self::cursor_pos)) lands on the document tab strip, as of the last
    /// frame. The strip alone knows the slot between two tabs a drop opens in (`DocumentTabsEvent::FilesDropped`), so a
    /// shell that reads dropped files itself leaves those for the framework to deliver.
    pub fn dropped_on_tab_strip(&mut self, ctx: &egui::Context) -> bool {
        let at = self.cursor_pos(ctx);
        at.zip(self.dock_drop_rect).is_some_and(|(p, strip)| strip.contains(p))
    }

    /// Whether the active document takes no placed files (#19764).
    fn place_refused(&self) -> bool {
        self.session.active().is_some_and(|st| photocraft_engine::file_cmds::place_refusal(&st.doc).is_some())
    }

    /// When the active document takes no placed files (#19764, #30967), says why in an OK alert and
    /// returns that message.
    pub(crate) fn refuse_place(&mut self) -> Option<String> {
        let (mode, reason) = self.session.active().and_then(|st| photocraft_engine::file_cmds::place_refusal(&st.doc).map(|r| (st.doc.mode, r)))?;
        let why = match mode {
            photocraft_color::ColorMode::Indexed => tl!("Placing is not available for Indexed Color documents."),
            photocraft_color::ColorMode::Bitmap => tl!("Placing is not available for Bitmap documents."),
            _ => crate::i18n::t(reason),
        };
        crate::dialogs::alerts::alert(self, why);
        Some(why.to_owned())
    }

    /// Where a web-build or window-wide drop at `at` lands (`canvas::window_drop`). Over a
    /// window or dialog it's not the canvas. On the canvas it carries the document point under `at`.
    pub(crate) fn drop_to(&self, ctx: &egui::Context, at: Option<egui::Pos2>) -> DropTo {
        let uncovered = at.is_some_and(|p| {
            ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
                && (self.ui.document_windows.arrangement != Some(craft::behavior::dock::Arrangement::Tile)
                    || crate::canvas::arranged_cells(self, self.last_canvas_rect).is_none_or(|cells| cells.iter().any(|(_, rect)| rect.contains(p))))
        });
        match target_at(at, uncovered, self.drop_canvas_rect, self.session.active().is_some()) {
            DropTo::Canvas { .. } => DropTo::Canvas {
                at: at.and_then(|p| {
                    crate::canvas::document_display::active_view(self).map(|view| {
                        let d = view.to_doc(p);
                        [d.x, d.y]
                    })
                }),
            },
            to => to,
        }
    }

    /// Open one dropped file; with `slot`, its tab goes there (at once, or when a held prompt is
    /// answered), otherwise to its place (`order`) among the files dropped with it. True when it
    /// took the slot.
    fn open_dropped_file(&mut self, f: &OsFile, name: &str, slot: Option<usize>, order: Option<DropSlot>) -> Result<bool, String> {
        let (docs, opens) = (self.session.documents().len(), self.jobs.opens.len());
        let held = self.held_opens.len() + self.held_memory_prompts.len();
        let _drop_scope = PresetDropScope::enter(true);
        // The slot travels with the open through the inline document, a background tab and a
        // memory/profile prompt, so no separate move here can land on another document.
        if let Some(path) = f.path.as_deref().filter(|p| p.is_absolute()) {
            let path = path_text(path, false)?;
            // A dropped SVG asks for its size first (#8910), carrying its order to the open.
            if crate::svg_open_ui::asks(&path) {
                crate::svg_open_ui::ask(self, &path, order)?;
                return Ok(false);
            }
            self.open_path_placed(&path, slot, order)?;
        } else if let Some(bytes) = &f.bytes {
            self.open_bytes_placed(name, bytes, None, slot, order)?;
        } else {
            return Err(tl!("couldn't read the file").to_string());
        }
        if slot.is_none() {
            return Ok(false);
        }
        let took = self.jobs.opens.len() > opens || self.session.documents().len() > docs || self.held_opens.len() + self.held_memory_prompts.len() > held;
        Ok(took)
    }

    /// Place the next file dropped on the canvas and start Free Transform on it, once no other
    /// transform is in progress (so several files are placed and transformed one after another).
    /// With background jobs on (or a session that steps its jobs, as on the web), a file is placed
    /// by a job: the next one waits until that job has landed and its Free Transform has been
    /// applied (see `jobs_ui::finish_place`).
    ///
    /// Each file goes into the document it was dropped on, never into whichever one is active now:
    /// files dropped on a document in another tab wait until it is back in view, and are discarded
    /// (with a message) when it is closed.
    pub(crate) fn place_next_dropped(&mut self, ctx: &egui::Context) {
        // Leave the closed-document notice up for this frame: starting the next queued placement
        // would clear the status bar. The next frame retries the queue, so ask for one at once:
        // another document's files would otherwise wait for the next input event.
        if self.discard_drops_of_closed_documents() {
            if !self.drop_places.is_empty() {
                ctx.request_repaint();
            }
            return;
        }
        // A box still preparing (or its canceled job not yet handled) holds the queue too: the
        // next place would lock the document before a canceled place could be taken back.
        // The web build's drops arrive here without passing `open_dropped`. Refused before the
        // wait for an open transform, so the alert comes when they land.
        if let Some(active) = self.session.active().map(|st| st.doc.id)
            && self.place_refused()
        {
            if self.drop_places.iter().any(|(doc, _)| *doc == active) {
                self.drop_places.retain(|(doc, _)| *doc != active);
                self.refuse_place();
            }
            return;
        }
        while self.ui.transform.is_none() && self.transform_preparing.is_none() && self.jobs.place.is_none() && self.session.active_job().is_none() {
            let Some(active) = self.session.active().map(|st| st.doc.id) else { return };
            let Some((_, next)) = self.drop_places.iter().position(|(doc, _)| *doc == active).and_then(|i| self.drop_places.remove(i)) else {
                return;
            };
            let (next, mut target) = match next {
                DropPlace::At { source, target } => (*source, Some(target)),
                next => (next, None),
            };
            let browser_drop = matches!(&next, DropPlace::Bytes(..));
            // Split PDF drops into pages, keeping every page on the same artboard.
            // A frame takes a single image. Bytes tagged Canvas came from the Place dialog.
            let canvas_drop = match &next {
                DropPlace::File(_) => !matches!(target, Some(CanvasDropTarget::Frame(_))),
                // A linked PDF is one layer that renders every page of its file: Place Linked refuses a `page`.
                DropPlace::Bytes(..) => matches!(target, None | Some(CanvasDropTarget::Artboard(_) | CanvasDropTarget::Selection { .. })),
                _ => false,
            };
            let next = match canvas_drop.then(|| self.dropped_pdf_pages(&next)).flatten() {
                Some(pages) => {
                    // Several pages on a selection weren't measured: each is placed as without one.
                    if pages.len() > 1 && matches!(target, Some(CanvasDropTarget::Selection { .. })) {
                        target = Some(CanvasDropTarget::Canvas);
                    }
                    DropPlace::Pages { source: Box::new(next), pages }
                }
                None => next,
            };
            let params = target.map_or_else(|| serde_json::json!({}), |target| target.place_params(self, browser_drop));
            let (name, placed) = match next {
                DropPlace::At { .. } => {
                    self.failed(tl!("Invalid nested file drop").into());
                    continue;
                }
                DropPlace::File(_) | DropPlace::LinkedFile(_) => self.place_dropped_source(&next, &params),
                DropPlace::Bytes(name, bytes) => {
                    let placed = self.place_bytes_with(&name, bytes, None, &params);
                    (name, placed)
                }
                DropPlace::Path(path) => {
                    let placed = photocraft_format::read_file(std::path::Path::new(&path))
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| self.place_bytes_with(&path, bytes, None, &params));
                    (display_name(&path), placed)
                }
                DropPlace::Pages { source, mut pages } => {
                    if pages.is_empty() {
                        continue;
                    }
                    let page = pages.remove(0);
                    // Never into a frame: each page would replace the one before it there.
                    let mut params = params.clone();
                    params["frame"] = serde_json::Value::Bool(false);
                    params["page"] = serde_json::json!(page);
                    let (name, placed) = self.place_dropped_source(&source, &params);
                    // The next page waits at the front, so the pages land in order before any file
                    // dropped later. A page that fails is reported and the next one placed, as a
                    // page that fails in a background job is.
                    if !pages.is_empty() {
                        let mut rest = DropPlace::Pages { source, pages };
                        if let Some(target) = target {
                            rest = DropPlace::At { source: Box::new(rest), target };
                        }
                        self.drop_places.push_front((active, rest));
                    }
                    (name, placed)
                }
            };
            match placed {
                // Running in the background: Free Transform starts when the layer has landed.
                Ok(started) if crate::jobs_ui::track_place(self, &name, &started) => return,
                Ok(result) => {
                    crate::notices::io_result_warnings(self, &result, &name);
                    if result.get("frame").and_then(serde_json::Value::as_u64).is_some() {
                        continue;
                    }
                    if let Err(e) = crate::transform_tool::begin_placed(self, ctx) {
                        self.ui.status = e;
                    }
                }
                Err(e) => self.place_failed(&name, &e),
            }
        }
    }

    /// The pages a file dropped on the canvas is placed as, one layer each, when it is a PDF of more
    /// than one page (#13136): see [`pdf_drop_range`]. A range of one page places that page alone,
    /// so its layer keeps only that page when it renders again. When the range holds more pages
    /// than are placed, a notice says which were. `None` for any other file, for a PDF of one
    /// page, for a range past its last page and for a PDF that can't be read: it is placed as one
    /// layer, and that place reports what is wrong with it.
    ///
    /// A dropped path is read here, on the UI thread, to count the pages: only a `.pdf` one.
    fn dropped_pdf_pages(&mut self, source: &DropPlace) -> Option<Vec<u32>> {
        let (name, bytes): (String, std::borrow::Cow<'_, [u8]>) = match source {
            DropPlace::File(f) => {
                let name = dropped_name(f);
                if !is_pdf_name(&name) {
                    return None;
                }
                match (&f.bytes, f.path.as_deref().filter(|p| p.is_absolute())) {
                    (Some(bytes), _) => (name, std::borrow::Cow::Borrowed(&**bytes)),
                    (None, Some(path)) => (name, std::borrow::Cow::Owned(photocraft_format::read_file(path).ok()?)),
                    (None, None) => return None,
                }
            }
            DropPlace::Bytes(name, bytes) if is_pdf_name(name) => (display_name(name), std::borrow::Cow::Borrowed(bytes.as_slice())),
            DropPlace::Path(path) if is_pdf_name(path) => {
                (display_name(path), std::borrow::Cow::Owned(photocraft_format::read_file(std::path::Path::new(path)).ok()?))
            }
            _ => return None,
        };
        if !photocraft_io::imports_as_pdf(&name, &bytes) {
            return None;
        }
        let total = u32::try_from(photocraft_io::pdf_page_count(&bytes)?).ok()?;
        let handling = &self.session.prefs().file_handling;
        let (pages, in_range) = pdf_drop_range(total, handling.pdf_first_page, handling.pdf_last_page);
        if total < 2 || pages.is_empty() {
            return None;
        }
        if in_range > pages.len() {
            let (first, last) = (pages[0].to_string(), pages[pages.len() - 1].to_string());
            let warning = crate::i18n::fmt(
                tl!("The PDF has {count} pages in the page range; pages {first} to {last} are placed (the page limit is {limit})"),
                &[("count", &in_range.to_string()), ("first", &first), ("last", &last), ("limit", &MAX_DROPPED_PDF_PAGES.to_string())],
            );
            notices::io_warnings(self, &name, &[warning]);
        }
        Some(pages)
    }

    /// Places a dropped file or one PDF page from where the file is: its path, or the
    /// contents the drop or the browser gave. Returns the file's name and the place's result.
    fn place_dropped_source(&mut self, source: &DropPlace, params: &serde_json::Value) -> (String, Result<serde_json::Value, String>) {
        match source {
            DropPlace::File(f) | DropPlace::LinkedFile(f) => {
                let name = dropped_name(f);
                let placed = if let Some(path) = f.path.as_deref().filter(|p| p.is_absolute()) {
                    path_text(path, false).and_then(|path| {
                        let mut p = params.clone();
                        p["path"] = serde_json::json!(path);
                        let command = if matches!(source, DropPlace::LinkedFile(_)) {
                            // Sized as the ordinary drop is, in a frame too (#30960): only the source differs.
                            p["fitLikeEmbedded"] = serde_json::json!(true);
                            "file.placeLinked"
                        } else {
                            "file.placeEmbedded"
                        };
                        self.run(command, p)
                    })
                } else if let Some(bytes) = &f.bytes {
                    self.place_bytes_with(&name, bytes.to_vec(), None, params)
                } else {
                    Err(tl!("couldn't read the file").to_string())
                };
                (name, placed)
            }
            DropPlace::Bytes(name, bytes) => (name.clone(), self.place_bytes_with(name, bytes.clone(), None, params)),
            DropPlace::Path(path) => {
                let placed = photocraft_format::read_file(std::path::Path::new(path))
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| self.place_bytes_with(path, bytes, None, params));
                (display_name(path), placed)
            }
            DropPlace::At { source, .. } | DropPlace::Pages { source, .. } => self.place_dropped_source(source, params),
        }
    }

    /// File › Place Embedded with several files chosen (#14107): as in the reference application,
    /// each is placed in `doc` in turn, in the order the dialog returned them, with its own Free
    /// Transform and its own history state. They wait in the queue of files dropped on the canvas,
    /// so the next one is placed once the previous one's transform is committed or cancelled (Esc
    /// takes back only that file), and with Skip Transform when Placing all of them are placed at
    /// once. A file that can't be read or placed is reported and the next one placed.
    ///
    /// Every chosen file is queued: the drop queue's admission limits ([`queue_takes_drop`]) are
    /// not applied to them. A desktop pick waits as its path, and a web pick's contents were
    /// already read by the browser when the dialog answered, so refusing it would free nothing
    /// and only lose a file the user chose. Each is released as soon as it is placed, and while
    /// they wait they count against the limit for later drops.
    ///
    /// None of them fills a selected Frame layer (`"frame": false`), as a single file would: each
    /// would replace the previous one's image there, without a box or a layer of its own.
    pub(crate) fn place_picked(&mut self, ctx: &egui::Context, doc: DocId, files: Vec<crate::file_dialog::PickedFile>) {
        for file in files {
            let place = match file {
                crate::file_dialog::PickedFile::Path(path) => DropPlace::Path(path),
                crate::file_dialog::PickedFile::Contents(name, bytes) => DropPlace::Bytes(name, bytes),
            };
            self.drop_places.push_back((doc, DropPlace::At { source: Box::new(place), target: CanvasDropTarget::Canvas }));
        }
        self.place_next_dropped(ctx);
    }

    /// Queue the web drops onto the canvas that the shell has read since the last frame
    /// ([`Services::place_inbox`](crate::Services::place_inbox)), for the document they were
    /// dropped on.
    pub(crate) fn queue_web_places(&mut self) {
        let arrived = self.services.place_inbox.as_ref().map(|q| std::mem::take(&mut *q.lock().unwrap_or_else(|e| e.into_inner()))).unwrap_or_default();
        for (doc, name, bytes, target) in arrived {
            let mut place = DropPlace::Bytes(name, bytes);
            if let Some(target) = target {
                place = DropPlace::At { source: Box::new(place), target };
            }
            self.queue_drop(doc, place);
        }
    }

    /// Queue a canvas drop for the document it was dropped on, keeping the file contents it holds
    /// bounded: files dropped on a document in another tab wait here, and a browser drop carries
    /// its whole file. A path drop holds no contents, so any number of them queue.
    fn queue_drop(&mut self, doc: DocId, place: DropPlace) {
        let held = self.drop_places.iter().filter(|(_, p)| p.holds_bytes()).count();
        let bytes = self.drop_places.iter().fold(0usize, |sum, (_, p)| sum.saturating_add(p.queued_bytes()));
        if place.holds_bytes() && !queue_takes_drop(held, bytes, place.queued_bytes()) {
            self.ui.status = tl!("Dropped files weren't placed: too many are waiting for their document.").into();
            self.ui.status_error = true;
            return;
        }
        self.drop_places.push_back((doc, place));
    }

    /// Drop the queued files whose document has been closed, saying so. True when one was dropped
    /// (the caller lets the notice stand).
    fn discard_drops_of_closed_documents(&mut self) -> bool {
        if self.drop_places.is_empty() {
            return false;
        }
        let before = self.drop_places.len();
        let open: Vec<DocId> = self.session.documents().iter().map(|st| st.doc.id).collect();
        self.drop_places.retain(|(doc, _)| open.contains(doc));
        let discarded = self.drop_places.len() < before;
        if discarded {
            self.ui.status = tl!("Dropped files weren't placed: their document was closed.").into();
            self.ui.status_error = false;
        }
        discarded
    }

    /// Place a file's bytes as a smart object layer (File › Place; `linked`: Place Linked, to that
    /// path), for files that weren't read from a path the command can read. With background jobs
    /// on it starts a job (`{"job", "pending": true}`; see [`crate::jobs_ui::track_place`]).
    ///
    /// As in the reference application, Place Embedded centres the file on a selection, removing
    /// it (#14102); otherwise a place centres it on the part of the canvas in view (#14103).
    pub(crate) fn place_bytes(&mut self, name: &str, bytes: Vec<u8>, linked: Option<String>) -> Result<serde_json::Value, String> {
        let mut params = serde_json::json!({"centerOnSelection": linked.is_none()});
        if let Some(centre) = visible_canvas_centre(self) {
            params["center"] = serde_json::json!(centre);
        }
        self.place_bytes_with(name, bytes, linked, &params)
    }

    /// [`PhotocraftApp::place_bytes`] with the command's `params` (a frame to fill): a job where
    /// places run in the background, else synchronously.
    pub(crate) fn place_bytes_with(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        linked: Option<String>,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let r = if crate::jobs_ui::place_in_background(self) {
            crate::jobs_ui::start_place_bytes(self, name, bytes, linked, params)
        } else {
            photocraft_engine::file_cmds::place_bytes(&mut self.session, name, bytes, linked, params).map_err(|e| e.to_string())
        };
        self.sync_views();
        r
    }

    /// Handle the OS requests queued since the last frame.
    pub(crate) fn drain_os_events(&mut self, ctx: &egui::Context) {
        let events = self.services.os_events.as_mut().map(|f| f()).unwrap_or_default();
        for e in events {
            match e {
                OsEvent::Open(paths) => {
                    self.open_paths(&paths);
                    // Bring the window forward when another app (Finder, the Dock, Explorer via a
                    // second launch) asked us to open. The host restores it from minimized and, on
                    // native Wayland, asks for attention instead of focus.
                    WindowHost::of(ctx).act(egui::ViewportId::ROOT, WindowAction::Focus);
                    ctx.request_repaint();
                }
                OsEvent::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }
}

/// Where a place lands when only part of the canvas is in view (#14103): the centre of the part
/// of the canvas the active view shows, in document pixels. `None` (the canvas centre) when the
/// whole canvas is in view, and in the cases not measured in the reference application: a
/// rotated view, or one that shows the canvas whole on one axis. `None` too when the place fills
/// the active layer's frame, whose `center` is in the frame's own space.
fn visible_canvas_centre(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let view = crate::canvas::document_display::active_view(app)?;
    if view.rotation.abs() > 1e-6 {
        return None;
    }
    let st = app.session.active()?;
    if st.active_layer.is_some_and(|id| photocraft_engine::frame_cmds::frame_of(&st.doc, id).is_some()) {
        return None;
    }
    let size = st.doc.size;
    let shown = view.visible();
    // The shown span of the canvas on one axis, if the view cuts it there.
    let cut = |(lo, hi): (f64, f64), len: u32| {
        let len = f64::from(len);
        let (lo, hi) = (lo.max(0.0), hi.min(len));
        (lo < hi && (lo > 0.0 || hi < len)).then_some((lo + hi) / 2.0)
    };
    Some([cut((shown.x0, shown.x1), size.width)?, cut((shown.y0, shown.y1), size.height)?])
}

/// Order names like a file browser does: runs of digits by their value (`File_2` before
/// `File_10`), everything else case-insensitively; names equal that way fall back to the exact
/// text so the order is total.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let (m, n) = (digit_run(&mut x), digit_run(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(n)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                x.next();
                y.next();
                match c.to_lowercase().cmp(d.to_lowercase()) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
        }
    }
}

/// Take the run of ASCII digits at the front of `it`.
fn digit_run(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut run = String::new();
    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
        run.push(c);
        it.next();
    }
    run
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn absolute(p: &str) -> String {
    std::path::absolute(p).map(|a| a.to_string_lossy().to_string()).unwrap_or_else(|_| p.to_string())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn absolute(p: &str) -> String {
    p.to_string()
}

/// `path` with symlinks, `.` and `..` and (on case-insensitive volumes) letter case resolved;
/// `None` when it can't be (a missing file).
#[cfg(not(target_arch = "wasm32"))]
fn canonical(path: &str) -> Option<std::path::PathBuf> {
    std::fs::canonicalize(path).ok()
}

#[cfg(target_arch = "wasm32")]
fn canonical(_path: &str) -> Option<std::path::PathBuf> {
    None
}

/// Whether an open document's path `p` names the file at `path` (`canon`: its [`canonical`]
/// form). The cheap comparisons come first: `p` is resolved on disk only when they fail, so an
/// open of a file that isn't open costs one resolution per document. A file moved or deleted
/// since it was opened only matches its old path as written.
fn same_file(p: &str, path: &str, canon: Option<&std::path::Path>) -> bool {
    p == path || canon.is_some_and(|c| std::path::Path::new(p) == c || canonical(p).is_some_and(|q| q == c))
}

thread_local! {
    static IN_PRESET_DROP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True while handling a dropped preset file so panel-showing calls leave open panels and front tabs unchanged.
pub(crate) fn in_preset_drop() -> bool {
    IN_PRESET_DROP.with(std::cell::Cell::get)
}

/// Marks the code run while it lives as handling (`true`) or not handling (`false`) a file drop; the
/// previous mark returns when it is dropped.
pub(crate) struct PresetDropScope(bool);

impl PresetDropScope {
    pub(crate) fn enter(dropped: bool) -> Self {
        Self(IN_PRESET_DROP.with(|flag| flag.replace(dropped)))
    }
}

impl Drop for PresetDropScope {
    fn drop(&mut self) {
        IN_PRESET_DROP.with(|flag| flag.set(self.0));
    }
}

impl PhotocraftApp {
    /// Open a file the browser read after it was dropped (the web shell's inbox): presets import as
    /// for [`Self::open_dropped`], without opening or focusing their panels.
    pub(crate) fn open_dropped_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
        let _drop_scope = PresetDropScope::enter(true);
        self.open_bytes(name, bytes)
    }

    /// Open the files the web shell read after they were dropped outside the tab strip.
    pub(crate) fn drain_inbox(&mut self) {
        let arrived: Vec<(String, Vec<u8>)> =
            self.services.inbox.as_ref().map(|q| std::mem::take(&mut *q.lock().unwrap_or_else(|e| e.into_inner()))).unwrap_or_default();
        for (name, bytes) in arrived {
            if let Err(e) = self.open_dropped_bytes(&name, &bytes) {
                self.open_failed(&name, &e);
            }
        }
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod auto_update_tests;
#[cfg(test)]
mod dialog_order_tests;
#[cfg(test)]
#[path = "file_drop_linked_tests.rs"]
mod file_drop_linked_tests;
#[cfg(test)]
#[path = "file_drop_selection_tests.rs"]
mod file_drop_selection_tests;
#[cfg(test)]
#[path = "place_multiple_files_tests.rs"]
mod place_multiple_files_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod web_drop_pane_tests;

#[cfg(test)]
#[path = "file_drop_preset_panels_tests.rs"]
mod file_drop_preset_panels_tests;
#[cfg(test)]
mod unreadable_alert_tests;
