//! The base of the interface crates (photocraft#15701): what needs neither the app nor its state.
//! The translations ([`i18n`], [`tl!`]) and the menu tree ([`menu_catalog`]). `photocraft-ui-egui`
//! re-exports both under their old paths.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Translate a string literal into the current UI language: `tl!("Image Size…")`.
#[macro_export]
macro_rules! tl {
    ($s:expr) => {
        $crate::i18n::t($s)
    };
}

pub mod i18n;
pub mod menu_catalog;
