//! What still runs while Remove strokes wait for Apply or Reset all strokes: the tool is modal then, as in the reference
//! application, so a menu row, its shortcut or a tool letter must neither change the image under the strokes nor drop
//! them (#33029).

use crate::PhotocraftApp;

/// Why [`blocks`] holds a command (English; shown translated).
pub(crate) const ANSWER_FIRST: &str = "Apply or reset the Remove strokes first";

/// Whether waiting Remove strokes hold command `id`.
pub(crate) fn blocks(app: &PhotocraftApp, id: &str) -> bool {
    super::bar::strokes_wait(app) && !available(id)
}

/// Whether command `id` is Undo, which takes back the last waiting stroke before it reaches the document's history:
/// `edit.undo` and `history.undo`, its alias in the engine.
pub(crate) fn takes_back_stroke(id: &str) -> bool {
    matches!(id, "edit.undo" | "history.undo")
}

/// Whether command `id` still runs while Remove strokes wait. The Image, Layer, Type, Select and Filter menus are grey as
/// a whole; File keeps Open Recent, Close, the plain saves and Exit; Edit keeps Undo (it takes back the last stroke) and
/// Search; View, Window and Help keep what changes neither the document nor which one is shown. The History commands keep
/// Undo, the snapshot and History Options ones and Set History Brush Source; those that move through the history, delete
/// from it or open a document from it are held. A development recording starts and stops. Other commands outside the menus run, such as the brush size and hardness steps, except the tool choices (a tool preset too, which switches the
/// tool), the colour swap and action playback.
pub(crate) fn available(id: &str) -> bool {
    let Some((menu, item)) = id.split_once('.') else { return true };
    match menu {
        "image" | "layer" | "type" | "select" | "filter" | "workspace" => false,
        "file" => matches!(item, "close" | "save" | "saveAs" | "saveACopy" | "exit" | "clearRecent") || item.starts_with("openRecent."),
        "edit" => matches!(item, "undo" | "search"),
        "view" => {
            let greyed = ["proofSetup", "pixelAspectRatio", "thirtyTwoBitPreviewOptions", "patternPreview", "screenMode.", "newGuide", "clear"];
            !greyed.iter().any(|start| item.starts_with(start)) && !matches!(item, "editSelectedGuides" | "show.showExtrasOptions")
        }
        "window" => {
            !["arrange.", "workspace.", "document."].iter().any(|start| item.starts_with(start))
                && !matches!(
                    item,
                    "newWindowForDocument" | "nextDocument" | "previousDocument" | "panel.adjustments" | "panel.contextualTaskBar" | "toggle.contextualTaskBar"
                )
        }
        "help" => !matches!(item, "about" | "systemInfo"),
        "tools" => !["select.", "nextInGroup."].iter().any(|start| item.starts_with(start)) && item != "swapColors",
        "tool" => item != "presets.select",
        "plugin" => item.starts_with("development."),
        "actions" => item != "play",
        "history" => !matches!(item, "redo" | "stepForward" | "stepBackward" | "selectState" | "selectSnapshot" | "deleteState" | "clear" | "newDocument"),
        _ => true,
    }
}
