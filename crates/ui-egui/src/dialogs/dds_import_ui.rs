//! DDS Import: the File › Open prompt for a DirectDraw Surface's alpha and mip chain (#8632),
//! the choices the NVIDIA/Intel plug-ins ask: the alpha as the layer's transparency or as an
//! "Alpha 1" document channel (game textures often carry data, such as specular maps, in it
//! rather than transparency), every mip level as a layer or the top level only, and the rows
//! flipped on open.
//!
//! Opens park in [`PhotocraftApp::dds_imports`] while the modal is up and the file is decoded
//! once answered; Cancel drops the open. Commands skip the prompt by passing the import answers
//! (`ddsAlphaChannel`, `ddsMipmaps`, `ddsFlip` on `file.open`, `file.openAs`).

use photocraft_engine::jobs::OpenSource;
use photocraft_io::{DdsCompression, DdsImport, DdsInfo};

use crate::PhotocraftApp;

/// An open waiting on the DDS Import answer.
pub struct Prompt {
    /// The name the document opens under (templates already resolved to "Untitled-N").
    pub name: String,
    /// The file it came from, for File › Save and Open Recent.
    pub path: Option<String>,
    /// The bytes or path the open reads once answered.
    pub source: OpenSource,
    /// The chosen answers: the texture's alpha as a channel, its mip chain as layers, rows
    /// flipped.
    pub options: DdsImport,
    /// Header facts for the dialog, probed without decoding.
    pub info: DdsInfo,
    /// The tab position a drop on the tabs asked for; the open lands there once answered.
    pub slot: Option<usize>,
    /// Its place in a set of files opened together, when it is one of several (see [`OpenOrder`]).
    pub order: Option<crate::jobs_ui::OpenOrder>,
}

/// The import answers a command's params chose (`"ddsAlphaChannel"`, `"ddsMipmaps"`,
/// `"ddsFlip"`), skipping the prompt.
pub fn params(p: &serde_json::Value) -> Result<Option<DdsImport>, String> {
    photocraft_engine::file_cmds::dds_import_param(p, "file.open").map_err(|e| e.to_string())
}

/// The most opens parked behind the prompt at once: each holds the file's bytes or path until
/// answered, so the queue is bounded like the drop queue's, and a set opened together sees a
/// refusal rather than an unbounded pile of prompts.
const MAX_PARKED: usize = 32;
/// The most file contents parked prompts keep in memory; a path source holds none, its open
/// reading the file once confirmed.
const MAX_PARKED_BYTES: usize = 256 * 1024 * 1024;

/// The bytes a prompt's source keeps parked (a path source holds none until confirmed).
fn held_bytes(source: &OpenSource) -> usize {
    match source {
        OpenSource::Bytes(b) => b.len(),
        OpenSource::Path(_) => 0,
    }
}

/// The refusal a full queue returns instead of parking.
fn refused() -> String {
    tl!("Too many files are waiting on the DDS Import prompt; answer or cancel some and try again").to_string()
}

/// Whether the queue takes one more parked open holding `incoming` bytes.
fn takes(app: &PhotocraftApp, incoming: usize) -> bool {
    app.dds_imports.len() < MAX_PARKED && app.dds_imports.iter().map(|p| held_bytes(&p.source)).sum::<usize>().saturating_add(incoming) <= MAX_PARKED_BYTES
}

/// Park `name`'s open behind the prompt. The queue keeps later opens' prompts in order; the
/// drop's tab slot or place in a set travels to the open once the prompt is answered. A full
/// queue refuses (`Err`): the open fails with the message, settling its set if it had one.
pub fn park(
    app: &mut PhotocraftApp,
    name: String,
    path: Option<String>,
    source: OpenSource,
    info: DdsInfo,
    slot: Option<usize>,
    order: Option<crate::jobs_ui::OpenOrder>,
) -> Result<(), String> {
    if !takes(app, held_bytes(&source)) {
        return Err(refused());
    }
    app.dds_imports.push_back(Prompt { name, path, source, options: DdsImport::default(), info, slot, order });
    Ok(())
}

/// Park an open whose bytes are in hand (`bytes` is the whole file), when it has choices to
/// make. `Ok(true)`: parked; `Ok(false)`: no choices to ask; `Err`: the queue is full and the
/// open is refused without copying `bytes`.
pub fn park_bytes(
    app: &mut PhotocraftApp,
    name: String,
    path: Option<String>,
    bytes: &[u8],
    slot: Option<usize>,
    order: Option<crate::jobs_ui::OpenOrder>,
) -> Result<bool, String> {
    let Some(info) = photocraft_io::dds_import_choices(bytes) else {
        return Ok(false);
    };
    if !takes(app, bytes.len()) {
        return Err(refused());
    }
    park(app, name, path, OpenSource::Bytes(std::sync::Arc::new(bytes.to_vec())), info, slot, order)?;
    Ok(true)
}

/// Answers the front prompt and runs its open.
fn confirm(app: &mut PhotocraftApp, p: Prompt) {
    let r = if app.background_jobs {
        crate::jobs_ui::start_open_opts(app, &p.name, p.path.clone(), p.source, p.slot, p.order, Some(p.options))
    } else {
        let bytes: std::borrow::Cow<'_, [u8]> = match &p.source {
            OpenSource::Bytes(b) => std::borrow::Cow::Borrowed(&b[..]),
            #[cfg(not(target_arch = "wasm32"))]
            OpenSource::Path(path) => match photocraft_format::read_file(std::path::Path::new(&path)) {
                Ok(b) => std::borrow::Cow::Owned(b),
                Err(e) => {
                    // The prompt's file could not be read: the set it belonged to still settles,
                    // with the failure in its grouped alert like a member the worker failed.
                    app.open_failed_in_batch(&p.name, &e.to_string(), p.order);
                    crate::jobs_ui::end_batch(app);
                    return;
                }
            },
            #[cfg(target_arch = "wasm32")]
            OpenSource::Path(_) => return,
        };
        app.open_bytes_placed(&p.name, &bytes, p.path.as_deref(), p.slot, p.order, Some(p.options)).map(|_| ())
    };
    if let Err(e) = r {
        app.open_failed_in_batch(&p.name, &e, p.order);
    }
    crate::jobs_ui::end_batch(app);
}

/// The block compressions go by their format names, which stay untranslated like other
/// technology names.
fn compression_label(c: DdsCompression) -> &'static str {
    match c {
        DdsCompression::None => tl!("None"),
        DdsCompression::Bc1 => "BC1 / DXT1",
        DdsCompression::Bc2 => "BC2 / DXT3",
        DdsCompression::Bc3 => "BC3 / DXT5",
        DdsCompression::Bc4 => "BC4 / ATI1",
        DdsCompression::Bc5 => "BC5 / ATI2",
        _ => c.name(),
    }
}

pub fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(p) = app.dds_imports.front_mut() else { return };
    let (mut ok, mut cancel) = (false, false);
    let mut options = p.options;
    let modal = egui::Modal::new(egui::Id::unique("dds-import")).show(ctx, |ui| {
        ui.set_max_width(340.0);
        ui.label(egui::RichText::new(tl!("DDS Import")).font(crate::theme::semibold(15.0)));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(8.0);
        ui.label(crate::i18n::fmt(
            tl!("{name} ({width} × {height})"),
            &[("name", &p.name), ("width", &p.info.width.to_string()), ("height", &p.info.height.to_string())],
        ));
        // What the header holds, like the plug-ins' info line: "BC3 / DXT5 · 10 mip levels".
        let mut facts = vec![
            match p.info.compression {
                Some(DdsCompression::None) | None => tl!("Uncompressed"),
                Some(c) => compression_label(c),
            }
            .to_string(),
        ];
        if p.info.levels > 1 {
            facts.push(crate::i18n::trn(crate::i18n::current(), u64::from(p.info.levels), "{n} mip level", "{n} mip levels"));
        }
        ui.label(egui::RichText::new(facts.join(" · ")).weak());
        ui.add_space(8.0);
        // Choices the file doesn't have stay out entirely, so the prompt is exactly as big
        // as what it asks.
        if p.info.alpha {
            ui.checkbox(&mut options.alpha_as_channel, tl!("Load transparency as alpha channel"));
        }
        if p.info.levels > 1 {
            ui.checkbox(&mut options.mips_as_layers, tl!("Mipmaps as separate layers"));
        }
        ui.checkbox(&mut options.flip, tl!("Flip vertically"));
        ui.add_space(12.0);
        // The strip gets only the button height: `with_layout` would give it the area's whole
        // remembered rect, centring the buttons in leftover space and keeping a queued prompt
        // the size of the tallest one.
        let strip = egui::vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(strip, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ok = ui.add_sized([84.0, 24.0], egui::Button::new(tl!("OK"))).clicked();
            cancel = ui.add_sized([84.0, 24.0], egui::Button::new(tl!("Cancel"))).clicked();
        });
    });
    cancel |= modal.should_close();
    p.options = options;
    if ok || (!cancel && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))) {
        let Some(p) = app.dds_imports.pop_front() else { return };
        confirm(app, p);
    } else if cancel {
        app.dds_imports.pop_front();
        crate::jobs_ui::end_batch(app);
        app.ui.status = tl!("Open cancelled").into();
        app.ui.status_error = false;
    }
}
