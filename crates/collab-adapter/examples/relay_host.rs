//! A cabinet host for the browser conformance pages: the relay behind a real WebSocket.
//!
//! ```sh
//! cargo run -p photocraft-collab-adapter --example relay_host
//! ```
//!
//! Prints `listening ws://ADDR/session` once the listener is bound, then answers stdin:
//!
//! * `verify` — prints `head=N red=RGBA green=RGBA` from the authoritative document;
//! * `stop` — shuts the host down.
//!
//! The pages dial `ws://ADDR/session?peer=alice` (and `…?peer=bob`) with
//! `examples/browser_ws_conformance.rs` built for wasm32. The document is the one those pages
//! open: two raster layers on a 600×600 RGB u8 canvas.

use std::io::{BufRead, Write};

use photocraft_collab_adapter::{MockRelay, RelayHost};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::Size;

fn base() -> Document {
    let mut doc = Document::new("browser", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
    doc.layers.push(Layer::raster("Other", doc.pixel_format()));
    doc
}

fn pixel(doc: &Document, x: i32, y: i32) -> [u8; 4] {
    let layer = doc.layers.first().expect("the base document has a layer");
    let surface = layer.surface().expect("a raster surface");
    surface.rgba(x, y).map(|channel| (channel * 255.0).round() as u8)
}

fn main() {
    let relay = MockRelay::new(base());
    let host = match RelayHost::bind(relay.clone(), "127.0.0.1:0") {
        Ok(host) => host,
        Err(error) => {
            eprintln!("the host did not bind: {error}");
            std::process::exit(1);
        }
    };
    println!("listening ws://{}/session", host.addr());
    let _ = std::io::stdout().flush();

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.trim() {
            "verify" => {
                let doc = relay.document().expect("the relay holds a document");
                let red = pixel(&doc, 10, 10);
                let green = pixel(&doc, 20, 20);
                println!("head={} red={red:?} green={green:?}", relay.head());
                let _ = std::io::stdout().flush();
            }
            "stop" => break,
            other if !other.is_empty() => eprintln!("unknown command {other:?}"),
            _ => {}
        }
    }
    // `host` drops here and stops its accept thread.
}
