//! The Compare with Original button's tooltip card (#28256): the command's name, its key when it has one, and one line
//! about what it does. Like the tools' cards it follows Preferences › Notifications › Rich Tooltips; with that off the
//! button shows its plain label.

use std::hash::{Hash, Hasher};

use craft::ui::contract::{Gap, Show as _, ShowContainer as _};
use craft::ui::display::{Kbd, Text};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::rails::ToolTips;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::style::TypeRole;

use super::{COMPARE, PhotocraftApp};

/// The card for one pass.
pub(super) struct CompareTip {
    /// Rich Tooltips is on and quiet mode is off.
    on: bool,
    /// Moves with the interface language and the keys, which the card shows.
    revision: u64,
}

impl CompareTip {
    pub(super) fn new(app: &PhotocraftApp) -> Self {
        let on = app.session.prefs().notifications.rich_tooltips_on();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (crate::i18n::current().code(), app.session.prefs.catalog_rev()).hash(&mut hasher);
        CompareTip { on, revision: hasher.finish() }
    }
}

impl ToolTips<u8> for CompareTip {
    fn has(&self, _: &u8) -> bool {
        self.on
    }

    fn show(&self, _: &u8, ui: &mut egui::Ui) {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Row::new().gap(Gap::Inline).align(RowAlign::Center).show(ui, |ui, _| {
                Text::new(tl!("Compare with Original").to_owned()).role(TypeRole::BodyStrong).show(ui);
                Kbd::command(CommandRef::new(COMPARE)).keycap(true).show(ui);
            });
            Text::new(tl!("Shows the image as you opened it next to how it looks now.").to_owned()).show(ui);
        });
    }

    fn independent_of_plain_tooltips(&self) -> bool {
        true
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}
