//! `rect` on `doc.render` and `doc_render_preview`: a preview of one region of a document that is
//! over the whole-document source budget (#2582).
use base64::Engine as _;
use photocraft_automation::{Headless, PhotocraftMcp};
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};

/// Over `MAX_RENDER_SOURCE_PIXELS` (64 Mi) as a whole, though each region used here is small.
const BIG: u32 = 9000;

fn png_of(reply: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(reply["base64"].as_str().expect("base64 reply")).unwrap()
}

fn pixels(png: &[u8]) -> ((u32, u32), Vec<u8>) {
    let image = photocraft_codecs::decode(png).unwrap();
    (image.dimensions(), image.to_rgba8().to_vec())
}

/// A document of `BIG`x`BIG` pixels, white, with a red square at 4000,4000 (100x100).
fn big_document() -> Headless {
    let mut h = Headless::new();
    h.handle("doc.new", json!({"width": BIG, "height": BIG, "background": "white"})).unwrap();
    h.handle("engine.execute", json!({"command": "layer.new.layer"})).unwrap();
    h.handle("engine.execute", json!({"command": "select.rect", "params": {"x": 4000, "y": 4000, "width": 100, "height": 100}})).unwrap();
    h.handle("engine.execute", json!({"command": "edit.fill", "params": {"color": "#ff0000"}})).unwrap();
    h
}

#[test]
fn a_region_of_a_document_over_the_source_budget_previews_while_the_whole_still_refuses() {
    let mut h = big_document();
    let whole = h.handle("doc.render", json!({"maxSide": 512})).unwrap_err().to_string();
    assert!(whole.contains("exceeds"), "without `rect` the limit is unchanged: {whole}");

    let on_square = h.handle("doc.render", json!({"maxSide": 0, "rect": {"x": 4000, "y": 4000, "width": 100, "height": 100}})).unwrap();
    let away = h.handle("doc.render", json!({"maxSide": 0, "rect": {"x": 100, "y": 100, "width": 100, "height": 100}})).unwrap();
    let (size, square) = pixels(&png_of(&on_square));
    assert_eq!(size, (100, 100), "the region at its own size");
    let (_, white) = pixels(&png_of(&away));
    assert_ne!(square, white, "the region shows the square, the other does not");
    let centre = (50 * 100 + 50) * 4;
    assert!(square[centre] > square[centre + 1] + 100, "red where the square is: {:?}", &square[centre..centre + 4]);
    assert!(white[centre] == white[centre + 1], "plain white away from it: {:?}", &white[centre..centre + 4]);
}

#[test]
fn max_side_scales_the_region_not_the_document() {
    let mut h = big_document();
    let reply = h.handle("doc.render", json!({"maxSide": 100, "rect": {"x": 3000, "y": 3000, "width": 2000, "height": 1000}})).unwrap();
    assert_eq!(pixels(&png_of(&reply)).0, (100, 50));
}

#[test]
fn a_region_is_what_the_whole_preview_shows_of_that_part() {
    let mut h = Headless::new();
    h.handle("doc.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    h.handle("engine.execute", json!({"command": "layer.new.layer"})).unwrap();
    h.handle("engine.execute", json!({"command": "select.rect", "params": {"x": 20, "y": 12, "width": 16, "height": 16}})).unwrap();
    h.handle("engine.execute", json!({"command": "edit.fill", "params": {"color": "#2060c0"}})).unwrap();
    let (_, full) = pixels(&png_of(&h.handle("doc.render", json!({"maxSide": 0})).unwrap()));
    let (size, part) = pixels(&png_of(&h.handle("doc.render", json!({"maxSide": 0, "rect": {"x": 16, "y": 8, "width": 24, "height": 24}})).unwrap()));
    assert_eq!(size, (24, 24));
    for y in 0..24usize {
        let (a, b) = ((y * 24) * 4, ((y + 8) * 64 + 16) * 4);
        assert_eq!(part[a..a + 24 * 4], full[b..b + 24 * 4], "row {y} of the region is that part of the whole preview");
    }
}

#[test]
fn a_region_over_the_source_budget_a_bad_region_and_a_bad_shape_are_errors() {
    let mut h = big_document();
    let too_big = h.handle("doc.render", json!({"maxSide": 64, "rect": {"x": 0, "y": 0, "width": BIG, "height": BIG}})).unwrap_err().to_string();
    assert!(too_big.contains("exceeds"), "the budget is checked against the region's area: {too_big}");
    for (rect, what) in [
        (json!({"x": 0, "y": 0, "width": 0, "height": 10}), "at least 1"),
        (json!({"x": BIG - 5, "y": 0, "width": 10, "height": 10}), "does not fit"),
        (json!({"x": u32::MAX, "y": 0, "width": u32::MAX, "height": 1}), "does not fit"),
        (json!({"x": -1, "y": 0, "width": 10, "height": 10}), "rect"),
        (json!({"x": 0, "y": 0, "width": 10}), "rect"),
        (json!({"x": 0, "y": 0, "width": 10, "height": 10, "depth": 1}), "rect"),
        (json!("0,0,10,10"), "rect"),
    ] {
        let e = h.handle("doc.render", json!({"maxSide": 64, "rect": rect.clone()})).unwrap_err().to_string();
        assert!(e.contains(what), "{rect}: {e}");
    }
    let side = h.handle("doc.render", json!({"maxSide": 4096, "rect": {"x": 0, "y": 0, "width": 10, "height": 10}})).unwrap_err().to_string();
    assert!(side.contains("preview side exceeds"), "the side ceiling still applies: {side}");
    assert!(h.handle("doc.render", json!({"maxSide": 64, "rect": null})).is_err(), "a null rect is the whole document, which is still too big");
}

#[derive(Clone, Default)]
struct Client;
impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

async fn connect() -> RunningService<RoleClient, Client> {
    let (s, c) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = PhotocraftMcp::headless().serve(s).await {
            let _ = running.waiting().await;
        }
    });
    Client.serve(c).await.expect("client init")
}

async fn call(client: &RunningService<RoleClient, Client>, name: &str, args: Value) -> CallToolResult {
    let mut p = CallToolRequestParams::new(name.to_owned());
    if let Value::Object(m) = args {
        p = p.with_arguments(m);
    }
    client.call_tool(p).await.expect("call_tool transport")
}

fn text(r: &CallToolResult) -> String {
    r.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn mcp_previews_a_region_of_a_large_document_and_keeps_the_whole_refused() {
    let client = connect().await;
    let made = call(&client, "doc_new", json!({"width": BIG, "height": BIG})).await;
    assert_ne!(made.is_error, Some(true), "{}", text(&made));

    let whole = call(&client, "doc_render_preview", json!({"max_side": 256})).await;
    assert_eq!(whole.is_error, Some(true));
    assert!(text(&whole).contains("exceeds"), "{}", text(&whole));

    for tool in ["doc_render_preview", "render_preview"] {
        let region = call(&client, tool, json!({"max_side": 256, "rect": {"x": 10, "y": 20, "width": 512, "height": 256}})).await;
        assert_ne!(region.is_error, Some(true), "{tool}: {}", text(&region));
        let img = region.content.iter().find_map(|c| c.as_image()).expect("image content");
        let png = base64::engine::general_purpose::STANDARD.decode(&img.data).unwrap();
        assert_eq!(photocraft_codecs::decode(&png).unwrap().dimensions(), (256, 128), "{tool}");
    }

    let both = call(&client, "doc_render_preview", json!({"target": "selection", "rect": {"x": 0, "y": 0, "width": 8, "height": 8}})).await;
    assert_eq!(both.is_error, Some(true));
    assert!(text(&both).contains("can't be combined with `target`"), "{}", text(&both));

    let outside = call(&client, "doc_render_preview", json!({"rect": {"x": BIG, "y": 0, "width": 8, "height": 8}})).await;
    assert_eq!(outside.is_error, Some(true));
    assert!(text(&outside).contains("does not fit"), "{}", text(&outside));
}
