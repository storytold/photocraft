//! The Quick Mask button's tooltip and its double click (#14012, #19871). The tooltip reads the command's name and
//! shortcut, "Edit in Quick Mask Mode (Q)" or, in Quick Mask, "Exit Quick Mask Mode (Q)", and a second line
//! "Double click to change Quick Mask Mode options". A double click on the button enters Quick Mask when it is off and
//! opens Quick Mask Options, the dialog the Channels panel's temporary row opens too.

use std::hash::{Hash, Hasher};

use craft::ui::contract::{Gap, Pad, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;
use craft::ui::rails::ToolTips;
use craft::ui::style::SurfaceKind;
use serde_json::json;

use super::{PhotocraftApp, QUICK_MASK, QuickMaskState, run_quick_mask};

/// The tip body for one pass: the texts are resolved here, so the body only draws.
pub(super) struct QuickMaskTip {
    title: String,
    hint: String,
    revision: u64,
}

impl QuickMaskTip {
    pub(super) fn new(app: &PhotocraftApp, in_quick_mask: bool) -> Self {
        let name = if in_quick_mask { tl!("Exit Quick Mask Mode") } else { tl!("Edit in Quick Mask Mode") };
        let title = match crate::input::shortcuts::chord(app, QUICK_MASK) {
            Some(chord) => format!("{name} ({})", chord.display(craft::keymap::Platform::current())),
            None => name.to_string(),
        };
        let hint = tl!("Double click to change Quick Mask Mode options").to_string();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&title, &hint).hash(&mut hasher);
        QuickMaskTip { title, hint, revision: hasher.finish() }
    }
}

impl ToolTips<u8> for QuickMaskTip {
    fn has(&self, _: &u8) -> bool {
        true
    }

    fn show(&self, _: &u8, ui: &mut egui::Ui) {
        Stack::new().surface(SurfaceKind::Popup).pad(Pad::Control).gap(Gap::Tight).show(ui, |ui, _| {
            Text::new(self.title.clone()).show(ui);
            Text::new(self.hint.clone()).show(ui);
        });
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

/// The frames of a double click on the button that are still to settle: the number of the frame that saw the double
/// press, and how many frames with the button up have passed since.
#[derive(Clone, Copy)]
struct Pending {
    last_frame: u64,
    up_frames: u8,
    /// The document the double click was on; another active document cancels the action. It is the session's active generation, so a closed tab whose index is reused counts too.
    document: u64,
}

/// Frames with the primary button up to let the click that ends the double click run its toggle first.
const SETTLE_FRAMES: u8 = 2;

/// A double click on the button toggles Quick Mask twice, as its two clicks do. Once the second click is done, the
/// button leaves Quick Mask on (entering it when the clicks left it off) and opens Quick Mask Options.
pub(super) fn after_button(app: &mut PhotocraftApp, ui: &egui::Ui, double_clicked: bool) {
    let ctx = ui.ctx();
    let key = egui::Id::unique("quick-mask-double-click");
    let frame = ctx.cumulative_frame_nr();
    let document = app.session.active_generation();
    let mut pending: Option<Pending> = ctx.data(|d| d.get_temp(key));
    if double_clicked {
        pending = Some(Pending { last_frame: frame, up_frames: 0, document });
    }
    let Some(mut p) = pending else { return };
    if p.document != document {
        ctx.data_mut(|d| d.remove::<Pending>(key));
        return;
    }
    if p.last_frame != frame || double_clicked {
        if !double_clicked && !ctx.input(|i| i.pointer.primary_down()) {
            p.up_frames += 1;
        }
        p.last_frame = frame;
    }
    ctx.request_repaint();
    if p.up_frames < SETTLE_FRAMES {
        ctx.data_mut(|d| d.insert_temp(key, p));
        return;
    }
    ctx.data_mut(|d| d.remove::<Pending>(key));
    if QuickMaskState::of(app) == QuickMaskState::Off {
        let _ = run_quick_mask(app, json!({}));
    }
    if QuickMaskState::of(app) != QuickMaskState::Off {
        let _ = crate::channel_options_ui::open(app, &json!("quickMask"));
    }
}
