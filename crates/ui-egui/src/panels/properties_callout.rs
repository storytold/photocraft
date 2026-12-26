//! The callout More properties on the shape layer's task bar brings up (#17451): a ring in the Properties panel and a
//! box beside it that says what the panel shows.
//!
//! It takes no focus. A press elsewhere, Escape, a command or [`SHOWN_FOR`] seconds close it.

use craft::ui::contract::overlay::{Anchor, Dismiss, Place};
use craft::ui::contract::{Bind, LeastWidth, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{TargetMark, Text};
use craft::ui::popover::Popover;
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::Initial;

use craft::behavior::overlay::{Align, Side};

use crate::PhotocraftApp;

/// Seconds the callout stays up when nothing closes it before.
const SHOWN_FOR: f32 = 6.0;

fn text() -> String {
    tl!("Properties of the layer are shown").to_owned()
}

/// Points at the Properties panel from the next pass on. [`show`] tells a screen reader once it draws the callout, as
/// the callout takes no focus; where the panel does not draw (Full Screen Mode, Tab), nothing is announced.
pub(crate) fn open(app: &mut PhotocraftApp) {
    app.properties_callout = true;
    app.properties_callout_announced = false;
}

/// Shows the open callout for the Properties body in `room`.
pub(super) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, room: egui::Rect) {
    if !app.properties_callout {
        return;
    }
    if !app.properties_callout_announced {
        app.properties_callout_announced = true;
        announce(ui.ctx(), text(), Politeness::Polite);
    }
    let tokens = Env::of(ui).tokens.clone();
    // The ring stands in the panel's padding, clear of the fields.
    TargetMark::new(room).id_salt("properties-callout-mark").show_mark(ui);
    let place = Place::anchored(Anchor::Rect(room.expand(tokens.space.gap.section)), Side::Start, Align::Center);
    Popover::new(text(), Bind::bound(&mut app.properties_callout))
        .id_salt("properties-callout")
        .overlay(|overlay| overlay.place(place))
        .max_width(LeastWidth::Popover)
        .dismiss(Dismiss::new().timeout(Some(SHOWN_FOR)))
        .initial_focus(Initial::Keep)
        .show(ui, |ui, _| {
            Text::new(text()).show(ui);
        });
}
