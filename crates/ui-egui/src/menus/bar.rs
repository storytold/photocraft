use craft::menu::MenuBarUi;

use super::PhotocraftApp;
use super::items;
use super::menu_gate;

/// Mnemonic letters of the top-level menus (File F, Edit E, …), followed by the English command-specific letters: the B
/// of "Background", the A of Group from Layers (#18189), and the rows whose letter in the reference application is not
/// the first free one (Alt+L, K links layers; Alt+L, F flattens, #15406; Smart Objects keeps its B once Link Layers
/// holds K and Mask All Objects moves on). Edit's submenus hold a letter because the rows above them take every one of
/// theirs (Alt+E, A opens Transform, titled Transform Points or Transform Path while it transforms those, #27033); Stroke, Find
/// and Replace Text and Define Brush Preset hold one so that no row without a shortcut loses its letter to them. All of
/// these are the reference application's letters, except the E of Presets, which has none there. Filter › Render holds R
/// and RAW Develop Filter holds W so Render gets an access key without taking A from Adaptive Wide Angle or starving Other
/// (#36191). Titles and submenus are named by their English label, rows by their command id. A preferred letter is held
/// before any row takes its first free letter, so it only falls back when the shown label lacks it or an earlier row
/// prefers the same letter.
pub(super) const PREFERRED: [(&str, char); 30] = [
    ("File", 'F'),
    ("Edit", 'E'),
    ("Image", 'I'),
    ("Layer", 'L'),
    ("Type", 'Y'),
    ("Select", 'S'),
    ("Filter", 'T'),
    ("View", 'V'),
    ("Plugins", 'P'),
    ("Window", 'W'),
    ("Help", 'H'),
    ("layer.new.layerFromBackground", 'B'),
    ("layer.new.groupFromLayers", 'A'),
    ("image.adjustments.selectiveColor", 'S'),
    ("New Fill Layer", 'W'),
    ("Smart Objects", 'B'),
    ("layer.linkLayers", 'K'),
    ("layer.flattenImage", 'F'),
    ("Paste Special", 'I'),
    ("Transform", 'A'),
    ("Transform Points", 'A'),
    ("Transform Path", 'A'),
    ("Purge", 'R'),
    ("Presets", 'E'),
    ("Preferences", 'N'),
    ("edit.stroke", 'S'),
    ("edit.findAndReplaceText", 'X'),
    ("edit.defineBrushPreset", 'B'),
    ("filter.cameraRaw", 'W'),
    ("Render", 'R'),
];

/// The letters of Layer > New Adjustment Layer in English, all the reference application's (#28268): Light and Levels
/// share L, which moves between them until Enter runs one (it runs the only enabled one at once), and Color Lookup has
/// none. Brightness/Contrast, which has no row there, takes the first letter these leave free.
const NEW_ADJUSTMENT_LAYER: [(&str, Option<char>); 18] = [
    ("layer.newAdjustmentLayer.light", Some('L')),
    ("layer.newAdjustmentLayer.vibrance", Some('R')),
    ("layer.newAdjustmentLayer.clarityDehaze", Some('C')),
    ("layer.newAdjustmentLayer.grain", Some('G')),
    ("layer.newAdjustmentLayer.levels", Some('L')),
    ("layer.newAdjustmentLayer.curves", Some('V')),
    ("layer.newAdjustmentLayer.exposure", Some('E')),
    ("layer.newAdjustmentLayer.hueSaturation", Some('H')),
    ("layer.newAdjustmentLayer.colorBalance", Some('B')),
    ("layer.newAdjustmentLayer.blackWhite", Some('K')),
    ("layer.newAdjustmentLayer.photoFilter", Some('F')),
    ("layer.newAdjustmentLayer.channelMixer", Some('X')),
    ("layer.newAdjustmentLayer.colorLookup", None),
    ("layer.newAdjustmentLayer.selectiveColor", Some('S')),
    ("layer.newAdjustmentLayer.invert", Some('I')),
    ("layer.newAdjustmentLayer.posterize", Some('P')),
    ("layer.newAdjustmentLayer.threshold", Some('T')),
    ("layer.newAdjustmentLayer.gradientMap", Some('M')),
];

fn fixed_letters(language: &str) -> &'static [(&'static str, Option<char>)] {
    if language == "en" { &NEW_ADJUSTMENT_LAYER } else { &[] }
}

fn mnemonic_letters(language: &str) -> &'static [(&'static str, char)] {
    // Keep English Background B (#20023) and Group from Layers A (#18189). Translated menus keep their own letters.
    if language == "en" { &PREFERRED } else { &PREFERRED[..super::TOP_MENUS.len()] }
}

/// Draws the in-window menu bar over the one menu model. Picks are fired commands from
/// `FireSource::Menu`, run by the frame's command drain; the bar's keys wait while a dialog or the
/// shortcut recorder has the keyboard.
///
/// A menu shown whole for one open (Show All Menu Items, a ⌘-click on its title, #14333) opens again in the pass after
/// Show All Menu Items closed it (as the overflow menu when its title is folded into "…"), and shows as set in
/// Edit › Menus again once the bar's menus close or another menu opens in its place.
pub fn menu_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (gate, _) = menu_gate(app);
    let ctx = ui.ctx().clone();
    let pass = ctx.cumulative_pass_nr();
    let reopen = app.menu_show_all.reopen.filter(|until| pass <= *until).is_some();
    let full = app.menu_show_all.full.clone();
    // The macOS bar keeps its whole menu until another command runs.
    let native = app.services.native_menu.is_some();
    let right_aligned = app.session.prefs().workspace.align_ui_to_os_settings && os_right_handed_menus(&ctx);
    let model = items::model(app, &ctx);
    let english = |menu: &craft::menu::Menu| menu.english.clone().unwrap_or_else(|| menu.title.clone());
    let mut bar = MenuBarUi::new(&model.bar)
        .mnemonics(mnemonic_letters(crate::i18n::current().code()))
        .fixed_mnemonics(fixed_letters(crate::i18n::current().code()))
        .help_search(true)
        .keyboard(!(gate.modal || gate.recording_shortcut))
        .right_aligned(right_aligned);
    if reopen && let Some(at) = full.as_deref().and_then(|title| model.bar.menus.iter().position(|menu| english(menu) == title)) {
        bar = bar.open_menu(at);
    }
    let shown = bar.show(ui);
    let command_opened = shown.command_opened.and_then(|at| model.bar.menus.get(at)).map(english);
    let open_title = shown.open_title.and_then(|at| model.bar.menus.get(at)).map(english);
    let show_all = &mut app.menu_show_all;
    // The request holds until the menu shows: a pass egui discards drops the open.
    if shown.open || !reopen {
        show_all.reopen = None;
    }
    if let Some(title) = command_opened {
        show_all.full = Some(title);
        show_all.shown_as_title = true;
        ctx.request_repaint();
    } else if show_all.reopen.is_none() && !native {
        // Closed in this run of the bar and the pass before (the bar can run more than once in a pass), or another
        // menu took its place: another title's, or the overflow menu's once the menu showed under its own title.
        // Moving back to it is a new open, which hides the items again.
        let closed = !shown.open && !craft::ui::menu::bar::is_open(&ctx);
        let moved = match &open_title {
            Some(title) => show_all.full.as_ref() != Some(title),
            None => shown.open && show_all.shown_as_title,
        };
        if closed || moved {
            show_all.full = None;
            show_all.shown_as_title = false;
        } else if open_title.is_some() {
            show_all.shown_as_title = true;
        }
    }
    crate::dialogs::full_screen_notice::after_menu(app, ui);
}

/// Whether the operating system asks for right-handed menus, which open to the left of their title's right edge.
fn os_right_handed_menus(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(os_setting())).unwrap_or_else(system_right_handed_menus)
}

/// Where a value that stands in for the system's menu alignment is kept: tests set it.
fn os_setting() -> egui::Id {
    egui::Id::unique("photocraft-os-right-handed-menus")
}

/// The Windows menu alignment (`SM_MENUDROPALIGNMENT`), read as the menus draw, so a change of it needs no restart.
#[cfg(target_os = "windows")]
fn system_right_handed_menus() -> bool {
    winsafe::GetSystemMetrics(winsafe::co::SM::MENUDROPALIGNMENT) != 0
}

/// No other system has the setting.
#[cfg(not(target_os = "windows"))]
fn system_right_handed_menus() -> bool {
    false
}

/// The commands of the menu model's bar as the command palette lists them, with each path and the English names the model carries. The model's
/// source is laid out with the options the model was built with, so the palette and the bars agree.
pub(crate) fn help_entries(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<craft::ui::menu::HelpEntry> {
    use craft::menu::LayoutOptions;
    let lang = crate::i18n::current();
    let model = items::model(app, ctx);
    let label = |s: &'static str| crate::i18n::tr(lang, s).to_string();
    let keys = |chord: &craft::keymap::Chord| craft::ui::runtime::commands::holder(ctx, chord);
    let options = LayoutOptions::new(crate::native_menu::APP_NAME).label(&label).keys(&keys);
    model.source().help_entries(items::target(ctx), &options)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "align_ui_os_tests.rs"]
mod align_ui_os_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "group_from_layers_access_key_tests.rs"]
mod group_from_layers_access_key_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "submenu_access_key_runs_entry_tests.rs"]
mod submenu_access_key_runs_entry_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "new_adjustment_layer_access_keys_tests.rs"]
mod new_adjustment_layer_access_keys_tests;
