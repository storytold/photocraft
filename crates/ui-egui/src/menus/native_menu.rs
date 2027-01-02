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
    let keyless = keyless_rows(app);
    layout(items::model(app, ctx), ctx, lang, &keyless)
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
/// greyed while type is being edited, whose shortcuts still run (#30411), Cut, Copy and Paste while a pin warp is open
/// ([`PIN_WARP_CLIPBOARD`]), and Rotate View Right while its default key turns the Clone Stamp's source (#27610).
fn keyless_rows(app: &PhotocraftApp) -> Vec<&'static str> {
    use crate::shortcuts::{TEXT_ATTRIBUTES_KEY_OWNER, text_attributes_key};
    let rows = [
        (PIXEL_ASPECT, greyed_but_runnable(app)),
        (TEXT_ATTRIBUTES_KEY_OWNER, text_attributes_key(app)),
        (LAYER_MASK, crate::enable_rules::layer_mask_menu_blocks(app, LAYER_MASK)),
        ("view.rotateRight", crate::move_mods::rotate_view_right_key_is_taken(app)),
    ];
    let mut keyless: Vec<&'static str> = rows.into_iter().filter_map(|(id, keyless)| keyless.then_some(id)).collect();
    if crate::enable_rules::editing_here(app) {
        keyless.extend(crate::menu_catalog::CATALOG.iter().map(|row| row.3).filter(|id| crate::menus::image_menu_greyed_by_type_edit(app, id)));
    }
    keyless.extend(PIN_WARP_CLIPBOARD.into_iter().filter(|id| crate::enable_rules::pin_warp_blocks_edit(app, id)));
    keyless
}

fn layout(model: &items::MenuModel, ctx: &egui::Context, lang: Lang, keyless: &[&str]) -> Layout {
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
    let keys = |chord: &craft::keymap::Chord| holder(ctx, chord);
    let options = LayoutOptions::new(APP_NAME).label(&label).keys(&keys);
    let mut laid = mac_layout(model.source(), &options);
    if !keyless.is_empty() {
        laid.bar.menus.iter_mut().for_each(|menu| clear(&mut menu.children, &is_keyless));
    }
    laid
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
    let keymap = app.framework.keymap_inputs();
    let keyless = keyless_rows(app);
    let model = items::model(app, ctx);
    // The rows' shortcuts also follow `keyless`, which can change while the model stays the same (a pending crop ends).
    let shown = (model.bar.revision(), keymap, keyless.clone());
    for c in native.sync_with(&shown, || layout(model, ctx, lang, &keyless)) {
        log::info!("menu: {} is {} on macOS and {} in PhotoCraft; {}", c.shortcut.portable(), c.system, c.command.id, c.resolution);
    }
    app.services.native_menu = Some(native);
}

#[cfg(test)]
mod tests;
