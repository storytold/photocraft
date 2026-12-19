//! File › Place Embedded of a PDF with two or more pages asks which page to place (#14109), where
//! it placed every page side by side in one smart object.
//!
//! The dialog follows the reference application's, as #14109 measured it:
//! - Select: Page, the default. Image and 3D are shown greyed: what they do was not measured.
//! - One thumbnail per page, numbered from 1. Page 1 starts selected; a click, or Space on a
//!   focused thumbnail, selects another. The thumbnails render off the UI thread in page order, and
//!   a page whose thumbnail is not ready shows its number only.
//! - Thumbnail Size: Small (the default), Large, or Fit Page (one page across the grid).
//! - Options: Crop To and Preserve Clipping Path are shown greyed. The importer reads every page at
//!   its crop box, so Crop To shows Crop Box; Preserve Clipping Path is checked, as in Page mode.
//! - OK places the page as File › Place Embedded places a file (`file.placeEmbedded` with `page`),
//!   and Free Transform starts. Cancel places nothing.
//!
//! A one-page PDF, File › Place Linked (whose link would show every page again) and a PDF chosen
//! together with other files place as before. Automation places a page with `page` and never sees
//! the dialog.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key (not a command of its own: OK runs `file.placeEmbedded`).
pub const KEY: &str = "file.placeEmbedded.pdfPage";
/// Select: [`PAGE_MODE`], or the greyed Image and 3D.
pub const SELECT: &str = "select";
pub const PAGE_MODE: &str = "page";
/// The chosen page, counted from 1.
pub const PAGE: &str = "page";
/// How many pages the PDF has (set when the dialog opens).
pub const PAGES: &str = "pages";
/// Thumbnail Size: [`SMALL`], [`LARGE`] or [`FIT`].
pub const SIZE: &str = "thumbnailSize";
pub const SMALL: &str = "small";
pub const LARGE: &str = "large";
pub const FIT: &str = "fitPage";
/// Crop To, greyed at [`CROP_BOX`].
pub const CROP_TO: &str = "cropTo";
pub const CROP_BOX: &str = "cropBox";
/// Preserve Clipping Path, checked and greyed.
pub const CLIPPING: &str = "preserveClippingPath";

/// The longest side a thumbnail is rendered at, in pixels: sharp in a Large cell on a 2x screen.
const THUMBNAIL_PIXELS: u32 = 256;
/// A Small and a Large cell's side, in points.
const SMALL_SIDE: f32 = 72.0;
const LARGE_SIDE: f32 = 128.0;
/// The grid's width, and its height before it scrolls, in points: the dialog keeps the measured
/// dialog's size (578 x 449) whatever room the window has.
const GRID_WIDTH: f32 = 540.0;
const GRID_HEIGHT: f32 = 300.0;

/// Whether `key` is this dialog's key.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The page count of `bytes` when File › Place Embedded asks which page to place: a file the PDF
/// importer reads with two or more pages. `None` places the file as before.
pub fn pages_to_choose(name: &str, bytes: &[u8]) -> Option<usize> {
    if !photocraft_io::imports_as_pdf(name, bytes) {
        return None;
    }
    photocraft_io::pdf_page_count(bytes).filter(|&pages| pages >= 2)
}

/// A place waiting on the dialog: the file, the document it goes into and the page thumbnails.
pub(crate) struct Pending {
    doc: DocId,
    name: String,
    bytes: Arc<Vec<u8>>,
    thumbnails: Arc<Thumbnails>,
}

/// One page's thumbnail on its way to the screen.
enum Slot {
    Waiting,
    Rendered(photocraft_io::PdfPageThumbnail),
    Shown(egui::TextureHandle),
    Failed,
}

/// The thumbnails the worker renders and the dialog shows, uploading each one once.
pub(crate) struct Thumbnails {
    slots: Mutex<Vec<Slot>>,
    stopped: Arc<AtomicBool>,
}

impl Thumbnails {
    fn new(pages: usize) -> Self {
        Self { slots: Mutex::new((0..pages).map(|_| Slot::Waiting).collect()), stopped: Arc::new(AtomicBool::new(false)) }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, Vec<Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The dialog closed: the worker stops, also in the middle of a page.
    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    /// Pages still waiting get no thumbnail: they show their number only.
    fn fail_waiting(&self) {
        for slot in self.slots().iter_mut().filter(|slot| matches!(slot, Slot::Waiting)) {
            *slot = Slot::Failed;
        }
    }

    /// Page `index`'s (0-based) texture, uploaded on first use; `None` while it renders or when it can't.
    fn texture(&self, ctx: &egui::Context, index: usize) -> Option<egui::TextureHandle> {
        let mut slots = self.slots();
        let slot = slots.get_mut(index)?;
        if let Slot::Rendered(thumbnail) = slot {
            let size = [thumbnail.width as usize, thumbnail.height as usize];
            if thumbnail.rgba.len() != size[0].saturating_mul(size[1]).saturating_mul(4) {
                *slot = Slot::Failed;
                return None;
            }
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &thumbnail.rgba);
            *slot = Slot::Shown(ctx.load_texture(format!("{KEY}-{index}"), image, egui::TextureOptions::LINEAR));
        }
        match slot {
            Slot::Shown(texture) => Some(texture.clone()),
            Slot::Waiting | Slot::Rendered(_) | Slot::Failed => None,
        }
    }
}

/// Renders the thumbnails of `bytes` on a worker thread, repainting `ctx` as each one lands.
fn render(bytes: Arc<Vec<u8>>, thumbnails: Arc<Thumbnails>, ctx: egui::Context) {
    let worker = Arc::clone(&thumbnails);
    let spawned = std::thread::Builder::new().name("pdf-page-thumbnails".into()).spawn(move || {
        let stopped = Arc::clone(&worker.stopped);
        photocraft_io::pdf_page_thumbnails(&bytes, THUMBNAIL_PIXELS, &stopped, |index, rendered| {
            if let Some(slot) = worker.slots().get_mut(index) {
                *slot = rendered.map_or(Slot::Failed, Slot::Rendered);
            }
            ctx.request_repaint();
        });
        worker.fail_waiting();
        ctx.request_repaint();
    });
    if spawned.is_err() {
        thumbnails.fail_waiting();
    }
}

/// Asks which page of the PDF `name` (`bytes`, of `pages` pages) File › Place Embedded places in
/// `doc`. OK places it ([`run`]); nothing is placed before.
pub(crate) fn open(app: &mut PhotocraftApp, doc: DocId, name: String, bytes: Vec<u8>, pages: usize) -> Result<Value, String> {
    if let Some(previous) = app.pdf_page_place.take() {
        previous.thumbnails.stop();
    }
    let bytes = Arc::new(bytes);
    let thumbnails = Arc::new(Thumbnails::new(pages));
    render(Arc::clone(&bytes), Arc::clone(&thumbnails), app.ctx().clone());
    let mut fields = DialogFields::new();
    fields.set(PAGE, FieldValue::Int(1));
    fields.set(PAGES, FieldValue::Int(i64::try_from(pages).unwrap_or(i64::MAX)));
    let rows = rows(Arc::clone(&thumbnails), pages);
    app.pdf_page_place = Some(Pending { doc, name, bytes, thumbnails });
    params::open_param_unsaved(app, KEY, fields, json!({"document": doc.0}), move |fields: &mut DialogFields| {
        ParamDialog::command(KEY, tl!("Open As Smart Object"), rows.clone()).values(Bind::bound(fields))
    });
    Ok(json!({"pdfPage": true, "pages": pages}))
}

fn rows(thumbnails: Arc<Thumbnails>, pages: usize) -> Vec<Param> {
    let options = |pairs: &[(&str, &str)]| pairs.iter().map(|(id, label)| ((*id).to_owned(), Label::from((*label).to_owned()))).collect::<Vec<_>>();
    let modes = options(&[(PAGE_MODE, tl!("Page")), ("image", tl!("Image")), ("3d", tl!("3D"))]);
    let sizes = options(&[(SMALL, tl!("Small")), (LARGE, tl!("Large")), (FIT, tl!("Fit Page"))]);
    let boxes = options(&[
        ("boundingBox", tl!("Bounding Box")),
        ("mediaBox", tl!("Media Box")),
        (CROP_BOX, tl!("Crop Box")),
        ("bleedBox", tl!("Bleed Box")),
        ("trimBox", tl!("Trim Box")),
        ("artBox", tl!("Art Box")),
    ]);
    vec![
        Param::new(SELECT, tl!("Select:"), ParamKind::radio(modes, Some(PAGE_MODE.into())))
            .options_in_row()
            .disabled_option("image", tl!("Placing an image from a PDF is not available yet"))
            .disabled_option("3d", tl!("Placing 3D content from a PDF is not available yet")),
        Param::custom(PAGE, tl!("Pages"), move |ui, fields, _| grid(ui, fields, &thumbnails, pages))
            .full_width()
            .opens_with(FieldValue::Int(1))
            .companions([PAGES])
            .on_set(set_page),
        Param::new(SIZE, tl!("Thumbnail Size:"), ParamKind::choice(sizes, Some(SMALL.into()))),
        Param::section(tl!("Options")),
        Param::new(CROP_TO, tl!("Crop To:"), ParamKind::choice(boxes, Some(CROP_BOX.into())))
            .disabled()
            .tooltip(tl!("Pages are placed at their crop box; the other boxes are not read yet")),
        Param::new(CLIPPING, tl!("Preserve Clipping Path"), ParamKind::bool(true)).disabled(),
    ]
}

/// The chosen page, counted from 1: page 1 for a value outside `1..=pages`.
fn chosen_page(fields: &DialogFields, pages: usize) -> usize {
    fields.int(PAGE).and_then(|page| usize::try_from(page).ok()).filter(|page| (1..=pages).contains(page)).unwrap_or(1)
}

/// Automation's write to the page row: a page from 1 to the PDF's page count selects it, as a
/// click on its thumbnail does; anything else is refused. The page count is the PDF's.
fn set_page(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let pages = fields.int(PAGES).unwrap_or(1).max(1);
    if key == PAGES {
        return Err(format!("the PDF has {pages} pages"));
    }
    match value.as_i64().filter(|page| (1..=pages).contains(page)) {
        Some(page) => {
            fields.set(PAGE, FieldValue::Int(page));
            Ok(())
        }
        None => Err(format!("the page must be a whole number from 1 to {pages}")),
    }
}

/// The thumbnail grid: one cell per page, wrapped at [`GRID_WIDTH`] and scrolling past
/// [`GRID_HEIGHT`]. Fit Page shows one page as large as the grid shows it whole.
fn grid(ui: &mut egui::Ui, fields: &mut DialogFields, thumbnails: &Thumbnails, pages: usize) -> egui::Response {
    let selected = chosen_page(fields, pages);
    let size = fields.text(SIZE).unwrap_or(SMALL).to_owned();
    ui.scope(|ui| {
        let width = GRID_WIDTH.min(ui.available_width());
        ui.set_width(width);
        egui::ScrollArea::vertical().id_salt(KEY).max_width(width).max_height(GRID_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
            let side = match size.as_str() {
                LARGE => LARGE_SIDE,
                FIT => {
                    let label = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
                    (ui.available_width() - ui.spacing().item_spacing.x).min(GRID_HEIGHT - label).max(SMALL_SIDE)
                }
                _ => SMALL_SIDE,
            };
            ui.horizontal_wrapped(|ui| {
                for page in 1..=pages {
                    if cell(ui, thumbnails, page, pages, side, page == selected).clicked() {
                        fields.set(PAGE, FieldValue::Int(i64::try_from(page).unwrap_or(1)));
                    }
                }
            });
        });
    })
    .response
}

/// One page's cell: its thumbnail fitted in a `side` square, framed in the accent colour when it
/// is the chosen page, and its number under it.
fn cell(ui: &mut egui::Ui, thumbnails: &Thumbnails, page: usize, pages: usize, side: f32, selected: bool) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_height = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side + label_height), egui::Sense::click());
    let name = crate::i18n::fmt(tl!("{page} of {pages}"), &[("page", &page.to_string()), ("pages", &pages.to_string())]);
    // One choice among the pages, as a radio button is.
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, &name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let image_rect = egui::Rect::from_min_size(rect.min, egui::vec2(side, side));
    let texture = thumbnails.texture(ui.ctx(), page - 1);
    let painter = ui.painter();
    painter.rect_filled(image_rect, 0.0, t.field);
    if let Some(texture) = texture {
        let [w, h] = texture.size().map(|v| v as f32);
        let scale = ((side - 4.0) / w).min((side - 4.0) / h);
        let fitted = egui::Rect::from_center_size(image_rect.center(), egui::vec2(w * scale, h * scale));
        painter.image(texture.id(), fitted, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    let frame = if selected { egui::Stroke::new(2.0, t.accent) } else { egui::Stroke::new(1.0, t.field_border) };
    painter.rect_stroke(image_rect, 0.0, frame, egui::StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(image_rect.expand(2.0), 0.0, egui::Stroke::new(1.0, t.accent_border), egui::StrokeKind::Outside);
    }
    let text = if selected { t.text } else { t.text_dim };
    painter.text(egui::pos2(image_rect.center().x, image_rect.bottom() + 2.0), egui::Align2::CENTER_TOP, page.to_string(), font, text);
    response
}

/// OK: places the chosen page into the document the place began in, then Free Transform starts.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(pending) = app.pdf_page_place.take() else { return };
    pending.thumbnails.stop();
    let pages = pending.thumbnails.slots().len();
    let page = u32::try_from(chosen_page(&result.fields, pages)).unwrap_or(1);
    let bytes = Arc::unwrap_or_clone(pending.bytes);
    let outcome = crate::view_cmds::dialogs::place_file(app, ctx, pending.doc, pending.name, bytes, false, Some(page));
    crate::dialogs::alerts::report(app, outcome);
}

/// Cancel: nothing is placed, and the thumbnails stop rendering.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _dialog: DialogId) {
    if let Some(pending) = app.pdf_page_place.take() {
        pending.thumbnails.stop();
    }
}

/// The document the place began in: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

#[cfg(test)]
#[path = "pdf_page_ui_tests.rs"]
mod tests;
