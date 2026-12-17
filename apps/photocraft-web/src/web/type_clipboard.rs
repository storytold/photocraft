//! Capture clipboard provenance alongside eframe's plain-text paste event.
use crate::paste_queue::PasteQueue;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast as _, closure::Closure};
use web_sys::ClipboardEvent;

const MARKER: &str = "application/x-photocraft-type-copy";

#[derive(Default)]
pub(super) struct Browser {
    copying: Rc<Cell<Option<ClipboardEvent>>>,
    pub(super) pasted: Rc<RefCell<PasteQueue>>,
}

impl Browser {
    pub(super) fn listen() -> Self {
        let clipboard = Self::default();
        let Some(window) = web_sys::window() else { return clipboard };
        let copying = clipboard.copying.clone();
        let pasted = clipboard.pasted.clone();
        let listener = Closure::<dyn FnMut(ClipboardEvent)>::new(move |event: ClipboardEvent| {
            if event.type_() == "paste" {
                let marker = event.clipboard_data().and_then(|data| data.get_data(MARKER).ok());
                pasted.borrow_mut().captured(marker.as_deref());
            } else {
                copying.set(Some(event));
            }
        });
        for name in ["copy", "cut", "paste"] {
            let _ = window.add_event_listener_with_callback_and_bool(name, listener.as_ref().unchecked_ref(), true);
        }
        listener.forget();
        clipboard
    }
}

impl photocraft_ui_egui::TypeClipboard for Browser {
    fn copy(&mut self, text: &str) -> bool {
        // eframe runs the editor synchronously during Copy and Cut. A menu request
        // outside that dispatch must leave the normal window copy intact.
        let Some(event) = self.copying.take().filter(|e| e.current_target().is_some()) else { return false };
        let Some(data) = event.clipboard_data() else { return false };
        if data.set_data("text/plain", text).is_err() {
            return false;
        }
        let marker = js_sys::Math::random().to_string();
        self.pasted.borrow_mut().copied(data.set_data(MARKER, &marker).ok().map(|()| marker));
        event.prevent_default();
        true
    }

    fn owns_paste(&mut self) -> bool {
        self.pasted.borrow_mut().owns_paste()
    }
}
