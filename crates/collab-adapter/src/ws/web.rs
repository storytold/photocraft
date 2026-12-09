//! The browser's own WebSocket: `web-sys` callbacks into the frame loop.
//!
//! [`BrowserSocket`](super::browser::BrowserSocket) is the data plane, but something has to
//! create the browser socket, set its binary type and route its callbacks. This module is that
//! glue, in Rust so the app carries no JavaScript: [`WebSocketLink::connect`] opens a real
//! `WebSocket`, and every callback lands in a queue the frame loop drains with
//! [`WebSocketLink::poll_event`]. Feed the events to the replica exactly as the documented glue
//! says:
//!
//! ```text
//! let (link, mut socket) = ...;                 // `socket` is the open BrowserSocket
//! let mut session = BrowserSession::join_from(..., socket, ...)?;
//! loop {
//!     while let Some(event) = link.poll_event() {
//!         match event {
//!             WebSocketEvent::Opened => session.on_open(),
//!             WebSocketEvent::Message(bytes) => session.on_message(&bytes),
//!             WebSocketEvent::Closed { .. } | WebSocketEvent::Failed(_) => session.on_close(),
//!         }
//!     }
//!     while let Some(frame) = session.poll_outgoing() {
//!         link.send_frame(&frame)?;             // the frame loop handed it over
//!     }
//!     if let Some(step) = session.step()? { /* the document moved */ }
//!     // yield to the browser's event loop here
//! }
//! ```
//!
//! The token is never in the URL (ADR-0008): the socket carries the [`crate::wire`] envelope and
//! the first application frame names the session. `wss://` is the deployment's, not this type's:
//! the browser checks the certificate and this code only sees frames.
//!
//! A failure to construct the socket (a malformed URL, a blocked scheme) is a [`WireError`]; a
//! failure after it opened arrives as [`WebSocketEvent::Failed`] or a close event, so the replica
//! reports it as [`RefusalCode::Offline`](crate::seam::RefusalCode::Offline) instead of dropping
//! the request silently.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, Event, MessageEvent, WebSocket};

use super::browser::BrowserSocket;
use crate::wire::{MAX_WIRE_TEXT, WireError};

/// What the browser told the frame loop since the last poll.
#[derive(Clone, Debug, PartialEq)]
pub enum WebSocketEvent {
    /// `onopen` fired; the replica may send.
    Opened,
    /// One whole binary message (the wire envelope).
    Message(Vec<u8>),
    /// `onclose` fired. A clean close carries the browser's code; an abnormal one is `1006`.
    Closed { code: u16, clean: bool, reason: String },
    /// `onerror` fired; the browser gives no detail, and a close event follows.
    Failed(String),
}

/// An open browser WebSocket and the events its callbacks produced.
pub struct WebSocketLink {
    socket: WebSocket,
    events: Rc<RefCell<VecDeque<WebSocketEvent>>>,
    // The closures must outlive the socket's handlers; dropping them while `WebSocket` still
    // points at them would leave dangling callbacks.
    _on_open: Closure<dyn FnMut(Event)>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
    _on_error: Closure<dyn FnMut(Event)>,
}

impl WebSocketLink {
    /// Open `url` and return the link plus the [`BrowserSocket`] the replica should own.
    ///
    /// The socket is created in the `CONNECTING` state. Wait for [`WebSocketEvent::Opened`] before
    /// constructing the replica: the returned socket is marked open for that hand-over, and
    /// [`Self::send_frame`] still refuses a frame the browser is not ready to send.
    pub fn connect(url: &str) -> Result<(WebSocketLink, BrowserSocket), WireError> {
        let socket = WebSocket::new(url).map_err(|_| WireError::Protocol("the browser refused the WebSocket URL".to_owned()))?;
        socket.set_binary_type(BinaryType::Arraybuffer);
        let events = Rc::new(RefCell::new(VecDeque::new()));

        let on_open = {
            let events = Rc::clone(&events);
            Closure::wrap(Box::new(move |_event: Event| {
                events.borrow_mut().push_back(WebSocketEvent::Opened);
            }) as Box<dyn FnMut(Event)>)
        };
        let on_message = {
            let events = Rc::clone(&events);
            Closure::wrap(Box::new(move |event: MessageEvent| {
                let data = event.data();
                let bytes = if let Some(buffer) = data.dyn_ref::<js_sys::ArrayBuffer>() {
                    js_sys::Uint8Array::new(buffer).to_vec()
                } else if let Some(text) = data.as_string() {
                    text.into_bytes()
                } else {
                    return;
                };
                events.borrow_mut().push_back(WebSocketEvent::Message(bytes));
            }) as Box<dyn FnMut(MessageEvent)>)
        };
        let on_close = {
            let events = Rc::clone(&events);
            Closure::wrap(Box::new(move |event: CloseEvent| {
                events.borrow_mut().push_back(WebSocketEvent::Closed { code: event.code(), clean: event.was_clean(), reason: event.reason() });
            }) as Box<dyn FnMut(CloseEvent)>)
        };
        let on_error = {
            let events = Rc::clone(&events);
            Closure::wrap(Box::new(move |_event: Event| {
                events.borrow_mut().push_back(WebSocketEvent::Failed("the browser reported a WebSocket error".to_owned()));
            }) as Box<dyn FnMut(Event)>)
        };
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));

        // The caller waits for `WebSocketEvent::Opened` before constructing the replica, so the
        // socket it hands over is live; a send before the browser's own open still fails at
        // `send_frame`'s `ready_state` check and is reported, never dropped.
        let mut browser = BrowserSocket::new();
        browser.on_open();

        Ok((WebSocketLink { socket, events, _on_open: on_open, _on_message: on_message, _on_close: on_close, _on_error: on_error }, browser))
    }

    /// Take the next callback event, oldest first.
    pub fn poll_event(&self) -> Option<WebSocketEvent> {
        self.events.borrow_mut().pop_front()
    }

    /// Whether the browser reports the socket open right now.
    pub fn is_open(&self) -> bool {
        self.socket.ready_state() == WebSocket::OPEN
    }

    /// Send one frame the replica handed over.
    ///
    /// Refused before the browser's send when the frame is over the wire's limit or the socket is
    /// not open; the caller then reports `Offline`/`TooLarge` rather than pretending it crossed.
    pub fn send_frame(&self, bytes: &[u8]) -> Result<(), WireError> {
        if bytes.len() > MAX_WIRE_TEXT {
            return Err(WireError::TooLarge { len: bytes.len(), limit: MAX_WIRE_TEXT });
        }
        if !self.is_open() {
            return Err(WireError::Closed);
        }
        self.socket.send_with_u8_array(bytes).map_err(|_| WireError::Closed)
    }

    /// Close politely; the browser reports it back as a close event.
    pub fn close(&self) {
        let _ = self.socket.close();
    }
}

impl std::fmt::Debug for WebSocketLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSocketLink").field("open", &self.is_open()).field("queued", &self.events.borrow().len()).finish()
    }
}
