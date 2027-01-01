//! Match Color's dialog as the reference application lays it out (#25771).
//!
//! Three groups hold the rows the command's form already has, in the reference's order:
//!
//! - **Destination Image**: the line "Target: name (RGB/8)", then Ignore Selection when Applying Adjustment once the
//!   command has that option (#25767);
//! - **Image Options**: Luminance, Color Intensity, Fade and Neutralize;
//! - **Image Statistics**: the two Use Selection boxes, Source:, Layer:, any row another item adds to the form (the
//!   statistics files of #25768) and a thumbnail of the chosen source layer, or of the target while Source is None.
//!
//! OK, Cancel and Preview stand in a column beside the groups (`filter_dialog::layout_of`). Every row keeps its key,
//! so the form sends the same `image.adjustments.matchColor` parameters as before; the Target line and the thumbnail
//! hold no value.
//!
//! The rows take the reference's access keys. The Preview box is the dialog's own, not a row, so [`preview_shortcut`]
//! is its Alt+P, as Calculations has one.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::ui::contract::Show as _;
use craft::ui::dialog::StackDialog as _;
use craft::ui::display::{Picture, PictureSize};
use craft::ui::list::{ThumbPoints, ThumbSize};
use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use photocraft_doc::{Document, LayerContent, LayerId, SampleType};
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Map, Value};

use super::MATCH_COLOR;
use crate::PhotocraftApp;

/// The key of the Target line. It holds no value.
const TARGET: &str = "__matchColorTarget";
/// The key of the thumbnail row. It holds no value.
const THUMBNAIL: &str = "__matchColorThumbnail";
/// The length of the longer side in points.
const THUMBNAIL_SIDE: u16 = 100;

/// The picture the thumbnail row shows and what it was rendered from.
#[derive(Clone, Default)]
struct Thumbnail {
    /// The source, the layer and their state: another key is another picture.
    key: u64,
    /// The picture is of the target document (Source is None), not of a source.
    target: bool,
    image: Arc<egui::ColorImage>,
}

fn thumbnail_slot() -> egui::Id {
    egui::Id::unique("pc-match-color-thumbnail")
}

/// Puts the form's rows `params` into the reference's three groups. A row that is missing is left out; a row this
/// layout does not know stands in Image Statistics after Layer:.
pub(super) fn arrange(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let mut rest = std::mem::take(params);
    let mut take = |key: &str| rest.iter().position(|p| p.key == key).map(|at| rest.remove(at));
    let relabelled = |row: Option<Param>, label: &'static str| {
        row.map(|mut row| {
            row.label = Label::from(label);
            row
        })
    };

    let mut rows = vec![Param::section(tl!("Destination Image")), target_line(app)];
    rows.extend(take("ignoreSelection").map(|row| row.access_key('i')));

    rows.push(Param::section(tl!("Image Options")));
    rows.extend(take("luminance").map(|row| row.access_key('l')));
    rows.extend(take("intensity").map(|row| row.access_key('c')));
    rows.extend(take("fade").map(|row| row.access_key('f')));
    rows.extend(take("neutralize").map(|row| row.access_key('n')));

    rows.push(Param::section(tl!("Image Statistics")));
    rows.extend(take("useSelectionInSource").map(|row| row.access_key('r')));
    rows.extend(take("useSelectionInTarget").map(|row| row.access_key('t')));
    rows.extend(relabelled(take("source"), tl!("Source")).map(|row| row.access_key('s')));
    rows.extend(take("sourceLayer").map(|row| row.access_key('y')));
    rows.append(&mut rest);
    rows.push(thumbnail_row());
    *params = rows;
}

/// "Target: name (RGB/8)": the document the dialog opened on, then its colour mode and bit depth.
fn target_line(app: &PhotocraftApp) -> Param {
    let text = app.session.active().map(|st| target_text(&st.doc)).unwrap_or_default();
    Param::read_only_text(TARGET, tl!("Target:"), text).not_remembered()
}

fn target_text(doc: &Document) -> String {
    format!("{} ({}/{})", doc.name, doc.mode.short_name(), doc.depth.bits())
}

/// The thumbnail: the picture [`refresh_thumbnail`] made for the form's source, on the transparency grid.
fn thumbnail_row() -> Param {
    Param::custom(THUMBNAIL, Label::Empty, |ui, fields, _| {
        let shown = ui.ctx().data(|data| data.get_temp::<Thumbnail>(thumbnail_slot()));
        let key = shown.as_ref().map_or(0, |thumbnail| thumbnail.key);
        let render =
            || shown.as_ref().map_or_else(|| egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT), |thumbnail| thumbnail.image.as_ref().clone());
        // Named for what the picture shows, which is the target while Source is None.
        // With no picture yet or its source closed, the form's Source decides.
        let target = shown.as_ref().map_or_else(|| fields.text("source").and_then(|value| value.parse::<usize>().ok()).is_none(), |thumbnail| thumbnail.target);
        let label = if target { tl!("Target thumbnail") } else { tl!("Source thumbnail") };
        Picture::new(label, key, render).extent(PictureSize::Thumb(ThumbSize::Custom(ThumbPoints::new(THUMBNAIL_SIDE)))).show(ui)
    })
    .not_remembered()
}

/// The document and layer the thumbnail shows for the form's values `fields`: the source document and its chosen
/// layer (`None` for the merged image), or the target document's merged image while Source is None. `None` when the
/// source is no longer open.
fn thumbnail_subject<'a>(app: &'a PhotocraftApp, fields: &Map<String, Value>) -> Option<(&'a photocraft_engine::DocState, Option<LayerId>)> {
    match super::source_index(fields) {
        Some(index) => {
            let source = app.session.documents().get(index)?;
            let layer = fields.get("sourceLayer").and_then(Value::as_u64).map(LayerId);
            Some((source, layer.filter(|id| source.doc.layer(*id).is_some())))
        }
        None => {
            let id = crate::dialogs::params::captured(app, MATCH_COLOR).get(0)?.as_u64()?;
            app.session.documents().iter().find(|target| target.doc.id.0 == id).map(|target| (&**target, None))
        }
    }
}

/// `doc`'s merged image, or its layer `layer` alone, at most `side` pixels on the longer side. A chosen
/// hidden raster layer is visible only under the same conditions as in `stats_pixels`.
fn thumbnail_buffer(doc: &Document, layer: Option<LayerId>, side: u32) -> photocraft_compose::Buffer {
    match layer.and_then(|id| doc.layer(id)) {
        Some(layer) => {
            let mut alone = layer.clone();
            if !alone.visible
                && matches!(alone.content, LayerContent::Raster(_))
                && alone.mask.is_none()
                && alone.vector_mask.is_none()
                && alone.effects.items.is_empty()
                && doc.path_of(alone.id).is_some_and(|path| path.split_last().is_some_and(|(_, parents)| doc.shown_at(parents)))
            {
                alone.visible = true;
            }
            let mut solo = doc.clone();
            solo.layers = vec![alone].into();
            photocraft_compose::thumbnail_buffer(&solo, side)
        }
        None => photocraft_compose::thumbnail_buffer(doc, side),
    }
}

/// `image` with its longer side `side` pixels, each pixel repeated, when it is shorter (the thumbnail does not enlarge a
/// small document); as it is otherwise.
fn enlarged(image: egui::ColorImage, side: usize) -> egui::ColorImage {
    let [width, height] = image.size;
    let longer = width.max(height);
    if width == 0 || height == 0 || longer >= side {
        return image;
    }
    let scaled = |n: usize| (n * side / longer).max(1);
    let size = [scaled(width), scaled(height)];
    let pixels =
        (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (x, y))).map(|(x, y)| image.pixels[(y * height / size[1]) * width + x * width / size[0]]).collect();
    egui::ColorImage::new(size, pixels)
}

/// Keeps the thumbnail of the open Match Color dialog on the source its form names: rendered again only when the
/// open documents, source, layer or revision change. Reopening the same file can reuse both its ID and revision.
pub(super) fn refresh_thumbnail(app: &PhotocraftApp, fields: &Map<String, Value>) {
    let ctx = app.ctx();
    let Some((subject, layer)) = thumbnail_subject(app, fields) else {
        ctx.data_mut(|data| data.remove_temp::<Thumbnail>(thumbnail_slot()));
        return;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let side = (f32::from(THUMBNAIL_SIDE) * ctx.pixels_per_point()).ceil().max(1.0) as u32;
    let display = app.session.color().canvas_display(&subject.doc).ok();
    let target = super::source_index(fields).is_none();
    // The grid Preferences › Transparency & Gamut sets lies under the picture, so a change of it renders it again.
    let cells = crate::canvas::document_display::checker_cells(app);
    let grid = cells.map(|(cell, colors)| (cell.to_bits(), colors));
    (
        app.session.documents_generation(),
        subject.doc.id.0,
        subject.revision,
        layer.map(|id| id.0),
        side,
        display.as_ref().map(|d| d.key),
        target,
        grid,
        subject.doc.depth == SampleType::F32,
        crate::scratch_reads::generation(),
    )
        .hash(&mut hasher);
    // Never 0, the key of the row with no picture.
    let key = hasher.finish() | 1;
    if ctx.data(|data| data.get_temp::<Thumbnail>(thumbnail_slot())).is_some_and(|shown| shown.key == key) {
        return;
    }
    let buffer = thumbnail_buffer(&subject.doc, layer, side);
    let picture = display.map_or_else(|| buffer.to_rgba8(), |display| display.to_rgba8(&buffer));
    let image = egui::ColorImage::from_rgba_unmultiplied([picture.width as usize, picture.height as usize], &picture.pixels);
    // A picture of pixels has no transparency grid of its own: empty and partly empty pixels show the grid, whose
    // cells are device pixels, so the image is at the size it is drawn at before they are mixed in.
    let mut image = enlarged(image, side as usize);
    crate::canvas::document_display::mix_cells_under(cells, subject.doc.depth == SampleType::F32, &mut image);
    ctx.data_mut(|data| data.insert_temp(thumbnail_slot(), Thumbnail { key, target, image: Arc::new(image) }));
    ctx.request_repaint();
}

/// Alt+P toggles the open Match Color form's Preview check box, as in the reference application; whether it did. The
/// box is the dialog's own, so no row's access key reaches it. As the rows' access keys, it is not offered on macOS,
/// where Option types a character.
pub(super) fn preview_shortcut(app: &mut PhotocraftApp) -> bool {
    let ctx = app.ctx().clone();
    if craft::ui::runtime::windows::os_of(&ctx).is_mac() {
        return false;
    }
    let Some((id, on)) =
        app.framework.dialogs.get::<HostedParamDialog>().and_then(|dialog| (dialog.key() == Some(MATCH_COLOR)).then(|| (dialog.id(), !dialog.is_previewing())))
    else {
        return false;
    };
    if app.framework.dialogs.stack().top() != Some(id) || !ctx.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
        return false;
    }
    if app.framework.dialogs.set_json_field(&ctx, id, "preview", Value::Bool(on)).is_err() {
        return false;
    }
    let message = if on { tl!("Preview on") } else { tl!("Preview off") };
    announce(&ctx, message.to_string(), Politeness::Polite);
    ctx.request_repaint();
    true
}

#[cfg(test)]
#[path = "match_color_dialog_layout_tests.rs"]
mod layout_tests;
