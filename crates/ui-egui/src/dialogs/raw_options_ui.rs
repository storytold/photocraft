//! Raw Options: how File › Open As reads a file as Photoshop Raw (#14051), as the reference
//! application's dialog asks: Describe "<file>": (<n> bytes), the width and height in pixels, the
//! channel count, depth, byte order and header size.
//!
//! A `file.openAs` with `"as": "raw"` and none of the Raw Options fields is parked behind this
//! form on the dialog host when the file isn't a camera raw (those keep opening as they did). OK
//! runs `file.openAs` with the fields, so an action being recorded keeps them and plays back
//! without the dialog; Cancel and Escape open nothing. Automation never sees the dialog: it passes
//! the fields itself.
//!
//! Swap (#29366) exchanges the Width and Height fields and keeps the dialog open; the other fields stay.
//!
//! Guess (#29364) works out a blank size, or the header the size leaves over, from the file size and the fields as
//! they stand ([`photoshop_raw::guess`]), and keeps the dialog open. When nothing fits, nothing changes and no alert
//! shows. Retain When Saving becomes available once Guess has filled in a header, as measured.
//!
//! Not offered, as the reader refuses it (shown greyed out): a Count other than 1, with Interleaved and Last
//! Channel is Transparency, 16 and 32 bits with their Byte Order. Retain When Saving is greyed until Guess fills in a
//! header; there is no Photoshop Raw writer yet, so ticking it changes nothing.
//!
//! Only a camera raw check can need more than the file's first bytes: a TIFF-structured file longer
//! than [`HEAD`] is read off the UI thread ([`Check`]) and the dialog opens when that is done.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::sections::{DialogRole, FooterButton};
use photocraft_io::photoshop_raw::{self, ByteOrder, MAX_SIDE, RawGuess, RawLayout};
use serde_json::{Value, json};

use std::sync::mpsc::{Receiver, TryRecvError};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key.
pub const KIND: &str = "rawOptions";

/// The id of the Swap footer button.
pub(crate) const SWAP: &str = "swap";

/// The id of the Guess footer button.
pub(crate) const GUESS: &str = "guess";

/// The field Guess sets when it fills in the header: Retain When Saving is available from then on while the header
/// is above 0. No row shows it, and [`answer`] leaves it out.
const GUESSED_HEADER: &str = "guessedHeader";

/// Whether the hosted dialog with `key` is Raw Options.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// The title line: Describe "notes.txt": (16 bytes).
pub fn describe(name: &str, len: u64) -> String {
    crate::i18n::fmt(tl!("Describe \"{name}\": ({bytes} bytes)"), &[("name", name), ("bytes", &len.to_string())])
}

/// The form's values for `layout`.
pub(crate) fn fields_of(layout: &RawLayout) -> DialogFields {
    DialogFields::from_pairs([
        ("width", FieldValue::Int(i64::from(layout.width))),
        ("height", FieldValue::Int(i64::from(layout.height))),
        ("channels", FieldValue::Int(i64::from(layout.channels))),
        ("interleaved", FieldValue::Bool(layout.interleaved)),
        ("transparency", FieldValue::Bool(false)),
        ("depth", FieldValue::Text(layout.depth.to_string())),
        ("byteOrder", FieldValue::Text(if layout.byte_order == ByteOrder::IbmPc { "ibm" } else { "mac" }.into())),
        ("header", FieldValue::Int(i64::try_from(layout.header).unwrap_or(i64::MAX))),
        ("retain", FieldValue::Bool(false)),
    ])
}

/// The `file.openAs` params OK runs: the ones that asked, plus every Raw Options field.
pub fn answer(asked: &Value, fields: &DialogFields) -> Value {
    let int = |key: &str, default: i64| fields.int(key).unwrap_or(default).max(0);
    let mut p = asked.clone();
    if let Some(o) = p.as_object_mut() {
        o.insert("width".into(), int("width", 0).into());
        o.insert("height".into(), int("height", 0).into());
        o.insert("channels".into(), int("channels", 1).into());
        o.insert("depth".into(), fields.text("depth").and_then(|d| d.parse::<u32>().ok()).unwrap_or(8).into());
        o.insert("byteOrder".into(), json!(if fields.text("byteOrder") == Some("ibm") { "ibm" } else { "mac" }));
        o.insert("interleaved".into(), fields.get("interleaved").is_none_or(|v| *v == FieldValue::Bool(true)).into());
        o.insert("header".into(), int("header", 0).into());
    }
    p
}

/// Whether `params` ask Open As for the raw type without saying how to read it: no Raw Options
/// field at all (see `photocraft_engine::file_cmds::RAW_LAYOUT_KEYS`).
pub fn asks(params: &Value) -> bool {
    let as_raw =
        params.get("as").or_else(|| params.get("format")).and_then(Value::as_str).is_some_and(|ext| ext.trim_start_matches('.').eq_ignore_ascii_case("raw"));
    as_raw && !photocraft_engine::file_cmds::RAW_LAYOUT_KEYS.iter().any(|key| params.get(*key).is_some_and(|v| !v.is_null()))
}

/// Whether Raw Options is open.
fn is_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(KIND))
}

/// Parks a `file.openAs` that [`asks`] behind Raw Options, unless automation sent it or the file
/// is a camera raw. A file that can't be read (missing, not a regular file, over the open size
/// limit) is left to the engine, which reports it.
pub fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "file.openAs" || app.automation_input || !asks(params) {
        return None;
    }
    let path = params.get("path").and_then(Value::as_str)?;
    // Opened as the engine's Open As opens it (regular files only), but only the first bytes are read here.
    let (head, len) = photocraft_format::read_head(std::path::Path::new(path), HEAD).ok()?;
    if photocraft_io::raw::is_raw(&head) {
        return None;
    }
    if is_open(app) || app.raw_options_check.is_some() {
        return Some(Err(tl!("Raw Options is already open").into()));
    }
    // Every camera raw that isn't a TIFF structure shows in its first bytes.
    let tiff = head.starts_with(b"II") || head.starts_with(b"MM");
    if tiff && len > head.len() as u64 {
        return match Check::start(params.clone(), path, len, app.ctx().clone()) {
            Ok(check) => {
                app.raw_options_check = Some(check);
                Some(Ok(json!({"rawOptions": true})))
            }
            Err(e) => Some(Err(e.to_string())),
        };
    }
    let name = crate::file_open::display_name(path);
    open(app, params.clone(), &name, len);
    Some(Ok(json!({"rawOptions": true})))
}

/// The bytes read on the UI thread to tell a camera raw: every signature, and the whole structure of the
/// TIFF-based ones that keep it at the start of the file.
const HEAD: u64 = 1 << 20;

/// A TIFF-structured file being read off the UI thread, to tell a camera raw whose structure lies
/// past [`HEAD`] from a file to describe in Raw Options.
pub(crate) struct Check {
    asked: Value,
    path: String,
    len: u64,
    /// Whether the file is a camera raw; `None` when it can't be read.
    raw: Receiver<Option<bool>>,
}

impl Check {
    fn start(asked: Value, path: &str, len: u64, ctx: egui::Context) -> std::io::Result<Self> {
        let (tx, raw) = std::sync::mpsc::channel();
        let file = path.to_owned();
        std::thread::Builder::new().name("raw-options-check".into()).spawn(move || {
            let found = photocraft_format::read_file(std::path::Path::new(&file)).ok().map(|bytes| photocraft_io::raw::is_raw(&bytes));
            let _ = tx.send(found);
            ctx.request_repaint();
        })?;
        Ok(Self { asked, path: path.to_owned(), len, raw })
    }
}

/// Takes the answer of a finished [`Check`]: Raw Options opens, or the engine opens the camera raw or
/// reports the file it can't read.
pub(crate) fn poll(app: &mut PhotocraftApp) {
    let Some(check) = app.raw_options_check.take() else { return };
    match check.raw.try_recv() {
        Err(TryRecvError::Empty) => app.raw_options_check = Some(check),
        Ok(Some(false)) => {
            let name = crate::file_open::display_name(&check.path);
            open(app, check.asked, &name, check.len);
        }
        Ok(Some(true) | None) | Err(TryRecvError::Disconnected) => {
            let outcome = app.run_command("file.openAs", check.asked);
            crate::dialogs::alerts::report(app, outcome);
        }
    }
}

/// Opens Raw Options for the file `name` of `len` bytes that `asked` (the `file.openAs` params)
/// names, starting at [`RawLayout::defaults_for`].
pub(crate) fn open(app: &mut PhotocraftApp, asked: Value, name: &str, len: u64) -> DialogId {
    let layout = RawLayout::defaults_for(len);
    let describe = describe(name, len);
    let captured = json!({"asked": asked, "bytes": len});
    params::open_param_unsaved(app, KIND, fields_of(&layout), captured, move |fields: &mut DialogFields| {
        let retain = retain_available(fields);
        ParamDialog::command(KIND, tl!("Raw Options"), rows(&describe, &layout, len, retain)).values(Bind::bound(fields)).extra_buttons(vec![
            (SWAP.to_owned(), FooterButton::new(tl!("Swap").to_string(), DialogRole::Other).letter('S').stays_open(true)),
            (GUESS.to_owned(), FooterButton::new(tl!("Guess").to_string(), DialogRole::Other).letter('G').stays_open(true)),
        ])
    })
}

/// The form's rows. Width, Height and Header Size stop at what a file of `len` bytes can hold.
/// What [`RawLayout::check`] refuses in every file is greyed: the reader takes one
/// channel at 8 bits, where the reference application greys Interleaved, Last Channel is Transparency
/// and Byte Order as well. Retain When Saving is greyed unless `retain` ([`retain_available`]).
fn rows(describe: &str, layout: &RawLayout, len: u64, retain: bool) -> Vec<Param> {
    let size = i64::try_from(len).unwrap_or(i64::MAX);
    // An empty file fits no size: its rows keep the open ranges, as a range with no value in it can't be held to.
    let (least, side) = if size > 0 { (1, size.min(i64::from(MAX_SIDE))) } else { (0, i64::from(MAX_SIDE)) };
    let last_header = (size > 0).then(|| size - 1);
    let options = |pairs: &[(&str, &str)]| pairs.iter().map(|(id, label)| ((*id).to_owned(), Label::from((*label).to_owned()))).collect::<Vec<_>>();
    vec![
        Param::read_only_text("describe", Label::Empty, describe.to_owned()).full_width(),
        Param::section(tl!("Dimensions")),
        Param::new("width", tl!("Width (pixels)"), ParamKind::int(Some(least), Some(side), i64::from(layout.width))),
        Param::new("height", tl!("Height (pixels)"), ParamKind::int(Some(least), Some(side), i64::from(layout.height))),
        Param::section(tl!("Channels")),
        Param::new("channels", tl!("Count"), ParamKind::int(Some(1), Some(1), i64::from(layout.channels))).disabled(),
        Param::new("interleaved", tl!("Interleaved"), ParamKind::bool(layout.interleaved)).disabled(),
        Param::new("transparency", tl!("Last Channel is Transparency"), ParamKind::bool(false)).disabled(),
        Param::section(tl!("Depth")),
        Param::new("depth", tl!("Depth"), ParamKind::radio(options(&[("8", tl!("8 Bits")), ("16", tl!("16 Bits")), ("32", tl!("32 Bits"))]), Some("8".into())))
            .options_in_row()
            .disabled_option("16", tl!("Only 8 bits can be read so far"))
            .disabled_option("32", tl!("Only 8 bits can be read so far")),
        Param::section(tl!("Byte Order")),
        Param::new("byteOrder", tl!("Byte Order"), ParamKind::radio(options(&[("mac", tl!("Mac")), ("ibm", tl!("IBM PC"))]), Some("mac".into())))
            .options_in_row()
            .disabled(),
        Param::section(tl!("Header")),
        Param::new("header", tl!("Size (bytes)"), ParamKind::int(Some(0), last_header, 0)),
        if retain {
            Param::new("retain", tl!("Retain When Saving"), ParamKind::bool(false))
        } else {
            Param::new("retain", tl!("Retain When Saving"), ParamKind::bool(false)).disabled()
        },
    ]
}

/// Whether Retain When Saving can be ticked: Guess filled in the header, and the header is still above 0.
fn retain_available(fields: &DialogFields) -> bool {
    fields.get(GUESSED_HEADER) == Some(&FieldValue::Bool(true)) && fields.int("header").is_some_and(|h| h > 0)
}

/// The layout the fields describe, as OK would read it (a blank or negative side is 0); `None` when a value is past
/// what a [`RawLayout`] holds.
fn layout_of(fields: &DialogFields) -> Option<RawLayout> {
    let p = answer(&json!({}), fields);
    let int = |key: &str| p[key].as_u64().and_then(|v| u32::try_from(v).ok());
    Some(RawLayout {
        width: int("width")?,
        height: int("height")?,
        channels: int("channels")?,
        depth: int("depth")?,
        byte_order: ByteOrder::default(),
        interleaved: true,
        header: p["header"].as_u64()?,
    })
}

/// OK is held while the width or height is missing (0) or the image and its header take more bytes than the file has.
/// An image smaller than the file is left to [`run`] (#29370).
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let opened = params::captured(app, &result.key);
    let layout = answer(&json!({}), &result.fields);
    let value = |key: &str| u128::from(layout[key].as_u64().unwrap_or(0));
    let (width, height) = (value("width"), value("height"));
    if width == 0 || height == 0 {
        return Err(Label::from(tl!("Enter both a width and a height.")));
    }
    let needed = value("header") + width * height * value("channels") * (value("depth") / 8);
    if opened["bytes"].as_u64().is_some_and(|len| needed > u128::from(len)) {
        return Err(Label::from(tl!("The image is larger than the file. Enter a smaller size or header.")));
    }
    Ok(())
}

/// The footer buttons: [`swap`] and [`guess`]. Both keep the dialog open.
pub(crate) fn footer(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    match action {
        SWAP => swap(app, id),
        GUESS => guess(app, id),
        _ => {}
    }
}

/// Guess: fills in what [`photoshop_raw::guess`] works out from the file size and the fields as they stand (a blank
/// size, the height, or the header), or changes nothing. The values are written unchecked; each lies in its row's
/// range, so no range alert follows either way (#29364).
fn guess(app: &mut PhotocraftApp, id: DialogId) {
    let Some(len) = params::captured(app, KIND)["bytes"].as_u64() else { return };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    let Some(found) = layout_of(dialog.fields()).and_then(|layout| photoshop_raw::guess(len, &layout)) else { return };
    match found {
        RawGuess::Size(width, height) => {
            dialog.set_field("width", FieldValue::Int(i64::from(width)));
            dialog.set_field("height", FieldValue::Int(i64::from(height)));
        }
        RawGuess::Height(height) => dialog.set_field("height", FieldValue::Int(i64::from(height))),
        RawGuess::Header(header) => {
            let Ok(header) = i64::try_from(header) else { return };
            dialog.set_field("header", FieldValue::Int(header));
            dialog.set_field(GUESSED_HEADER, FieldValue::Bool(true));
        }
    }
}

/// Swap: Width and Height exchange their values as they stand (a blank one moves too); nothing else changes and the
/// dialog stays open. The values are written unchecked, so no range alert follows (#29366).
fn swap(app: &mut PhotocraftApp, id: DialogId) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    let (width, height) = (dialog.fields().get("width").cloned(), dialog.fields().get("height").cloned());
    for (key, value) in [("width", height), ("height", width)] {
        match value {
            Some(value) => dialog.set_field(key, value),
            None => dialog.clear_field(key),
        }
    }
}

/// OK: opens the file with the fields as set, reporting what [`check`] let through and the engine refuses (an image
/// smaller than the file, a file that changed meanwhile) on the status line. The dialog has closed by then.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let params = answer(&params::captured(app, &result.key)["asked"], &result.fields);
    let outcome = app.run("file.openAs", params);
    crate::dialogs::alerts::report(app, outcome);
}

#[cfg(test)]
#[path = "raw_options_ranges_tests.rs"]
mod range_tests;
#[cfg(test)]
#[path = "raw_options_ui_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "raw_options_stays_open_tests.rs"]
mod stays_open_tests;

#[cfg(test)]
#[path = "raw_options_swap_tests.rs"]
mod swap_tests;

#[cfg(test)]
#[path = "raw_options_guess_tests.rs"]
mod guess_tests;
