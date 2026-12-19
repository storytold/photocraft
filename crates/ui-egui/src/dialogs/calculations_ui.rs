//! The Calculations dialog's live canvas preview (#14530).
//!
//! The dialog is the hosted parameter form `view_cmds::dialogs` opens for the command
//! [`COMMAND`]; its Preview check box and the value's automation half come from the framework's
//! form dialog (`ParamDialog::previews`): a captioned box, on from the first pass, reported and
//! written as the `preview` field like every other value. The command itself only adds a channel,
//! so the post-OK document composites exactly as before: what the measured reference shows on the
//! canvas is not the edited document but the *result channel itself*, as a grey image over the
//! whole document, redrawn with every field. [`preview_request`] gets that picture out of the same
//! engine: the form's values run on a scratch session as the New Document result, whose one channel
//! [`preview_picture`] turns into grey pixels, and the existing filter-preview pipeline draws them
//! over the canvas (proxy factor, GPU texture and CPU path included). While the dialog stands, the document, its channels and its history stay untouched; OK runs the real
//! command with the chosen Result and the preview drops.
//!
//! Alt+P toggles the box while the dialog is open, as in the reference application (its mnemonic P).
//! The pinned framework draws the box but keys no shortcut to it, so the app binds the key here:
//! [`preview_shortcut`] consumes it in the canvas pass that feeds the preview, before the pass
//! reads the box, and writes the new value through the dialog host's own field channel.
//!
//! The same file holds the dialog's row table (#14526): [`rows`] builds it in the reference
//! application's order, from the framework's own row kinds. The `image.calculations` arm of
//! `menus::view_cmds::dialogs` hands it the Channel options it lists for the source and the
//! Blending options it shares with the other channel forms; the arm keeps opening the hosted
//! parameter form it opened before.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::value_drag::SliderScale;
use photocraft_color::ColorMode;
use photocraft_doc::{Document, Layer};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

/// The command whose dialog carries the Preview box and the grey channel preview.
pub(crate) const COMMAND: &str = "image.calculations";

/// The rows of the Calculations form, in the reference application's order (#14526): a Source 1 group
/// (Channel, Invert), a Source 2 group, then Blending, Opacity, Scale and Offset, the Mask group and
/// Result last. The Source and Layer dropdowns of the two groups come with #14520; the section heads
/// hold their places meanwhile, and no row here gains a control that item owns. `channels` and
/// `channel_default` are the Channel options of the source the form reads (#14521); `blending` is the
/// form's Blending row (#14523) and `mask` its Mask group (#14528).
///
/// Every row is one of the pinned framework's own row kinds, no drawn layout of the app's: Opacity is
/// a `Range` row over 0..100 at whole numbers with a percent unit and a
/// [`popup_slider`](Param::popup_slider), which is the reference's number field with the arrow that
/// opens the slider; Scale and Offset are `Range` rows over the reference's bounds that show only
/// while Blending names Add or Subtract. With any other Blending the form's derive step puts them back
/// at the command's own defaults, Scale 1 and Offset 0, so a value typed for Add, or one kept from an
/// earlier OK, never reaches OK under another mode.
///
/// Blending is remembered for every document; every other row comes back only on the document the
/// last OK ran on (#14531), so they are left out of the dialog's own memory.
pub(crate) fn rows(channels: Vec<(String, Label)>, channel_default: &str, blending: Param, mask: Vec<Param>) -> Vec<Param> {
    let channel = |key: &str| Param::new(key, tl!("Channel"), ParamKind::choice(channels.clone(), Some(channel_default.to_owned())));
    let percent =
        Param::new("opacity", tl!("Opacity"), ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear)).decimals(0).unit(UnitKind::Percent).popup_slider();
    let for_add_and_subtract = |row: Param| row.visible_when_in("blending", ["add", "subtract"]);
    let mut rows = vec![
        Param::section(tl!("Source 1")),
        channel("source1Channel").not_remembered(),
        Param::new("source1Invert", tl!("Invert"), ParamKind::bool(false)).not_remembered(),
        Param::section(tl!("Source 2")),
        channel("source2Channel").not_remembered(),
        Param::new("source2Invert", tl!("Invert"), ParamKind::bool(false)).not_remembered(),
        // Ends the Source 2 group: Blending and the rows after it are not part of it (#24857).
        Param::section_end("__source2End"),
        blending,
        percent.not_remembered(),
        for_add_and_subtract(Param::new("scale", tl!("Scale"), ParamKind::range(1.0, 2.0, 1.0, SliderScale::Linear)).decimals(3)).not_remembered(),
        for_add_and_subtract(Param::new("offset", tl!("Offset"), ParamKind::range(-255.0, 255.0, 0.0, SliderScale::Linear)).decimals(0)).not_remembered(),
    ];
    rows.extend(mask.into_iter().map(Param::not_remembered));
    rows.push(
        Param::new(
            "result",
            tl!("Result"),
            ParamKind::choice(
                vec![("newDocument", tl!("New Document")), ("newChannel", tl!("New Channel")), ("selection", tl!("Selection"))]
                    .into_iter()
                    .map(|(id, name)| (id.to_owned(), Label::from(name)))
                    .collect(),
                Some("newChannel".to_owned()),
            ),
        )
        .not_remembered(),
    );
    rows
}

/// The command and parameters the open Calculations form's canvas preview runs: the form's own
/// values (the same map OK sends), with the Result routed to New Document. Every Result option
/// computes the same result channel, and that run's document holds it for [`preview_picture`] -
/// nothing else of the dialog's answer is previewed, which keeps the New Document and Selection
/// results at their measured behaviour.
pub(crate) fn preview_request(app: &PhotocraftApp, fields: &Map<String, Value>) -> Option<(String, Value)> {
    let mut params = crate::filter_dialog::params_of(fields);
    if let Some(object) = params.as_object_mut() {
        crate::menus::view_cmds::dialogs::nest_calculations_sources(object);
        object.insert("result".to_owned(), json!("newDocument"));
    }
    let captured = crate::dialogs::params::captured(app, COMMAND);
    crate::menus::view_cmds::dialogs::resolve_calculations_sources(app, &captured, &mut params).ok()?;
    Some((COMMAND.to_owned(), app.with_mask_target(COMMAND, params)))
}

/// The grey picture the reference shows, from the document [`preview_request`]'s run made: a
/// one-layer grayscale document holding the values of its one channel. The Multichannel result
/// stores them as black ink, and compositing that ink does not give the channel's own greys.
pub(crate) fn preview_picture(result: &Document) -> Option<Document> {
    let ink = &result.channels.first()?.surface;
    let area = result.bounds();
    let mut picture = Document::new(&result.name, result.size, ColorMode::Grayscale, result.depth);
    picture.resolution_dpi = result.resolution_dpi;
    let mut layer = Layer::raster("Background", picture.pixel_format());
    let grey: Vec<f32> = ink.read_region(area).into_iter().flat_map(|v| [1.0 - v, 1.0]).collect();
    layer.surface_mut()?.write_region(area, &grey);
    picture.layers.push(layer);
    Some(picture)
}

/// Alt+P toggles the open Calculations form's Preview check box; whether it did. The pinned
/// framework has no key bound to the box, so this is the app's half; consuming the event keeps the
/// `P` away from any row. `canvas::ensure_filter_preview` calls it on every canvas pass, before it
/// reads the box, so it works from either state and the very pass that toggled shows the result.
pub(crate) fn preview_shortcut(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    let Some((id, on)) =
        app.framework.dialogs.get::<HostedParamDialog>().and_then(|dialog| (dialog.key() == Some(COMMAND)).then(|| (dialog.id(), !dialog.is_previewing())))
    else {
        return false;
    };
    if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
        return false;
    }
    let _ = app.framework.dialogs.set_json_field(ctx, id, "preview", Value::Bool(on));
    ctx.request_repaint();
    true
}
