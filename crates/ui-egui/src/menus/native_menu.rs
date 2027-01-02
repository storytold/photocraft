//! The macOS menu bar: the same menus as the in-window bar ([`crate::menus::items::model`]), laid
//! out the way a Mac app's are by craft-menu's [`mac_layout`] and handed to craft-menu's platform
//! backend.
//!
//! craft-menu owns the layout, the clash rules, the key equivalents and the driver. This module
//! supplies what is PhotoCraft's: the app name, the translated labels, the shortcuts bound outside
//! the menus and the gate and modal rules ([`crate::menus::menu_gate`]). The menus are laid out again
//! only when the model's bar, the keymap or the greyed Pixel Aspect Ratio Correction row's missing key
//! equivalent ([`greyed_but_runnable`]) changed.
//!
//! A menu click is a fired command ([`poll`] fires it with `FireSource::Menu`); the runtime's
//! drain runs it like any other fired command, so the menu has no command path of its own.

use craft::menu::{Layout, LayoutOptions, NativeMenu, Node, mac_layout};
use craft::ui::runtime::commands::{FireSource, fire, holder};
use craft::ui::runtime::windows::WindowHost;

use crate::PhotocraftApp;
use crate::i18n::{Lang, language_scope, tr};
use crate::menus::items;

/// The name the app menu, About, Hide and Quit show.
pub const APP_NAME: &str = "PhotoCraft";

/// The Mac menu layout in the saved interface language.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn laid_out(app: &mut PhotocraftApp, ctx: &egui::Context) -> Layout {
    let lang = Lang::from_pref(&app.session.prefs().interface.language);
    let _language = language_scope(lang);
    let user_cmd_h = cmd_hides_app(app).then(|| user_cmd_h(app.session.prefs()));
    let keyless = keyless_rows(app);
    layout(items::model(app, ctx), ctx, lang, user_cmd_h, &keyless)
}

const PIXEL_ASPECT: &str = "view.pixelAspectRatioCorrection";
/// Every row of Layer › Layer Mask: an id with a dot at its end stands for all ids that start with it.
const LAYER_MASK: &str = "layer.layerMask.";

/// Pixel Aspect Ratio Correction while its row is greyed but its command may still run (square pixels, #27926). AppKit
/// matches a key equivalent against the item it was laid out with, and a greyed item swallows the press, so the row
/// keeps no key equivalent then and the press reaches egui as a key press.
fn greyed_but_runnable(app: &PhotocraftApp) -> bool {
    crate::menus::can_run(app, PIXEL_ASPECT) && !crate::menus::is_enabled(app, PIXEL_ASPECT)
}

/// Cut, Copy and Paste, whose keys a focused options-bar field still needs while an open pin warp greys their rows
/// (#31220): the canvas refuses them at dispatch.
const PIN_WARP_CLIPBOARD: [&str; 3] = ["edit.cut", "edit.copy", "edit.paste"];

/// The rows laid out without a key equivalent, so their press reaches egui: Pixel Aspect Ratio Correction
/// ([`greyed_but_runnable`]), the filter whose key is Paste Text Attributes while type is being edited (#28244), and
/// Layer › Layer Mask while it is greyed as a whole, where the commands may still run (#30512), and the Image rows
/// greyed while type is being edited, whose shortcuts still run (#30411), and Cut, Copy and Paste while a pin warp is
/// open ([`PIN_WARP_CLIPBOARD`]).
fn keyless_rows(app: &PhotocraftApp) -> Vec<&'static str> {
    use crate::shortcuts::{TEXT_ATTRIBUTES_KEY_OWNER, text_attributes_key};
    let rows = [
        (PIXEL_ASPECT, greyed_but_runnable(app)),
        (TEXT_ATTRIBUTES_KEY_OWNER, text_attributes_key(app)),
        (LAYER_MASK, crate::enable_rules::layer_mask_menu_blocks(app, LAYER_MASK)),
    ];
    let mut keyless: Vec<&'static str> = rows.into_iter().filter_map(|(id, keyless)| keyless.then_some(id)).collect();
    if crate::enable_rules::editing_here(app) {
        keyless.extend(crate::menu_catalog::CATALOG.iter().map(|row| row.3).filter(|id| crate::menus::image_menu_greyed_by_type_edit(app, id)));
    }
    keyless.extend(PIN_WARP_CLIPBOARD.into_iter().filter(|id| crate::enable_rules::pin_warp_blocks_edit(app, id)));
    keyless
}

fn layout(model: &items::MenuModel, ctx: &egui::Context, lang: Lang, user_cmd_h: Option<Option<craft::keymap::CommandRef>>, keyless: &[&str]) -> Layout {
    let is_keyless = |id: &str| keyless.iter().any(|k| id == *k || (k.ends_with('.') && id.starts_with(k)));
    fn clear(nodes: &mut [Node], is_keyless: &dyn Fn(&str) -> bool) {
        for node in nodes {
            match node {
                Node::Item(item) if is_keyless(item.command.id.as_str()) => item.shortcut = None,
                Node::Submenu { children, .. } => clear(children, is_keyless),
                _ => {}
            }
        }
    }
    let label = |english: &'static str| tr(lang, english).to_string();
    // The system items give way to the command the keymap gives a key to, in a menu or not (tool keys, canvas keys).
    let keys = keys_under(user_cmd_h, move |chord| holder(ctx, chord));
    let options = LayoutOptions::new(APP_NAME).label(&label).keys(&keys);
    let mut laid = mac_layout(model.source(), &options);
    if !keyless.is_empty() {
        laid.bar.menus.iter_mut().for_each(|menu| clear(&mut menu.children, &is_keyless));
    }
    laid
}

/// What a layout's system items give way to: the command the keymap gives a key to, in a menu or not (tool keys,
/// canvas keys). With ⌘H Hides PhotoCraft on, only a ⌘H the user gave a command keeps Hide off ⌘H: a workspace's
/// scoped ⌘H (Content-Aware Fill's Hide Sampling Area) works only inside that workspace.
pub(crate) fn menu_keys<'a>(app: &PhotocraftApp, ctx: &'a egui::Context) -> impl Fn(&craft::keymap::Chord) -> Option<craft::keymap::CommandRef> + 'a {
    keys_under(cmd_hides_app(app).then(|| user_cmd_h(app.session.prefs())), move |chord| holder(ctx, chord))
}

/// [`menu_keys`] over the keymap's `holder`: while ⌘H Hides PhotoCraft is in effect, `user_cmd_h` is the command the
/// user gave ⌘H, if any, and stands in for the keymap's holder of it.
fn keys_under(
    user_cmd_h: Option<Option<craft::keymap::CommandRef>>,
    holder: impl Fn(&craft::keymap::Chord) -> Option<craft::keymap::CommandRef>,
) -> impl Fn(&craft::keymap::Chord) -> Option<craft::keymap::CommandRef> {
    let cmd_h = craft::keymap::Chord::parse("Cmd+H").ok();
    move |chord| match &user_cmd_h {
        Some(own) if Some(chord) == cmd_h.as_ref() => own.clone(),
        _ => holder(chord),
    }
}

/// Whether ⌘H Hides PhotoCraft is in effect: it moved View › Extras off ⌘H.
fn cmd_hides_app(app: &PhotocraftApp) -> bool {
    app.session.prefs().interface.default_shortcut("view.extras", Some("Cmd+H")) != Some("Cmd+H")
}

/// The command the user gave ⌘H, as a main or further key: with ⌘H Hides PhotoCraft on, no default of PhotoCraft's
/// has ⌘H (View › Extras moved to ⌃⌘H), so only such a key keeps Hide off it. Read from the preferences rather than
/// the runtime's keymap, which follows them a frame later.
fn user_cmd_h(prefs: &photocraft_engine::prefs::Preferences) -> Option<craft::keymap::CommandRef> {
    use photocraft_engine::prefs::normalize_shortcut;
    let cmd_h = normalize_shortcut("Cmd+H");
    let main = prefs.shortcuts.iter().find(|(_, key)| normalize_shortcut(key) == cmd_h).map(|(id, _)| id);
    let further = || prefs.alternate_shortcuts.iter().find(|(_, keys)| keys.iter().any(|key| normalize_shortcut(key) == cmd_h)).map(|(id, _)| id);
    main.or_else(further).map(|id| crate::shortcut_dispatch::keymap_command(id))
}

/// Installs the macOS menu bar; `None` where there is none (every other platform).
#[cfg(target_os = "macos")]
pub fn install(ctx: &egui::Context, app: &mut PhotocraftApp) -> Option<NativeMenu> {
    let layout = laid_out(app, ctx);
    craft::menu::mac::install_with(ctx, &layout.bar, craft::menu::mac::MacOptions::default().window_list(false))
}

/// Installs the macOS menu bar; `None` where there is none (every other platform).
#[cfg(not(target_os = "macos"))]
pub fn install(_ctx: &egui::Context, _app: &mut PhotocraftApp) -> Option<NativeMenu> {
    None
}

/// Before the frame: reads the menu's events and fires the clicks the gate allows into the runtime.
/// Key equivalents reach egui as key presses inside craft-menu's driver.
pub fn poll(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(native) = app.services.native_menu.as_mut() else { return };
    native.poll(ctx);
    let clicks = native.take_clicks(ctx);
    for command in clicks {
        if crate::dialogs::full_screen_notice::native_selection(app, &command) {
            continue;
        }
        fire(ctx, command, FireSource::Menu);
    }
}

/// Once per frame after the pass: sets what may run from the menus and brings the menus up to date
/// when what they show changed: the model's bar (its revision), the keymap whose keys the layout
/// gives way to, or which rows have to go without their key equivalent ([`keyless_rows`]).
pub fn sync(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Taken out for the pass: the layout borrows the whole app.
    let Some(mut native) = app.services.native_menu.take() else { return };
    let (gate, rules) = crate::menus::menu_gate(app);
    native.set_gate(gate.text_editing(WindowHost::of(ctx).typing()));
    native.set_modal_rules(rules);
    // The revision and layout must both use the saved language, even before drawing catches up.
    let lang = Lang::from_pref(&app.session.prefs().interface.language);
    let _language = language_scope(lang);
    let user_cmd_h = cmd_hides_app(app).then(|| user_cmd_h(app.session.prefs()));
    let keymap = app.framework.keymap_inputs();
    let keyless = keyless_rows(app);
    let model = items::model(app, ctx);
    // The rows' shortcuts also follow `keyless`, which can change while the model stays the same (a pending crop ends).
    let shown = (model.bar.revision(), keymap, user_cmd_h.clone(), keyless.clone());
    for c in native.sync_with(&shown, || layout(model, ctx, lang, user_cmd_h.clone(), &keyless)) {
        log::info!("menu: {} is {} on macOS and {} in PhotoCraft; {}", c.shortcut.portable(), c.system, c.command.id, c.resolution);
    }
    app.services.native_menu = Some(native);
}

#[cfg(test)]
mod tests;
