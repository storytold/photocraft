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
//! Not measured, so not offered: what Swap and Guess do, and what the reader refuses: 16 and 32
//! bits with their Byte Order (shown greyed out), and Retain When Saving. Count takes any number a
//! file can hold, but OK is held for the ones the reader refuses (anything but 1, 2, 3, 4 or 16, and
//! 16 with Last Channel is Transparency), so no layout is sent that the reader turns down.
//! Interleaved and Last Channel is Transparency are greyed and unticked while Count is 1. Raising
//! Count to 2 or more ticks Interleaved, or puts back the choice made the last time it was 2 or more.
//!
//! Only a camera raw check can need more than the file's first bytes: a TIFF-structured file longer
//! than [`HEAD`] is read off the UI thread ([`Check`]) and the dialog opens when that is done.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_io::photoshop_raw::{ByteOrder, MAX_CHANNELS, MAX_SIDE, RawLayout};
use serde_json::{Value, json};

use std::sync::mpsc::{Receiver, TryRecvError};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key.
pub const KIND: &str = "rawOptions";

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
    let multi = layout.channels >= 2;
    DialogFields::from_pairs([
        ("width", FieldValue::Int(i64::from(layout.width))),
        ("height", FieldValue::Int(i64::from(layout.height))),
        ("channels", FieldValue::Int(i64::from(layout.channels))),
        ("interleaved", FieldValue::Bool(multi && layout.interleaved)),
        ("transparency", FieldValue::Bool(multi && layout.transparency)),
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
        o.insert("transparency".into(), (fields.get("transparency") == Some(&FieldValue::Bool(true))).into());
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
/// names, starting at [`RawLayout::defaults_for`], or at the last confirmed values when that file had the same size (#29367).
pub(crate) fn open(app: &mut PhotocraftApp, asked: Value, name: &str, len: u64) -> DialogId {
    let layout = RawLayout::defaults_for(len);
    let describe = describe(name, len);
    let captured = json!({"asked": asked, "bytes": len});
    let mut start = fields_of(&layout);
    if let Some((_, last)) = app.raw_options_last.as_ref().filter(|(bytes, _)| *bytes == len) {
        let kept: Vec<_> = start.iter().filter_map(|(key, _)| Some((key.to_owned(), last.get(key)?.clone()))).collect();
        kept.into_iter().for_each(|(key, value)| start.set(key, value));
    }
    let opening = start.clone();
    let opening_count = start.int("channels").unwrap_or(1);
    let state = std::sync::Mutex::new(CountState { count: opening_count, interleaved: opening_count < 2 || start.bool("interleaved").unwrap_or(true) });
    params::open_param_unsaved(app, KIND, start, captured, move |fields: &mut DialogFields| {
        let count = {
            let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            follow_count(fields, &opening, &mut state);
            state.count
        };
        ParamDialog::command(KIND, tl!("Raw Options"), rows(&describe, &layout, len, count)).values(Bind::bound(fields))
    })
}

/// What the form remembers between passes to tell a raised Count from values put back.
struct CountState {
    /// Count as of the last pass.
    count: i64,
    /// Interleaved as last set while Count was 2 or more: the choice kept while Count passes through 1.
    interleaved: bool,
}

/// One pass over the Count rules. Count rising from 1 to 2 or more ticks Interleaved, or puts back
/// the choice made the last time Count was 2 or more (typing `16` over a `4` passes through `1`).
/// Values put back whole leave it alone: Reset restores the opening values, and an Undo that
/// restores Interleaved ticked is not a raised Count, which always arrives with it unticked.
/// Count back at 1 greys and unticks Interleaved and Last Channel is Transparency.
fn follow_count(fields: &mut DialogFields, opening: &DialogFields, state: &mut CountState) {
    let count = fields.int("channels").unwrap_or(1);
    let prev = std::mem::replace(&mut state.count, count);
    if count >= 2 {
        if prev < 2 && fields.bool("interleaved") != Some(true) && fields != opening {
            fields.set("interleaved", FieldValue::Bool(state.interleaved));
        }
        state.interleaved = fields.bool("interleaved").unwrap_or(state.interleaved);
    } else if prev >= 2 {
        fields.set("interleaved", FieldValue::Bool(false));
        fields.set("transparency", FieldValue::Bool(false));
    }
}

/// The form's rows. Width, Height, Count and Header Size stop at what a file of `len` bytes can hold.
/// Interleaved and Last Channel is Transparency are enabled while Count is at least 2; 16/32 bits,
/// Byte Order and Retain When Saving stay greyed out.
fn rows(describe: &str, layout: &RawLayout, len: u64, channels: i64) -> Vec<Param> {
    let size = i64::try_from(len).unwrap_or(i64::MAX);
    // An empty file fits no size: its rows keep the open ranges, as a range with no value in it can't be held to.
    let (least, side) = if size > 0 { (1, size.min(i64::from(MAX_SIDE))) } else { (0, i64::from(MAX_SIDE)) };
    let max_channels = size.clamp(1, i64::from(MAX_CHANNELS));
    let last_header = (size > 0).then(|| size - 1);
    let options = |pairs: &[(&str, &str)]| pairs.iter().map(|(id, label)| ((*id).to_owned(), Label::from((*label).to_owned()))).collect::<Vec<_>>();
    let mut interleaved = Param::new("interleaved", tl!("Interleaved"), ParamKind::bool(false));
    let mut transparency = Param::new("transparency", tl!("Last Channel is Transparency"), ParamKind::bool(false));
    if channels < 2 {
        interleaved = interleaved.disabled();
        transparency = transparency.disabled();
    }
    vec![
        Param::read_only_text("describe", Label::Empty, describe.to_owned()).full_width(),
        Param::section(tl!("Dimensions")),
        Param::new("width", tl!("Width (pixels)"), ParamKind::int(Some(least), Some(side), i64::from(layout.width))),
        Param::new("height", tl!("Height (pixels)"), ParamKind::int(Some(least), Some(side), i64::from(layout.height))),
        Param::section(tl!("Channels")),
        Param::new("channels", tl!("Count"), ParamKind::int(Some(1), Some(max_channels), i64::from(layout.channels))),
        interleaved,
        transparency,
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
        Param::new("retain", tl!("Retain When Saving"), ParamKind::bool(false)).disabled(),
    ]
}

/// Why the reader would refuse the Count, depth and Last Channel is Transparency of `params` (from [`answer`]),
/// by the reader's own rule ([`RawLayout::supported`]); `None` when it opens them.
fn unreadable(params: &Value) -> Option<String> {
    let number = |key: &str| u32::try_from(params[key].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
    let mut layout = RawLayout::defaults_for(0);
    layout.channels = number("channels");
    layout.depth = number("depth");
    layout.transparency = params["transparency"].as_bool().unwrap_or(false);
    layout.supported().err()?;
    Some(if layout.depth != 8 {
        tl!("Only 8 bits can be read so far").to_owned()
    } else if layout.channels == 16 {
        tl!("16 channels can't be read with Last Channel is Transparency.").to_owned()
    } else if layout.channels == 1 {
        tl!("Last Channel is Transparency needs a Count of 2 or more.").to_owned()
    } else {
        tl!("Only a Count of 1, 2, 3, 4 or 16 can be read so far.").to_owned()
    })
}

/// The bytes the header and the image of `params` (from [`answer`]) take.
fn needed(params: &Value) -> u128 {
    let value = |key: &str| u128::from(params[key].as_u64().unwrap_or(0));
    value("header") + value("width") * value("height") * value("channels") * (value("depth") / 8)
}

/// OK is held while the width or height is missing (0), the Count or Last Channel is Transparency
/// is one the reader refuses (see [`RawLayout::supported`]), or the image and its header take more bytes than the file has.
/// An image smaller than the file is left to [`run`] (#29370).
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let opened = params::captured(app, &result.key);
    let layout = answer(&json!({}), &result.fields);
    if ["width", "height"].iter().any(|side| layout[*side].as_u64().unwrap_or(0) == 0) {
        return Err(Label::from(tl!("Enter both a width and a height.")));
    }
    if let Some(refusal) = unreadable(&layout) {
        return Err(Label::from(refusal));
    }
    if opened["bytes"].as_u64().is_some_and(|len| needed(&layout) > u128::from(len)) {
        return Err(Label::from(tl!("The image is larger than the file. Enter a smaller size or header.")));
    }
    Ok(())
}

/// OK: opens the file with the fields as set, reporting what [`check`] let through and the engine refuses (an image
/// smaller than the file, a file that changed meanwhile) on the status line. The dialog has closed by then. The values that
/// opened the file are where the dialog starts for the next file of that size (#29367).
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let params = answer(&params::captured(app, &result.key)["asked"], &result.fields);
    // The engine opens only a file these values fill exactly, so this is its size, also if it changed since the dialog opened.
    let size = u64::try_from(needed(&params));
    let outcome = app.run("file.openAs", params);
    if let (Ok(_), Ok(size)) = (&outcome, size) {
        app.raw_options_last = Some((size, result.fields));
    }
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
#[path = "raw_options_remember_tests.rs"]
mod remember_tests;
