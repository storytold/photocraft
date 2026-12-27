//! Images from the system clipboard in the browser (#7842).
//!
//! A page can read the clipboard only in a `paste` event, the default action of Ctrl+V (⌘V),
//! and an image comes in it as a file that has to be read and decoded asynchronously. eframe
//! forwards only the text of a paste, so the app never saw the image and Ctrl+V reported an
//! empty clipboard. Here each paste event's image is read, decoded and kept as what the system
//! clipboard holds: `Services::clipboard_get_image` hands it to the app as the desktop's
//! clipboard read does, and the page's input waits while it is read, so the Ctrl+V among it
//! pastes it ([`Held`]). Input behind that paste waits one more frame so the paste command runs
//! before it, and browser document opens and dropped files wait while the paste keeps its
//! destination.
//!
//! A paste from the browser's own Edit menu comes with no key press, so once its image has been
//! read the shell presses ⌘V for it ([`WebClipboard::take_press`]).
//!
//! This build doesn't put PhotoCraft's own copies on the system clipboard, so a copy made in
//! PhotoCraft stays newer than the image there. It stops being newer only once the page has lost
//! focus or been hidden (another app may copy then) and a later paste shows the clipboard
//! holding a different image than the one under the copy. When no paste showed what was under
//! the copy, any image counts as different: an image that was on the clipboard before the copy,
//! never pasted, then wins over the copy after a trip away. Putting copies on the system
//! clipboard (the copy half of #7308) would remove that case. Losing focus also makes the image
//! the last paste showed unknown: Edit › Paste from PhotoCraft's menu has no paste event to read,
//! so it asks for Ctrl+V until one comes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use photocraft_ui_egui::{Services, i18n};

/// RGBA8 pixels with their width and height, as `Services::clipboard_get_image` returns them.
pub type Pixels = (u32, u32, Vec<u8>);

/// What the page has seen of the system clipboard. The `paste` listener, the clipboard services
/// and the shell share it; the page has a single thread.
#[derive(Clone, Default)]
pub struct WebClipboard(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    /// The image the last paste event carried; `None` when it carried none (text, nothing) or
    /// before the first paste.
    shown: Option<Shown>,
    /// The last image known to be on the system clipboard: the baseline a copy is newer than.
    /// A failed read leaves it alone rather than making the baseline unknown.
    known: Option<Rc<Pixels>>,
    /// In-flight image reads: the paste number and the focus generation when it was captured.
    pending: BTreeMap<u64, u64>,
    /// Counts focus losses and hides; a read captured before one is stale when it lands.
    focus: u64,
    /// Counts paste events, so an image that takes longer to read can't replace a newer paste's.
    pastes: u64,
    /// The last copy PhotoCraft made, for as long as it is newer than the system clipboard's
    /// image.
    copied: Option<Copied>,
    /// The page lost focus since the last paste, so the clipboard may hold something else now.
    stale: bool,
    /// Keys held down on the page (`KeyboardEvent.code`): a paste while none is held came from a
    /// menu, not from Ctrl+V.
    keys: BTreeSet<String>,
    /// How many input events the shell was holding when the newest paste arrived.
    held_len: usize,
    /// Where in that held input a menu paste's synthetic ⌘V belongs.
    press_at: usize,
    /// A paste from a menu is waiting for its image, which is to be pasted once read.
    press: bool,
}

struct Shown {
    /// The decoded pixels, or why there are none. The same pixels shown again are the same
    /// clipboard content, however the browser encoded them.
    pixels: Result<Rc<Pixels>, String>,
}

struct Copied {
    /// The image the system clipboard held under the copy, as far as a paste has shown it.
    under: Option<Rc<Pixels>>,
    /// The page lost focus since the copy, so another app may have copied something newer.
    left: bool,
    /// The paste counter when this copy was made: a copy made after a pending browser paste is
    /// newer than the image that paste is still reading.
    paste: u64,
}

impl WebClipboard {
    /// A paste event, carrying an image file (`image`) and text (`text`) or not. Returns the
    /// paste's number for [`WebClipboard::read`].
    pub fn paste(&self, image: bool, text: bool) -> u64 {
        let mut s = self.0.borrow_mut();
        s.pastes += 1;
        let number = s.pastes;
        // eframe turns a paste's text into a paste, and Ctrl+V's key press is one already:
        // only an image-only menu paste needs the shortcut the shell presses for it.
        s.press = image && !text && s.keys.is_empty();
        s.press_at = s.held_len;
        if image {
            let focus = s.focus;
            s.pending.insert(number, focus);
        } else {
            s.show(None, true);
        }
        number
    }

    /// A key went down (`down`) or up on the page.
    pub fn key(&self, code: &str, down: bool) {
        let keys = &mut self.0.borrow_mut().keys;
        if down {
            keys.insert(code.to_owned());
        } else if matches!(code, "MetaLeft" | "MetaRight") {
            // Browsers on macOS can omit keyup while Command is held.
            keys.clear();
        } else {
            keys.remove(code);
        }
    }

    /// Paste `number` is still the newest, so its image is worth reading.
    pub fn newest(&self, number: u64) -> bool {
        self.0.borrow().pastes == number
    }

    /// A paste event carrying an image in a type that can't be pasted here (`mime`, SVG say),
    /// and text (`text`) or not: the clipboard holds an image, but not one to paste.
    pub fn unsupported(&self, mime: &str, text: bool) {
        let mut s = self.0.borrow_mut();
        s.pastes += 1;
        s.press = !text && s.keys.is_empty();
        s.press_at = s.held_len;
        let why = i18n::fmt(i18n::t("{type} isn't supported"), &[("type", mime)]);
        s.show(Some(Shown { pixels: Err(unreadable(&why)) }), true);
    }

    /// The image file of paste `number` has been read: its bytes, or why they couldn't be.
    /// It is decoded only while no newer paste has come.
    pub fn read(&self, number: u64, file: Result<Vec<u8>, String>) {
        let (newest, focus) = {
            let mut s = self.0.borrow_mut();
            let focus = s.pending.remove(&number);
            (s.pastes == number, focus)
        };
        if newest {
            // Decoded with the state unborrowed: the page runs one thing at a time, so no frame
            // sees the paste as read before its image is shown.
            let shown = Shown::from_file(file);
            let mut s = self.0.borrow_mut();
            if s.pastes == number {
                let fresh = focus == Some(s.focus);
                s.show(Some(shown), fresh);
            }
        }
    }

    /// The newest paste whose image is still being read, if any. Superseded reads don't hold the
    /// page up.
    pub fn waiting(&self) -> Option<u64> {
        let s = self.0.borrow();
        s.pending.contains_key(&s.pastes).then_some(s.pastes)
    }

    /// The number of the newest paste event, also after its image has been read. A destination
    /// tracked for an older number belongs to a paste that a newer one has superseded.
    pub fn latest_paste(&self) -> u64 {
        self.0.borrow().pastes
    }

    /// A paste from a menu has read its image: returns, once, the held-input position at which
    /// its synthetic ⌘V belongs.
    pub fn take_press(&self) -> Option<usize> {
        let mut s = self.0.borrow_mut();
        if !s.press || s.pending.contains_key(&s.pastes) {
            return None;
        }
        s.press = false;
        Some(s.press_at)
    }

    /// The shell's held-input count. A menu paste remembers it at arrival so its synthetic ⌘V
    /// goes after the input that came before it, not at the start of the hold.
    pub fn set_held_len(&self, len: usize) {
        self.0.borrow_mut().held_len = len;
    }

    /// The hold limit expired before the newest image was read: don't press a menu paste for it
    /// later, after the user may have moved to another document.
    pub fn hold_timed_out(&self) {
        self.cancel_press();
    }

    /// The active document changed while this paste's image was read: don't press its menu paste.
    pub fn cancel_press(&self) {
        self.0.borrow_mut().press = false;
    }

    /// `Services::clipboard_copied`: PhotoCraft made a copy, which stays in the app, newer than
    /// the image on the system clipboard.
    pub fn copied(&self) {
        let mut s = self.0.borrow_mut();
        let under = s.known.clone();
        s.copied = Some(Copied { under, left: false, paste: s.pastes });
    }

    /// The app wrote text to the system clipboard, which therefore holds no image any more.
    /// Increments the paste counter so a read that is still in flight cannot show the old image.
    pub fn text_copied(&self) {
        let mut s = self.0.borrow_mut();
        s.pastes += 1;
        s.show(None, true);
        s.copied = None;
        s.press = false;
    }

    /// The page lost focus or was hidden: another app may copy before it is back, keys held now
    /// are let go elsewhere, and a paste read captured before this is stale when it lands.
    pub fn left(&self) {
        let mut s = self.0.borrow_mut();
        s.focus += 1;
        s.stale = true;
        s.press = false;
        s.keys.clear();
        if let Some(copied) = &mut s.copied {
            copied.left = true;
        }
    }

    /// `Services::clipboard_get_image`: the image the last paste showed on the system clipboard,
    /// unless PhotoCraft has copied since and its copy is still the newer one (`Ok(None)`, as
    /// for a paste without an image). `Err` says why there is nothing to paste: the newest paste's
    /// image is still being read, the last paste's image couldn't be read or decoded or isn't
    /// supported ("Couldn't read the pasted image: …"), or the page has lost focus since, so that
    /// image may be gone and only a paste event shows what is there now ("Press Ctrl+V …"). A copy
    /// made while the newest image is still being read is newer than that image and yields
    /// `Ok(None)` rather than the wait.
    pub fn image(&self) -> Result<Option<Pixels>, String> {
        let s = self.0.borrow();
        if s.pending.contains_key(&s.pastes) {
            if s.copied.as_ref().is_some_and(|copied| copied.paste == s.pastes) {
                return Ok(None);
            }
            return Err(i18n::t("The pasted image is still being read").to_owned());
        }
        match &s.shown {
            _ if s.copied.is_some() => Ok(None),
            Some(_) if s.stale => Err(i18n::t("Press Ctrl+V (⌘V on a Mac) to paste from the system clipboard").to_owned()),
            Some(shown) => shown.pixels.as_deref().cloned().map(Some).map_err(Clone::clone),
            None => Ok(None),
        }
    }

    /// The newest browser read is still pending and no copy made after that paste supersedes it:
    /// `image` returns the "still being read" error rather than an older image.
    pub fn image_pending(&self) -> bool {
        let s = self.0.borrow();
        s.pending.contains_key(&s.pastes) && !s.copied.as_ref().is_some_and(|copied| copied.paste == s.pastes)
    }
}

/// `services` with the browser's clipboard: `clipboard_get_image` reads what pastes showed,
/// `clipboard_copied` hears PhotoCraft's copies, and `clipboard_image_pending` says when a read
/// still running is why a paste cannot proceed. This build doesn't put images on the system
/// clipboard yet, so there is no `clipboard_set_image`.
pub fn wire(clipboard: &WebClipboard, services: Services) -> Services {
    let (pasted, copied, pending) = (clipboard.clone(), clipboard.clone(), clipboard.clone());
    Services {
        clipboard_get_image: Some(Box::new(move || pasted.image())),
        clipboard_copied: Some(Box::new(move || copied.copied())),
        clipboard_image_pending: Some(Box::new(move || pending.image_pending())),
        ..services
    }
}

impl State {
    /// A paste showed what the system clipboard holds now. `fresh` is false for a read captured
    /// before the page lost focus: that image can't mark the cache current or replace a copy made
    /// here. An unreadable image is no evidence that the clipboard's contents changed.
    fn show(&mut self, shown: Option<Shown>, fresh: bool) {
        let image = shown.as_ref().and_then(Shown::image);
        // A successfully decoded image is the latest thing known to be on the clipboard even if
        // the page lost focus while it was being read; a later copy can use it as its baseline.
        // A failed read leaves the last known image alone.
        if image.is_some() {
            self.known = image.clone();
            // A copy made since that paste lies over this very image, also when the page has lost
            // focus meanwhile: only another image is newer than the copy.
            if !fresh
                && let Some(copied) = &mut self.copied
                && copied.paste == self.pastes
            {
                copied.under = image.clone();
            }
        } else if fresh && shown.is_none() {
            self.known = None;
        }
        if fresh && !matches!(&shown, Some(Shown { pixels: Err(_) })) {
            let clear = if let Some(copied) = &mut self.copied {
                if !copied.left {
                    // Nothing else could copy since PhotoCraft did: this was already there.
                    copied.under = image;
                    false
                } else {
                    // Another app copied after PhotoCraft: its image is the newer one.
                    copied.under != image
                }
            } else {
                false
            };
            if clear {
                self.copied = None;
            }
        }
        self.shown = shown;
        self.stale = !fresh;
    }
}

impl Shown {
    fn from_file(file: Result<Vec<u8>, String>) -> Shown {
        let pixels = match file {
            Ok(bytes) => decode(&bytes).map(Rc::new),
            Err(error) => Err(unreadable(&error)),
        };
        Shown { pixels }
    }

    /// The image shown, to tell whether a later paste shows the same one.
    fn image(&self) -> Option<Rc<Pixels>> {
        self.pixels.as_ref().ok().cloned()
    }
}

/// An image file from the clipboard (PNG, JPEG, …) as RGBA8 pixels. The codecs' default
/// [`photocraft_codecs::Limits`] bound the width, height and pixel count before anything is
/// allocated, so a small file claiming a huge image is refused.
pub fn decode(bytes: &[u8]) -> Result<Pixels, String> {
    let image = photocraft_codecs::decode(bytes).map_err(|error| unreadable(&error.to_string()))?;
    Ok((image.width(), image.height(), image.to_rgba8()))
}

fn unreadable(error: &str) -> String {
    i18n::fmt(i18n::t("Couldn't read the pasted image: {error}"), &[("error", error)])
}

/// The largest clipboard file read: the most a decoded image may take ([`photocraft_codecs::Limits`],
/// 1 GiB on wasm32), as a larger file can't decode within it.
pub fn max_file_bytes() -> u64 {
    photocraft_codecs::Limits::default().max_alloc
}

/// Why a file of `bytes` isn't read, or `None` when it is.
pub fn too_large(bytes: u64) -> Option<String> {
    (bytes > max_file_bytes()).then(|| i18n::t("the file is too large").to_owned())
}

/// A clipboard file type that decodes to pixels. SVG is markup, so it isn't one.
pub fn is_raster(mime: &str) -> bool {
    mime.starts_with("image/") && mime != "image/svg+xml"
}

/// What a paste offers, from its items' kinds and types.
#[derive(Debug, PartialEq)]
pub enum Offer {
    /// The item to read: a raster image file, PNG first, the type browsers give a copied image.
    Image(usize),
    /// Only images of a type that can't be pasted here; the first one's type.
    Unsupported(String),
    /// No image file.
    Nothing,
}

/// The image a paste's items (`kind`, `type` each) offer.
pub fn offer<'a>(items: impl IntoIterator<Item = (&'a str, &'a str)>) -> Offer {
    let images: Vec<(usize, &str)> =
        items.into_iter().enumerate().filter(|(_, (kind, mime))| *kind == "file" && mime.starts_with("image/")).map(|(i, (_, mime))| (i, mime)).collect();
    let raster = images.iter().find(|(_, mime)| *mime == "image/png").or_else(|| images.iter().find(|(_, mime)| is_raster(mime)));
    match (raster, images.first()) {
        (Some(&(i, _)), _) => Offer::Image(i),
        (None, Some((_, mime))) => Offer::Unsupported((*mime).to_owned()),
        (None, None) => Offer::Nothing,
    }
}

/// How long input waits for a pasted image at most, in seconds. A read that never finishes
/// gives the page back its input then, and the queue holds at most this long's input.
pub const HOLD_SECONDS: f64 = 3.0;

/// Input held back while a pasted image is read: all of it except Copy and Cut, which must stay
/// inside the browser's active copy dispatch, so the Ctrl+V among it pastes the new image rather
/// than what the clipboard held before, into the document that was active when it was pressed.
/// When the read ends, only the input through that paste's trigger is handed over; input that came
/// after it waits one more frame, so the paste command runs before a later click or key does. Typing
/// and IME input wait too.
#[derive(Default)]
pub struct Held {
    events: Vec<egui::Event>,
    /// The paste whose image the current wait holds input for.
    waiting: Option<u64>,
    /// When the wait for that paste started (`RawInput::time`).
    since: Option<f64>,
    /// The paste whose hold limit expired: its input goes on until its read is done.
    gave_up: Option<u64>,
    /// The hold limit released this frame; the shell can cancel a menu paste waiting for it.
    timed_out: bool,
    /// The number of `events` from the front that are input through the current paste's trigger.
    /// Handing them over lets the paste command run before the input behind the trigger.
    trigger: Option<usize>,
    /// The wait ended and its trigger was released this frame. The shell keeps document opens back
    /// through this frame, so none can make another document active before the command runs.
    just_released: bool,
    /// The input behind the trigger is due at the start of the next raw-input frame.
    tail: bool,
}

impl Held {
    /// While `waiting` names the newest paste whose image is being read, takes this frame's
    /// `events`, except Copy and Cut, for up to [`HOLD_SECONDS`] from the first call for that paste.
    /// Once its read is done (or that time is up), hands the app the input through the paste's
    /// trigger and keeps the input behind it back for the next frame. A newer paste waits on its
    /// own. With `press`, a ⌘V press for a paste from a menu goes at that held-input position
    /// ([`WebClipboard::take_press`]). Returns whether the events are still held this frame.
    pub fn hold_or_release(&mut self, waiting: Option<u64>, press: Option<usize>, now: f64, events: &mut Vec<egui::Event>) -> bool {
        self.timed_out = false;
        self.just_released = false;
        if waiting != self.waiting {
            self.waiting = waiting;
            self.since = None;
            self.gave_up = None;
            if waiting.is_some() {
                // A newer paste starts its own trigger; the read that just ended keeps the one
                // this frame has to hand over.
                self.trigger = None;
            }
        }
        if let Some(number) = waiting
            && self.gave_up != Some(number)
        {
            let since = *self.since.get_or_insert(now);
            if now - since < HOLD_SECONDS {
                let first = self.events.len();
                let mut held = Vec::with_capacity(events.len());
                for event in std::mem::take(events) {
                    if matches!(&event, egui::Event::Copy | egui::Event::Cut) {
                        events.push(event);
                    } else {
                        held.push(event);
                    }
                }
                self.events.append(&mut held);
                if self.trigger.is_none()
                    && let Some(at) = self.events[first..].iter().rposition(paste_press)
                {
                    self.trigger = Some(first + at + 1);
                }
                return true;
            }
            self.gave_up = Some(number);
            self.timed_out = true;
        }
        self.since = None;
        if let Some(at) = press {
            let at = at.min(self.events.len());
            let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
            self.events.splice(at..at, [key(true), key(false)]);
            self.trigger = Some(at + 2);
        }
        if let Some(split) = self.trigger.take() {
            let split = split.min(self.events.len());
            let mut released: Vec<egui::Event> = self.events.drain(..split).collect();
            let mut tail = Vec::new();
            for event in std::mem::take(events) {
                if matches!(&event, egui::Event::Copy | egui::Event::Cut) {
                    released.push(event);
                } else {
                    tail.push(event);
                }
            }
            self.events.append(&mut tail);
            self.tail = !self.events.is_empty();
            self.just_released = true;
            *events = released;
            return false;
        }
        self.tail = false;
        if !self.events.is_empty() {
            let mut all = std::mem::take(&mut self.events);
            all.append(events);
            *events = all;
        }
        false
    }

    /// Hands the input that came after a released paste trigger back to the shell, before the new
    /// frame's events. The paste command from the trigger has had its frame by now.
    pub fn release_tail(&mut self, events: &mut Vec<egui::Event>) -> bool {
        if !self.tail {
            return false;
        }
        self.tail = false;
        let mut all = std::mem::take(&mut self.events);
        all.append(events);
        *events = all;
        true
    }

    /// The active document changed while the paste was held: drop the held input that would run
    /// the paste command, so the image cannot land in the document that became active instead.
    pub fn cancel_paste(&mut self) {
        if self.trigger.is_none() {
            return;
        }
        self.events.retain(|event| !paste_press(event));
        self.trigger = None;
    }

    /// Input is still held for a read that has not reached the hold limit.
    pub fn holding(&self) -> bool {
        self.waiting.is_some() && self.gave_up != self.waiting
    }

    /// The wait ended this frame and handed its paste trigger to the app: document opens stay back
    /// through this frame so the command finds the document that was active when the paste came in.
    pub fn just_released(&self) -> bool {
        self.just_released
    }

    /// The number of events currently waiting for the read.
    pub fn held_count(&self) -> usize {
        self.events.len()
    }

    /// How long until the hold limit, while the input is being held.
    pub fn remaining(&self, now: f64) -> Option<f64> {
        if self.gave_up.is_some() {
            return None;
        }
        self.since.map(|since| (since + HOLD_SECONDS - now).max(0.0))
    }

    /// The hold limit released the input this frame because its image was still being read.
    pub fn timed_out(&self) -> bool {
        self.timed_out
    }
}

/// A key press or paste event that asks the app to run a paste command.
fn paste_press(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Paste(_) | egui::Event::PasteImage(_))
        || matches!(
            event,
            egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command
        )
}

/// Browser document opens held back while a pasted image must not land in another document.
#[derive(Default)]
pub struct DeferredOpens {
    waiting: Vec<(String, Vec<u8>)>,
}

impl DeferredOpens {
    /// Takes the files queued to open out of `inbox`; they wait for the paste command to run.
    pub fn hold(&mut self, inbox: &std::sync::Mutex<Vec<(String, Vec<u8>)>>) {
        let mut queue = inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.waiting.append(&mut queue);
    }

    /// Queues the files held back before those that arrived since, so every file opens in the order
    /// it came.
    pub fn release(&mut self, inbox: &std::sync::Mutex<Vec<(String, Vec<u8>)>>) {
        if self.waiting.is_empty() {
            return;
        }
        let mut waiting = std::mem::take(&mut self.waiting);
        let mut queue = inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        waiting.append(&mut queue);
        *queue = waiting;
    }
}

/// Reads the image of every paste on the page into `clipboard`, and notes the keys held and when
/// the page loses focus or is hidden (another tab). `ctx` repaints once an image has been read.
#[cfg(target_arch = "wasm32")]
pub fn listen(clipboard: &WebClipboard, ctx: &egui::Context) {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else { return };
    let (pastes, ctx) = (clipboard.clone(), ctx.clone());
    let on_paste = Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(move |e: web_sys::ClipboardEvent| {
        // The file must be taken now: the event's data is gone once it has been handled.
        let Some(data) = e.clipboard_data() else { return };
        // What eframe forwards as a paste: the text, when there is some.
        let text = data.get_data("text").is_ok_and(|text| !text.is_empty());
        let items = data.items();
        let items: Vec<web_sys::DataTransferItem> = (0..items.length()).filter_map(|i| items.get(i)).collect();
        let kinds: Vec<(String, String)> = items.iter().map(|item| (item.kind(), item.type_())).collect();
        let file = match offer(kinds.iter().map(|(kind, mime)| (kind.as_str(), mime.as_str()))) {
            Offer::Image(i) => items.get(i).and_then(|item| item.get_as_file().ok().flatten()),
            Offer::Unsupported(mime) => {
                pastes.unsupported(&mime, text);
                // A frame for the menu paste's ⌘V, which says why nothing is pasted.
                ctx.request_repaint();
                return;
            }
            Offer::Nothing => None,
        };
        let number = pastes.paste(file.is_some(), text);
        let Some(file) = file else { return };
        let (clipboard, ctx) = (pastes.clone(), ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            clipboard.read(number, file_bytes(&file, &clipboard, number).await);
            ctx.request_repaint();
        });
    });
    // Capture on the window, so the paste is seen before eframe's own listener can consume it.
    if window.add_event_listener_with_callback_and_bool("paste", on_paste.as_ref().unchecked_ref(), true).is_ok() {
        on_paste.forget();
    }
    for (name, down) in [("keydown", true), ("keyup", false)] {
        let keys = clipboard.clone();
        let on_key = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |e: web_sys::KeyboardEvent| keys.key(&e.code(), down));
        // Captured on the window, so the key is seen before anything on the page can stop it.
        if window.add_event_listener_with_callback_and_bool(name, on_key.as_ref().unchecked_ref(), true).is_ok() {
            on_key.forget();
        }
    }
    let blurred = clipboard.clone();
    let on_blur = Closure::<dyn FnMut()>::new(move || blurred.left());
    if window.add_event_listener_with_callback("blur", on_blur.as_ref().unchecked_ref()).is_ok() {
        on_blur.forget();
    }
    // Switching to another browser tab hides the page without blurring the window.
    if let Some(document) = window.document() {
        let (hidden, page) = (clipboard.clone(), document.clone());
        let on_hide = Closure::<dyn FnMut()>::new(move || {
            if page.hidden() {
                hidden.left();
            }
        });
        if document.add_event_listener_with_callback("visibilitychange", on_hide.as_ref().unchecked_ref()).is_ok() {
            on_hide.forget();
        }
    }
}

/// The bytes of paste `number`'s `file`, copied into the app's memory only while that paste is
/// still the newest and the copy fits.
#[cfg(target_arch = "wasm32")]
async fn file_bytes(file: &web_sys::File, clipboard: &WebClipboard, number: u64) -> Result<Vec<u8>, String> {
    if let Some(error) = too_large(file.size() as u64) {
        return Err(error);
    }
    let buffer = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await.map_err(|e| format!("{e:?}"))?;
    if !clipboard.newest(number) {
        // A newer paste replaces this one's image: `read` drops it unread.
        return Ok(Vec::new());
    }
    let array = js_sys::Uint8Array::new(&buffer);
    let len = array.length() as usize;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| i18n::t("the file is too large").to_owned())?;
    bytes.resize(len, 0);
    array.copy_to(&mut bytes);
    Ok(bytes)
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
