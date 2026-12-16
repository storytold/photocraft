//! Keep Type's ownership separate from every other clipboard writer (#23679).
use craft::platform::clipboard::{Clipboard, SystemClipboard, Written};

pub(super) struct Native(Clipboard);

impl Native {
    pub(super) fn new() -> Self {
        Self(Clipboard::new(SystemClipboard::new()))
    }
}

impl photocraft_ui_egui::TypeClipboard for Native {
    fn copy(&mut self, text: &str) -> bool {
        crate::crash_guard::guard("Copy", || {
            #[cfg(any(windows, target_os = "macos"))]
            let written = self.0.write_text(text);
            // X11 compares the offered bytes, and some Wayland backends do the same.
            // Give each copy a distinct HTML flavour alongside the unmodified plain text.
            #[cfg(not(any(windows, target_os = "macos")))]
            let written = self.0.write(&[marked_html(text), craft::platform::clipboard::Flavor::text(text)]);
            Ok(matches!(written, Ok(Written::Written)))
        })
        .unwrap_or(false)
    }

    fn owns_paste(&mut self) -> bool {
        crate::crash_guard::guard("Paste", || {
            // Require the pasteboard change count or Windows owner marker. If unavailable,
            // comparing just the text would revive stale formatting.
            #[cfg(any(windows, target_os = "macos"))]
            let ours = self.0.backend_mut().owns() == Some(true);
            #[cfg(not(any(windows, target_os = "macos")))]
            let ours = self.0.holds_ours();
            Ok(ours)
        })
        .unwrap_or(false)
    }
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn marked_html(text: &str) -> craft::platform::clipboard::Flavor {
    use craft::platform::clipboard::{Flavor, HTML};
    use std::hash::{BuildHasher, RandomState};

    let mark = RandomState::new().hash_one(());
    let escaped = craft::menu::shortcuts::summary::escape_html(text);
    let html = format!(r#"<span style="white-space: pre-wrap" data-photocraft-copy="{mark:x}">{escaped}</span>"#);
    Flavor::new(HTML, html.into_bytes())
}

#[cfg(test)]
#[test]
fn identical_type_copies_are_distinguishable_and_literal() {
    let text = "<b>A & B</b>";
    let first = marked_html(text);
    assert_ne!(first.data, marked_html(text).data);
    assert!(String::from_utf8_lossy(&first.data).contains("&lt;b&gt;A &amp; B&lt;/b&gt;"));
}
