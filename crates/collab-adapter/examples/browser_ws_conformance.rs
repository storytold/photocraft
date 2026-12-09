//! The browser profile over a real WebSocket: two pages, one cabinet host.
//!
//! Natively this example is the two-profile conformance without a browser: a [`RelayHost`] serves
//! the room on a real TCP socket, and two [`BridgedLink`] profiles run the browser's frame loop
//! over two RFC 6455 connections. It is the same code path the web module feeds from `web-sys`
//! callbacks, so a failing socket or envelope shows here first.
//!
//! ```sh
//! cargo run -p photocraft-collab-adapter --example browser_ws_conformance
//! ```
//!
//! Built for `wasm32-unknown-unknown`, the module exports `run`, which connects the page to the
//! host named in its own query string (`?ws=ws://127.0.0.1:PORT/session&peer=alice`) and drives
//! the same replica from `web-sys` callbacks. Two pages against one `relay_host` are two browser
//! profiles: separate processes, separate sockets, one authoritative room.
//!
//! The scenario the two pages play:
//!
//! ```text
//! alice: join · paint red (10,10) · wait for bob's stroke · check both pixels · presence
//! bob:   join · wait for red · paint green (20,20) · check alice's pixel survived
//! ```
//!
//! Each page reports in its own document title (`PASS …`), and a page that cannot settle turns
//! its title into `FAIL …` instead of returning quietly.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let outcome = native::run();
    println!("{outcome}");
    if !outcome.starts_with("PASS") {
        std::process::exit(1);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::time::{Duration, Instant};

    use photocraft_collab_adapter::{Actor, BridgedLink, BrowserSession, ChangeSet, MockRelay, Refusal, RefusalCode, RelayHost, Role, diff};
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Document, Layer, LayerId};
    use photocraft_geom::{Rect, Size};

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

    pub fn run() -> String {
        let mut doc = Document::new("browser", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
        doc.layers.push(Layer::raster("Other", doc.pixel_format()));
        let relay = MockRelay::new(doc.clone());
        let host = match RelayHost::bind(relay.clone(), "127.0.0.1:0") {
            Ok(host) => host,
            Err(error) => return format!("FAIL the host did not bind: {error}"),
        };

        let mut alice = match profile(&host, "alice", &doc, Actor(1), Role::Owner) {
            Ok(profile) => profile,
            Err(error) => return format!("FAIL alice did not dial: {error}"),
        };
        let mut bob = match profile(&host, "bob", &doc, Actor(2), Role::Editor) {
            Ok(profile) => profile,
            Err(error) => return format!("FAIL bob did not dial: {error}"),
        };

        if let Err(error) = alice.join_and_paint(&mut bob, &relay) {
            return format!("FAIL {error}");
        }
        format!("PASS two browser profiles over one WebSocket room: head={}", relay.head())
    }

    struct Profile {
        session: BrowserSession,
        link: BridgedLink,
        layer: LayerId,
    }

    fn profile(host: &RelayHost, peer: &str, starting: &Document, actor: Actor, role: Role) -> Result<Profile, Refusal> {
        let (socket, link) = BridgedLink::open(&host.url(peer)).map_err(|error| Refusal::new(RefusalCode::Offline, error.to_string()))?;
        let session = BrowserSession::join_from(starting.clone(), peer, actor, role, 200, socket, 0)?;
        let layer = starting.layers[0].id;
        Ok(Profile { session, link, layer })
    }

    fn stroke(doc: &Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) -> ChangeSet {
        let mut after = doc.clone();
        let l = after.layer_mut(layer).expect("a layer");
        let surface = l.surface_mut().expect("a raster surface");
        let px = photocraft_raster::from_rgba(&surface.format(), rgba);
        surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
        diff(doc, &after).expect("the dab reads")
    }

    fn pixel(doc: &Document, layer: LayerId, x: i32, y: i32) -> [u8; 4] {
        let surface = doc.layer(layer).and_then(|layer| layer.surface()).expect("a raster surface");
        surface.rgba(x, y).map(|channel| (channel * 255.0).round() as u8)
    }

    fn settle(profile: &mut Profile, done: impl Fn(&mut BrowserSession) -> bool) -> Result<(), Refusal> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            while let Some(frame) = profile.session.poll_outgoing() {
                profile.link.send_frame(&frame).map_err(|error| Refusal::new(RefusalCode::Offline, error.to_string()))?;
            }
            match profile.session.step() {
                Ok(Some(_)) => continue,
                Ok(None) => {
                    if done(&mut profile.session) {
                        return Ok(());
                    }
                    if Instant::now() > deadline {
                        return Err(Refusal::new(RefusalCode::Offline, "the profile did not settle"));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(refusal) => return Err(refusal),
            }
        }
    }

    /// Wait until this replica is idle at or past `version`, syncing when it is behind.
    fn catch_up(profile: &mut Profile, version: u64) -> Result<(), Refusal> {
        settle(profile, |session| {
            if session.version() >= version && session.is_idle() {
                return true;
            }
            if session.version() < version && session.is_idle() {
                let _ = session.sync();
            }
            false
        })
    }

    impl Profile {
        fn join_and_paint(&mut self, bob: &mut Profile, relay: &MockRelay) -> Result<(), String> {
            settle(self, |session| session.is_idle()).map_err(|error| format!("alice join: {error}"))?;
            settle(bob, |session| session.is_idle()).map_err(|error| format!("bob join: {error}"))?;
            self.session.submit("paint.stroke", stroke(&self.session.doc, self.layer, 10, 10, RED)).map_err(|error| format!("alice submit: {error}"))?;
            settle(self, |session| session.is_idle()).map_err(|error| format!("alice stroke: {error}"))?;

            catch_up(bob, 1).map_err(|error| format!("bob reads red: {error}"))?;
            if pixel(&bob.session.doc, bob.layer, 10, 10) != [255, 0, 0, 255] {
                return Err("bob did not see alice's red pixel".to_owned());
            }
            bob.session.submit("paint.stroke", stroke(&bob.session.doc, bob.layer, 20, 20, GREEN)).map_err(|error| format!("bob submit: {error}"))?;
            settle(bob, |session| session.is_idle()).map_err(|error| format!("bob stroke: {error}"))?;

            catch_up(self, 2).map_err(|error| format!("alice reads green: {error}"))?;
            if pixel(&self.session.doc, self.layer, 10, 10) != [255, 0, 0, 255] {
                return Err("alice's red pixel was lost".to_owned());
            }
            if pixel(&self.session.doc, self.layer, 20, 20) != [0, 255, 0, 255] {
                return Err("alice did not see bob's green pixel".to_owned());
            }
            if relay.head() != 2 {
                return Err(format!("the relay sequenced {} operations, not two", relay.head()));
            }
            self.session.publish_presence(None).map_err(|error| format!("alice presence: {error}"))?;
            settle(self, |session| session.is_idle()).map_err(|error| format!("alice presence: {error}"))?;
            Ok(())
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    // The page calls `run`; a bare `main` keeps the example a binary.
}

#[cfg(target_arch = "wasm32")]
mod web {
    use photocraft_collab_adapter::{Actor, BrowserEvent, BrowserSession, ChangeSet, Refusal, RefusalCode, Role, WebSocketEvent, WebSocketLink, diff};
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Document, Layer, LayerId};
    use photocraft_geom::{Rect, Size};
    use wasm_bindgen::prelude::wasm_bindgen;
    use web_sys::{Document as JsDocument, Window};

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
    const MAX_ROUNDS: usize = 20_000;

    #[wasm_bindgen]
    pub fn run() {
        wasm_bindgen_futures::spawn_local(async move {
            let outcome = drive().await;
            report(outcome);
        });
    }

    struct Page {
        window: Window,
        document: JsDocument,
    }

    impl Page {
        fn new() -> Option<Page> {
            let window = web_sys::window()?;
            let document = window.document()?;
            Some(Page { window, document })
        }

        fn get(&self, key: &str) -> Option<String> {
            let search = self.window.location().search().ok()?;
            let query = search.strip_prefix('?')?;
            query.split('&').find_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                (name == key).then(|| value.to_owned())
            })
        }

        fn say(&self, text: &str) {
            if let Some(body) = self.document.body() {
                body.set_text_content(Some(text));
            }
            let _ = self.document.set_title(text);
        }
    }

    /// One frame loop iteration: callbacks to the replica, then its frames to the socket.
    fn pump(session: &mut BrowserSession, link: &WebSocketLink) -> Result<Vec<BrowserEvent>, Refusal> {
        let mut events = Vec::new();
        while let Some(event) = link.poll_event() {
            match event {
                WebSocketEvent::Opened => session.on_open(),
                WebSocketEvent::Message(bytes) => session.on_message(&bytes),
                WebSocketEvent::Closed { .. } | WebSocketEvent::Failed(_) => session.on_close(),
            }
        }
        while let Some(frame) = session.poll_outgoing() {
            link.send_frame(&frame).map_err(|error| Refusal::new(RefusalCode::Offline, error.to_string()))?;
        }
        if let Some(event) = session.step()? {
            events.push(event);
        }
        Ok(events)
    }

    async fn sleep(ms: i32) {
        let promise = js_sys::Promise::new(&mut |resolve, _reject| {
            if let Some(window) = web_sys::window() {
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
            }
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }

    fn base_document() -> Document {
        let mut doc = Document::new("browser", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
        doc.layers.push(Layer::raster("Other", doc.pixel_format()));
        doc
    }

    fn stroke(doc: &Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) -> ChangeSet {
        let mut after = doc.clone();
        let l = after.layer_mut(layer).expect("a layer");
        let surface = l.surface_mut().expect("a raster surface");
        let px = photocraft_raster::from_rgba(&surface.format(), rgba);
        surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
        diff(doc, &after).expect("the dab reads")
    }

    fn pixel(doc: &Document, layer: LayerId, x: i32, y: i32) -> [u8; 4] {
        let surface = doc.layer(layer).and_then(|layer| layer.surface()).expect("a raster surface");
        surface.rgba(x, y).map(|channel| (channel * 255.0).round() as u8)
    }

    async fn drive() -> String {
        let Some(page) = Page::new() else { return "FAIL no window".to_owned() };
        let (Some(base), Some(peer)) = (page.get("ws"), page.get("peer")) else {
            return "FAIL the page needs ?ws=ws://…/session&peer=…".to_owned();
        };
        let role = if peer == "alice" { Role::Owner } else { Role::Editor };
        let actor = Actor(if peer == "alice" { 1 } else { 2 });
        let url = format!("{base}?peer={peer}");
        let (link, socket) = match WebSocketLink::connect(&url) {
            Ok(pair) => pair,
            Err(error) => return format!("FAIL the browser refused the URL: {error}"),
        };

        // The socket opens asynchronously; the replica is built only after `onopen`.
        let mut opened = false;
        for _ in 0..MAX_ROUNDS {
            if let Some(WebSocketEvent::Opened) = link.poll_event() {
                opened = true;
                break;
            }
            sleep(2).await;
        }
        if !opened {
            return "FAIL the WebSocket never opened".to_owned();
        }
        let mut session = match BrowserSession::join_from(base_document(), &peer, actor, role, 200, socket, 0) {
            Ok(session) => session,
            Err(error) => return format!("FAIL the join did not queue: {error}"),
        };
        session.on_open();
        let layer = session.doc.layers[0].id;

        let mut joined = false;
        for _round in 0..MAX_ROUNDS {
            match pump(&mut session, &link) {
                Ok(events) => {
                    if events.iter().any(|event| matches!(event, BrowserEvent::Joined { .. })) {
                        joined = true;
                    }
                }
                Err(refusal) => return format!("FAIL the relay refused: {refusal}"),
            }
            if !joined || !session.is_idle() {
                sleep(1).await;
                continue;
            }
            if peer == "alice" {
                if session.version() < 2 && pixel(&session.doc, layer, 10, 10) == [0, 0, 0, 0] {
                    if let Err(error) = session.submit("paint.stroke", stroke(&session.doc, layer, 10, 10, RED)) {
                        return format!("FAIL the commit: {error}");
                    }
                    sleep(1).await;
                    continue;
                }
                if session.version() < 2 {
                    if let Err(error) = session.sync() {
                        return format!("FAIL the sync: {error}");
                    }
                    sleep(1).await;
                    continue;
                }
                let red = pixel(&session.doc, layer, 10, 10);
                let green = pixel(&session.doc, layer, 20, 20);
                if red != [255, 0, 0, 255] || green != [0, 255, 0, 255] {
                    return format!("FAIL alice sees red={red:?} green={green:?}");
                }
                link.close();
                return format!("PASS alice version={} both pixels crossed", session.version());
            }
            // Bob.
            if pixel(&session.doc, layer, 10, 10) != [255, 0, 0, 255] {
                if session.version() < 1 {
                    if let Err(error) = session.sync() {
                        return format!("FAIL the sync: {error}");
                    }
                    sleep(1).await;
                    continue;
                }
                return "FAIL bob did not see alice's red pixel".to_owned();
            }
            if pixel(&session.doc, layer, 20, 20) == [0, 0, 0, 0] {
                if let Err(error) = session.submit("paint.stroke", stroke(&session.doc, layer, 20, 20, GREEN)) {
                    return format!("FAIL the commit: {error}");
                }
                sleep(1).await;
                continue;
            }
            if session.version() >= 2 && pixel(&session.doc, layer, 20, 20) == [0, 255, 0, 255] {
                link.close();
                return format!("PASS bob version={} red survived and green landed", session.version());
            }
            sleep(1).await;
        }
        "FAIL the frame loop did not settle".to_owned()
    }

    fn report(outcome: String) {
        if let Some(page) = Page::new() {
            page.say(&outcome);
        }
    }
}
