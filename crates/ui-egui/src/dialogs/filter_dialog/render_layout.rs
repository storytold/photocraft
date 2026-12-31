//! The layout of Filter › Render › Flame (#30309) and Picture Frame (#31603): the preview beside the fields, the
//! fields on a Basic and an Advanced tab in the reference application's order, and a visible Reset button between OK
//! and Cancel.
//!
//! [`tabbed`] sorts the dialog's rows by key and puts a tab strip above them ([`tab_row`]). The shown tab is a value
//! of the dialog under [`TAB`], so a script shows a tab with `ui.dialog.set`. The key starts with `__`, as the Preset
//! menu's: the command, the preview, a preset and the remembered values leave it out, so the dialog opens on Basic
//! each time.
//!
//! The rows of the other tab are hidden only while the dialogs are drawn ([`drawing`]). The form refuses a value set
//! from outside for a row it hides, and a script, a recorded step or a preset sets the fields of both tabs whichever
//! one shows: outside a drawing pass the form gets every row as shown.
//!
//! A key a table names that the dialog doesn't have yet is skipped, so a field a later change adds under that key
//! falls into its place; a row no table names (our own Seed, Path and New Layer) goes to the end of the Advanced tab.
//! Rows whose key starts with `__` (the Preset menu) stay above the tab strip.
//!
//! The form's own tabs (`ParamDialog::tabs`) are not used: beside a preview they stand in the row of the rows and the
//! preview, the strip left of the rows rather than above them.
//!
//! The module is not tied to the two filters: a filter dialog opts in with an entry in [`TABS`].

use std::borrow::Cow;
use std::cell::Cell;

use craft::behavior::{DisplayOrder, ItemSource, SelectionChange};
use craft::ui::contract::{CollectionEvent, Props as _, Show as _, ShowCollection as _};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param};
use craft::ui::runtime::access::part_key;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::tabs::{DialogTabLook, Tab, TabStrip};
use photocraft_engine::render_cmds::PICTURE_FRAME;
use serde_json::Value;

use crate::PhotocraftApp;

const FLAME: &str = "filter.render.flame";

/// The footer id of the Reset button.
pub(crate) const RESET: &str = "reset";
/// The key of the shown tab: [`BASIC`] or [`ADVANCED`].
pub(crate) const TAB: &str = "__tab";
/// The tabs' values. A tab's automation key is `<command>.tab.<value>`.
pub(crate) const BASIC: &str = "basic";
pub(crate) const ADVANCED: &str = "advanced";
const TAB_VALUES: [&str; 2] = [BASIC, ADVANCED];

/// A dialog's rows by tab, top to bottom.
struct Tabs {
    command: &'static str,
    basic: &'static [&'static str],
    advanced: &'static [&'static str],
}

/// The dialogs with this layout and their rows in the reference application's order.
const TABS: [Tabs; 2] = [
    Tabs {
        command: FLAME,
        basic: &["flameType", "length", "randomizeLength", "width", "angle", "interval", "adjustIntervalForLoops", "useCustomColor", "color", "quality"],
        advanced: &["turbulent", "jag", "opacity", "flameLines", "flameBottomAlignment", "flameStyle", "flameShape", "randomizeShapes", "arrangement"],
    },
    Tabs {
        command: PICTURE_FRAME,
        basic: &["frame", "vineColor", "margin", "size", "arrangement", "flower", "flowerColor", "flowerSize", "leaf", "leafColor", "leafSize"],
        advanced: &["lines", "thickness", "angle", "fade", "invert"],
    },
];

fn tabs_of(command: &str) -> Option<&'static Tabs> {
    TABS.iter().find(|tabs| tabs.command == command)
}

/// Whether `command`'s dialog has the tabs, the preview beside them and the Reset button.
pub(crate) fn owns(command: &str) -> bool {
    tabs_of(command).is_some()
}

/// `params` as the rows above the tab strip (those whose key starts with `__`), the rows of the Basic tab and the
/// rows of the Advanced tab. Every row lands in exactly one of the three, whatever `params` holds.
fn split(tabs: &Tabs, params: Vec<Param>) -> (Vec<Param>, Vec<Param>, Vec<Param>) {
    let (shared, mut rest): (Vec<Param>, Vec<Param>) = params.into_iter().partition(|row| row.key.starts_with("__"));
    let mut take = |keys: &[&str]| {
        let mut rows = Vec::new();
        for key in keys {
            // A key listed twice finds its row once; a second row of the same key stays in `rest`.
            if let Some(at) = rest.iter().position(|row| row.key == *key) {
                rows.push(rest.remove(at));
            }
        }
        rows
    };
    let basic = take(tabs.basic);
    let mut advanced = take(tabs.advanced);
    // Our own rows, and any row no table names, in the order the command gives them.
    advanced.append(&mut rest);
    (shared, basic, advanced)
}

thread_local! {
    /// How many [`Drawing`] guards this thread holds.
    static DRAWING: Cell<u32> = const { Cell::new(0) };
}

/// While it lives, the dialogs of this thread are being drawn.
pub(crate) struct Drawing(());

/// Marks the pass that draws the dialogs, until the guard is dropped.
pub(crate) fn drawing() -> Drawing {
    let _ = DRAWING.try_with(|held| held.set(held.get().saturating_add(1)));
    Drawing(())
}

impl Drop for Drawing {
    fn drop(&mut self) {
        let _ = DRAWING.try_with(|held| held.set(held.get().saturating_sub(1)));
    }
}

fn is_drawing() -> bool {
    DRAWING.try_with(|held| held.get() > 0).unwrap_or(false)
}

/// The rows of `command`'s dialog for the form: [`tabbed_for`] with the tab `fields` show while the dialogs are
/// drawn, and with every row shown otherwise.
pub(crate) fn tabbed(command: &str, params: Vec<Param>, fields: &DialogFields) -> Vec<Param> {
    tabbed_for(command, params, is_drawing().then(|| shown_tab(fields)))
}

/// The rows of `command`'s dialog: the rows above the tabs, the tab strip, then the rows of the Basic and of the
/// Advanced tab. With a tab `shown`, the rows of the other tab are hidden; they keep their values. A dialog without
/// the layout keeps its rows as they are.
pub(crate) fn tabbed_for(command: &str, params: Vec<Param>, shown: Option<&str>) -> Vec<Param> {
    let Some(tabs) = tabs_of(command) else { return params };
    let (mut rows, basic, advanced) = split(tabs, params);
    rows.push(tab_row(command));
    for (tab, of_tab) in [(BASIC, basic), (ADVANCED, advanced)] {
        let hidden = shown.is_some_and(|shown| shown != tab);
        rows.extend(of_tab.into_iter().map(|row| if hidden { row.shown(false) } else { row }));
    }
    rows
}

/// The tab `fields` show: Basic unless they name Advanced. A script's value arrives as JSON.
pub(crate) fn shown_tab(fields: &DialogFields) -> &'static str {
    let named = match fields.get(TAB) {
        Some(FieldValue::Text(tab)) => Some(tab.as_str()),
        Some(FieldValue::Json(Value::String(tab))) => Some(tab.as_str()),
        _ => None,
    };
    if named == Some(ADVANCED) { ADVANCED } else { BASIC }
}

fn title(tab: usize) -> &'static str {
    if tab == 0 { tl!("Basic") } else { tl!("Advanced") }
}

/// The two tabs as the strip's item source, keyed by position.
struct Titles;

impl DisplayOrder<usize> for Titles {
    fn len(&self) -> usize {
        TAB_VALUES.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < TAB_VALUES.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        (at < TAB_VALUES.len()).then(|| Cow::Borrowed(title(at)))
    }
}

impl ItemSource<usize> for Titles {}

/// The tab strip: a row without a label over the width of the rows, in the app's dialog tab look.
fn tab_row(command: &str) -> Param {
    let command = command.to_owned();
    let name =
        Label::from(photocraft_engine::commands::find(&command).map(|spec| crate::i18n::t(spec.label).trim_end_matches('…').to_string()).unwrap_or_default());
    Param::custom(TAB, name.clone(), move |ui, fields, _| {
        let held = shown_tab(fields);
        let mut shown = usize::from(held == ADVANCED);
        let look = Env::of(ui).get::<DialogTabLook>();
        let strip = TabStrip::new(name.clone()).kind(look.kind()).shown(shown).show_items(ui, &Titles, &mut |key, _| {
            let value = TAB_VALUES.get(*key).copied().unwrap_or(BASIC);
            Tab::new(Label::from(title(*key).to_string())).automation_key(part_key(&command, &format!("tab.{value}")))
        });
        for event in strip.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.into_iter().last()
            {
                shown = key.min(TAB_VALUES.len() - 1);
            }
        }
        let now = TAB_VALUES.get(shown).copied().unwrap_or(BASIC);
        // Also when nothing was picked: a value that names no tab, or one a script set as JSON, becomes the tab shown.
        if fields.get(TAB) != Some(&FieldValue::Text(now.to_owned())) {
            fields.set(TAB, FieldValue::Text(now.to_owned()));
        }
        if look.rule_under() {
            craft::ui::display::Divider::horizontal().show(ui);
        }
        strip.response.response
    })
    .full_width()
    .opens_with(FieldValue::Text(BASIC.to_owned()))
    .not_remembered()
}

/// The Reset button. Its role places it between OK and Cancel in the button column; it keeps the dialog open.
pub(crate) fn reset_button() -> (String, FooterButton) {
    (RESET.to_owned(), FooterButton::new(tl!("Reset").to_string(), DialogRole::Alternate).stays_open(true).key(RESET))
}

/// The `PARAM_FAMILIES` footer of these dialogs: Reset sets the fields of both tabs to their defaults, as the Preset
/// menu's Default does, and the menu then shows Default. The shown tab stays.
pub(crate) fn footer(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    if action != RESET {
        return;
    }
    let Some(command) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.key().map(str::to_owned)) else { return };
    if owns(&command) {
        super::filter_presets::apply_default(app, id, &command);
    }
}

#[cfg(test)]
#[path = "render_layout_testing.rs"]
mod testing;

#[cfg(test)]
#[path = "../flame_layout_tests.rs"]
mod flame_layout_tests;

#[cfg(test)]
#[path = "../picture_frame_layout_tests.rs"]
mod picture_frame_layout_tests;
