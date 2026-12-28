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
use craft::ui::runtime::env::Label;
use photocraft_doc::{Document, LayerId};
use serde_json::{Map, Value};

use super::MATCH_COLOR;
use crate::PhotocraftApp;

/// The key of the Target line. It holds no value.
const TARGET: &str = "__matchColorTarget";
/// The key of the thumbnail row. It holds no value.
const THUMBNAIL: &str = "__matchColorThumbnail";
/// The longer side of the thumbnail, in points and in the pixels rendered for it: the reference's is about 100.
const THUMBNAIL_SIDE: u16 = 100;

/// The picture the thumbnail row shows and what it was rendered from.
#[derive(Clone, Default)]
struct Thumbnail {
    /// The source, the layer and their state: another key is another picture.
    key: u64,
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
    rows.extend(relabelled(take("intensity"), tl!("Color Intensity")).map(|row| row.access_key('c')));
    rows.extend(take("fade").map(|row| row.access_key('f')));
    rows.extend(take("neutralize").map(|row| row.access_key('n')));

    rows.push(Param::section(tl!("Image Statistics")));
    rows.extend(take("useSelectionInSource").map(|row| row.access_key('r')));
    rows.extend(take("useSelectionInTarget").map(|row| row.access_key('t')));
    rows.extend(relabelled(take("source"), tl!("Source:")).map(|row| row.access_key('s')));
    rows.extend(relabelled(take("sourceLayer"), tl!("Layer:")).map(|row| row.access_key('y')));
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
    Param::custom(THUMBNAIL, Label::Empty, |ui, _, _| {
        let shown = ui.ctx().data(|data| data.get_temp::<Thumbnail>(thumbnail_slot()));
        let key = shown.as_ref().map_or(0, |thumbnail| thumbnail.key);
        let render =
            || shown.as_ref().map_or_else(|| egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT), |thumbnail| thumbnail.image.as_ref().clone());
        Picture::new(tl!("Source thumbnail"), key, render).extent(PictureSize::Thumb(ThumbSize::Custom(ThumbPoints::new(THUMBNAIL_SIDE)))).show(ui)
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
        None => app.session.active().map(|target| (target, None)),
    }
}

/// `doc`'s merged image, or its layer `layer` alone, at most [`THUMBNAIL_SIDE`] pixels on the longer side. A chosen
/// layer shows whether or not it is hidden, as the command reads it.
fn thumbnail_image(doc: &Document, layer: Option<LayerId>) -> egui::ColorImage {
    let side = u32::from(THUMBNAIL_SIDE);
    let picture = match layer.and_then(|id| doc.layer(id)) {
        Some(layer) => {
            let mut alone = layer.clone();
            alone.visible = true;
            let mut solo = doc.clone();
            solo.layers = vec![alone].into();
            photocraft_compose::thumbnail(&solo, side)
        }
        None => photocraft_compose::thumbnail(doc, side),
    };
    egui::ColorImage::from_rgba_unmultiplied([picture.width as usize, picture.height as usize], &picture.pixels)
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
    (app.session.documents_generation(), subject.doc.id.0, subject.revision, layer.map(|id| id.0), crate::scratch_reads::generation()).hash(&mut hasher);
    // Never 0, the key of the row with no picture.
    let key = hasher.finish() | 1;
    if ctx.data(|data| data.get_temp::<Thumbnail>(thumbnail_slot())).is_some_and(|shown| shown.key == key) {
        return;
    }
    let image = Arc::new(thumbnail_image(&subject.doc, layer));
    ctx.data_mut(|data| data.insert_temp(thumbnail_slot(), Thumbnail { key, image }));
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
    if !ctx.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
        return false;
    }
    let _ = app.framework.dialogs.set_json_field(&ctx, id, "preview", Value::Bool(on));
    ctx.request_repaint();
    true
}

#[cfg(test)]
#[path = "match_color_dialog_layout_tests.rs"]
mod layout_tests;
