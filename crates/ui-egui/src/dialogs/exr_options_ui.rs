//! OpenEXR Save Options: what File › Save, Save As and Save a Copy ask before writing an OpenEXR
//! from an RGB 32-bit document, top to bottom:
//!
//! - File layout: Single-part, the only layout written yet (Multi-view, Multi-part and Multi-view
//!   & Multi-part are shown greyed, as are the Default view and Default part a single part has
//!   no use for), with the note on what a single part holds.
//! - Image arrangement: Scanline or Tiled, and the Tile size (16 x 16 to 4096 x 4096) of tiles;
//!   a size whose tile is larger than the shared writer takes (64 MiB for all channels) is
//!   greyed, as is, for scanlines, a compression whose group of lines is.
//! - Image encoding: the Alpha Output (Premultiplied or Straight), the Compression (the two
//!   HT JPEG 2K entries are greyed: the shared writer can't encode them) and the Pixel type
//!   (16-bit half float or 32-bit float), with Preserve original pixel type when possible.
//! - Metadata: Include PhotoCraft document data, Include OpenEXR metadata (the chromaticities)
//!   and Include XMP/EXIF/IPTC metadata.
//! - Compatibility: Force consistent data window across all parts, greyed for a single part.
//!
//! The form starts at Single-part, Scanline, Premultiplied, None and 16-bit half float, and
//! remembers its last answer except the Alpha Output, which starts at Premultiplied every time.
//! Save As and Save a Copy from this form always write each layer as its own channel group: the
//! desktop save dialog has no Layers option to turn that off (the engine's `file.saveACopy`
//! takes `"layers": false` or `"exrLayers": false` for the composite). File › Save of the
//! document's own OpenEXR writes the composite, as it did before. The defaults of a save that
//! doesn't ask (`photocraft_io::ExrOptions`) are unchanged.
//!
//! The shared format options dialog has no OpenEXR page, so this is a parameter form. The save is
//! parked (`format_prompts::ParkedSave`) while the form is up and written once answered, recorded
//! as `file.saveAs` or `file.saveACopy` (`file.save` when File › Save rewrites the document's own
//! OpenEXR) with the options' params. Cancel drops the save. Scripts skip the prompt by passing
//! any of `exrCompression`, `exrTiles`, `exrTileSize`, `exrPremultiplied`, `exrHalf`,
//! `exrLayers` or `exrMetadata`.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_io::{ExrCompression, ExrOptions};
use serde_json::Value;

use crate::dialogs::params;
use crate::format_prompts::{self, ParkedFormat, ParkedSave};
use crate::{ExportSettings, PhotocraftApp};

/// The form's key (not a command).
const KEY: &str = "saveAs.exrOptions";

/// Whether the parameter form with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Whether saving the active document to `path` asks for OpenEXR Save Options: an OpenEXR of an RGB
/// 32-bit document, the documents whose OpenEXR is written with these options.
pub fn wants_prompt(app: &PhotocraftApp, path: &str) -> bool {
    photocraft_engine::file_cmds::extension(path).and_then(|e| photocraft_formats::from_extension(&e)) == Some(photocraft_formats::Format::OpenExr)
        && app.session.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::F32)
}

/// The OpenEXR options a command or control call asks for, which skip the prompt.
pub fn options_param(params: &Value, cmd: &str) -> Result<Option<ExrOptions>, String> {
    photocraft_engine::file_cmds::exr_param(params, cmd).map_err(|e| e.to_string())
}

/// The params a save with `options` is recorded with.
pub fn record(options: ExrOptions, step: &mut Value) {
    step["exrCompression"] = ExrOptions::compression_name(options.compression).into();
    step["exrTiles"] = options.tiles.into();
    if options.tiles {
        step["exrTileSize"] = options.tile_size.into();
    }
    step["exrPremultiplied"] = options.premultiplied.into();
    step["exrHalf"] = options.half.into();
    step["exrLayers"] = options.layers.into();
    step["exrMetadata"] = options.chromaticities.into();
}

/// Parks the save behind the prompt. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    park_dialog(app, path, copy, record).map(drop)
}

/// [`park`], returning the id of the form it opened.
pub fn park_dialog(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<DialogId, String> {
    let doc = app.active_doc_id()?;
    let st = app.session.active().ok_or("no document")?;
    let size = Size { width: st.doc.size.width, height: st.doc.size.height, channels: photocraft_io::exr_channel_count(&st.doc, record != "file.save") };
    let save = ParkedSave { doc, path, copy, record, format: ParkedFormat::Exr };
    format_prompts::park_with(app, save, move |app| {
        params::open_param(app, KEY, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
            let rows = rows(fields, size);
            ParamDialog::command(KEY, tl!("OpenEXR Save Options"), rows).values(Bind::bound(fields))
        })
    })
}

/// What decides whether a block of the file fits the shared writer: the image's size and the
/// channels the save writes.
#[derive(Clone, Copy)]
struct Size {
    width: u32,
    height: u32,
    channels: usize,
}

/// The form's rows, starting at the defaults. A tile size, or for scanlines a compression, whose
/// block is larger than the shared writer takes for this image and pixel type is greyed.
fn rows(fields: &DialogFields, size: Size) -> Vec<Param> {
    let choice = |key: &str, label: &'static str, options: Vec<(&str, Label)>, default: &str| {
        let options = options.into_iter().map(|(id, label)| (id.to_owned(), label)).collect();
        Param::new(key, label, ParamKind::choice(options, Some(default.to_owned())))
    };
    let unwritten = tl!("PhotoCraft can't write this yet");
    let mut layout = choice(
        "fileLayout",
        tl!("File layout"),
        vec![
            ("single", tl!("Single-part").into()),
            ("multiView", tl!("Multi-view").into()),
            ("multiPart", tl!("Multi-part").into()),
            ("multiViewPart", tl!("Multi-view & Multi-part").into()),
        ],
        "single",
    );
    for id in ["multiView", "multiPart", "multiViewPart"] {
        layout = layout.disabled_option(id, unwritten);
    }
    // A single part has no views or parts to pick a default from.
    let none = |key: &str, label: &'static str| Param::new(key, label, ParamKind::choice(Vec::new(), None)).disabled().not_remembered();
    let half = fields.text("pixelType") != Some("float");
    let fits = |options: ExrOptions| ExrOptions { half, ..options }.block_fits(size.width, size.height, size.channels);
    let tile_sizes = ExrOptions::TILE_SIZES.iter().map(|n| (n.to_string(), Label::from(format!("{n} x {n}")))).collect();
    let mut tile_size = Param::new("tileSize", tl!("Tile size"), ParamKind::choice(tile_sizes, Some("64".to_owned()))).enabled_when("arrangement", "tiled");
    for n in ExrOptions::TILE_SIZES.into_iter().filter(|&n| !fits(ExrOptions { tiles: true, tile_size: n, ..Default::default() })) {
        tile_size = tile_size.disabled_option(n.to_string(), unwritten);
    }
    let compressions: [(&str, &'static str); 12] = [
        ("none", tl!("None (no compression)")),
        ("rle", tl!("RLE (run-length encoding)")),
        ("zips", tl!("ZIPS (Deflate, 1 line)")),
        ("zip", tl!("ZIP (Deflate, 16 lines)")),
        ("piz", tl!("PIZ (wavelet, 32 lines)")),
        ("pxr24", tl!("PXR24 (16 lines)")),
        ("b44", tl!("B44 (4x4 block, lossy)")),
        ("b44a", tl!("B44A (4x4 block with flat, lossy)")),
        ("dwaa", tl!("DWAA (DCT 32 lines, lossy)")),
        ("dwab", tl!("DWAB (DCT 256 lines, lossy)")),
        ("htj2k256", tl!("HT JPEG 2K (256 lines)")),
        ("htj2k32", tl!("HT JPEG 2K (32 lines, lossy)")),
    ];
    let mut compression = choice("compression", tl!("Compression"), compressions.iter().map(|&(id, label)| (id, label.into())).collect(), "none");
    // The shared writer encodes every compression but HT JPEG 2K, and scanlines of those whose
    // block fits.
    let scanlines = fields.text("arrangement") != Some("tiled");
    for (id, _) in compressions {
        let written = ExrOptions::compression_from_name(id).is_some_and(|c| !scanlines || fits(ExrOptions { compression: c, ..Default::default() }));
        if !written {
            compression = compression.disabled_option(id, unwritten);
        }
    }
    vec![
        Param::section(tl!("File layout")),
        layout,
        none("defaultView", tl!("Default view")),
        none("defaultPart", tl!("Default part")),
        Param::read_only_text(
            "layoutNote",
            tl!("File layout"),
            tl!("Channels will be saved in a single part file. Folders in the layers panel will represent channel subgroups."),
        )
        .full_width(),
        Param::section(tl!("Image arrangement")),
        choice("arrangement", tl!("Image arrangement"), vec![("scanline", tl!("Scanline").into()), ("tiled", tl!("Tiled").into())], "scanline"),
        tile_size,
        Param::section(tl!("Image encoding")),
        // Not remembered: every prompt starts at Premultiplied.
        choice("alpha", tl!("Alpha Output"), vec![("premultiplied", tl!("Premultiplied").into()), ("straight", tl!("Straight").into())], "premultiplied")
            .not_remembered(),
        compression,
        choice("pixelType", tl!("Pixel type"), vec![("half", tl!("16-bit half float").into()), ("float", tl!("32-bit float").into())], "half"),
        Param::new("preservePixelType", tl!("Preserve original pixel type when possible"), ParamKind::bool(true)),
        Param::section(tl!("Metadata")),
        Param::new("documentData", tl!("Include PhotoCraft document data"), ParamKind::bool(true)),
        Param::new("exrMetadata", tl!("Include OpenEXR metadata"), ParamKind::bool(true)),
        Param::new("xmpMetadata", tl!("Include XMP/EXIF/IPTC metadata"), ParamKind::bool(true)),
        Param::section(tl!("Compatibility")),
        Param::new("consistentDataWindow", tl!("Force consistent data window across all parts"), ParamKind::bool(false)).disabled().not_remembered(),
    ]
}

/// The options the form's values choose; `layers` is the save's Layers option.
fn options(fields: &DialogFields, layers: bool) -> ExrOptions {
    let tiles = fields.text("arrangement") == Some("tiled");
    // Scanlines have no tiles: the size stays the default.
    let tile_size = fields.text("tileSize").and_then(|t| t.parse().ok()).filter(|n| tiles && ExrOptions::TILE_SIZES.contains(n));
    ExrOptions {
        compression: fields.text("compression").and_then(ExrOptions::compression_from_name).unwrap_or(ExrCompression::None),
        tiles,
        tile_size: tile_size.unwrap_or(ExrOptions::default().tile_size),
        premultiplied: fields.text("alpha") != Some("straight"),
        half: fields.text("pixelType") != Some("float"),
        layers,
        chromaticities: fields.bool("exrMetadata").unwrap_or(true),
    }
}

/// OK: writes the parked save with the form's options, and journals it.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(save) = app.parked_save.take_if(|save| matches!(save.format, ParkedFormat::Exr)) else { return };
    // Save As and Save a Copy write the layers (the desktop has no Layers option to turn that
    // off); File › Save of the document's own OpenEXR writes the composite, as before this form.
    let options = options(&result.fields, save.record != "file.save");
    // The next prompt starts at this answer.
    result.remember(ctx);
    let settings = ExportSettings { exr: options, ..save.settings(app) };
    let mut step = save.step();
    record(options, &mut step);
    let ParkedSave { doc, path, copy, record, .. } = save;
    app.write_answered_save(ctx, doc, path, &settings, copy, (record, step));
}

/// Cancel: the parked save is dropped.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _dialog: DialogId) {
    if app.parked_save.take_if(|save| matches!(save.format, ParkedFormat::Exr)).is_some() {
        format_prompts::canceled(app);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::new_layer_ui::testing::{fields, set};

    /// OK writes the answer: Save a Copy keeps the layers and File › Save writes the composite.
    /// The next prompt starts at the last answer, except the Alpha Output, which is back on
    /// Premultiplied; the HT JPEG 2K compressions can't be picked.
    #[test]
    fn the_answer_is_written_and_remembered_but_the_alpha_output() {
        let written: Rc<RefCell<Vec<ExrOptions>>> = Rc::default();
        let w = written.clone();
        let services = crate::Services {
            export: Some(Box::new(move |_: &photocraft_doc::Document, _: &str, settings: &ExportSettings| {
                w.borrow_mut().push(settings.exr);
                Ok((b"out".to_vec(), Vec::new()))
            })),
            write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 4, "height": 4, "depth": 32})).unwrap();
        let first = park_dialog(&mut app, "/pics/copy.exr".into(), true, "file.saveACopy").unwrap();
        let shown = |app: &PhotocraftApp, id| ["compression", "alpha", "pixelType", "arrangement"].map(|k| fields(app, id).text(k).map(str::to_owned));
        assert_eq!(shown(&app, first), ["none", "premultiplied", "half", "scanline"].map(|v| Some(v.to_owned())));
        assert!(set(&mut app, first, "compression", json!("htj2k32")).is_err());
        for (key, value) in [("compression", "zip"), ("alpha", "straight"), ("pixelType", "float"), ("arrangement", "tiled")] {
            set(&mut app, first, key, json!(value)).unwrap();
        }
        crate::dialogs::confirm(&mut app, &ctx, first).unwrap();

        let again = park_dialog(&mut app, "/pics/own.exr".into(), false, "file.save").unwrap();
        assert_eq!(shown(&app, again), ["zip", "premultiplied", "float", "tiled"].map(|v| Some(v.to_owned())));
        crate::dialogs::confirm(&mut app, &ctx, again).unwrap();

        let written = written.borrow();
        let [copy, own] = written.as_slice() else { panic!("two saves: {written:?}") };
        assert!(copy.layers && copy.tiles && !copy.premultiplied && !copy.half && copy.compression == ExrCompression::Zip16);
        assert!(!own.layers && own.premultiplied, "File › Save writes the composite");
    }
}
