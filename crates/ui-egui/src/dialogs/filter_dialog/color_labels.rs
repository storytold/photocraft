//! Convert to Profile: the labels of its rows and the names in its menus go through the translation
//! system (#22380). The generic dialog names a row after its parameter key and a menu entry after its
//! id, and neither is looked up, so a translated interface showed this dialog half in English.
//! Profile names stay as they are. Color Settings builds its own rows (`color_settings_dialog::rows`), each
//! caption already a `tl!` of its own, so its dialog is translated there and these generated names
//! would only replace the reference's captions.

use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use craft::ui::runtime::env::Label;

/// Gives Convert to Profile's rows and menu entries their translated names; other commands are left
/// alone.
pub(super) fn translate(command: &str, list: &mut [Param]) {
    if command != "edit.convertToProfile" {
        return;
    }
    for p in list.iter_mut() {
        if let Some(label) = row_label(&p.key) {
            p.label = Label::from(label.to_owned());
        }
        if let ParamKind::Choice { options, .. } = &mut p.kind {
            for (id, label) in options.iter_mut() {
                if let Some(name) = option_label(id) {
                    *label = Label::from(name.to_owned());
                }
            }
        }
    }
}

/// The translated label of the row for parameter `key`.
fn row_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "workingRgb" => tl!("Working RGB"),
        "workingCmyk" => tl!("Working CMYK"),
        "workingGray" => tl!("Working Gray"),
        "policyRgb" => tl!("RGB Policy"),
        "policyCmyk" => tl!("CMYK Policy"),
        "policyGray" => tl!("Gray Policy"),
        "askOnMismatch" => tl!("Ask On Mismatch"),
        "askOnPaste" => tl!("Ask On Paste"),
        "askOnMissing" => tl!("Ask On Missing"),
        "intent" => tl!("Intent"),
        "spotDotGain" => tl!("Spot Dot Gain"),
        "bpc" => tl!("Black Point Compensation"),
        "dither" => tl!("Dither"),
        "monitorProfile" => tl!("Monitor Profile"),
        "reset" => tl!("Reset"),
        "profile" => tl!("Profile"),
        "flatten" => tl!("Flatten"),
        "rasterizePlaced" => tl!("Rasterize Placed"),
        _ => return None,
    })
}

/// The translated name of the menu entry `id`: the policies, the rendering intents and the
/// automatic monitor profile. Profile ids and paths are not names to translate.
fn option_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "preserve" => tl!("Preserve"),
        "convert" => tl!("Convert"),
        "off" => tl!("Off"),
        "relative" => tl!("Relative"),
        "perceptual" => tl!("Perceptual"),
        "saturation" => tl!("Saturation"),
        "absolute" => tl!("Absolute"),
        "auto" => tl!("Auto"),
        _ => return None,
    })
}
