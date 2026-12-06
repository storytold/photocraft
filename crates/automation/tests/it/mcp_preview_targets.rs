//! `doc_render_preview` with a `target`: one layer, a layer's mask, a channel or the selection
//! on its own (#18598), in headless mode.
use base64::Engine as _;
use photocraft_automation::PhotocraftMcp;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};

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

async fn run(client: &RunningService<RoleClient, Client>, id: &str, params: Value) -> Value {
    let r = call(client, "command_run", json!({"id": id, "params": params})).await;
    assert_ne!(r.is_error, Some(true), "{id}: {}", text(&r));
    serde_json::from_str(&text(&r)).unwrap_or(Value::Null)
}

/// The PNG a preview call returns.
async fn preview(client: &RunningService<RoleClient, Client>, args: Value) -> Vec<u8> {
    let r = call(client, "doc_render_preview", args).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let img = r.content.iter().find_map(|c| c.as_image()).expect("image content");
    base64::engine::general_purpose::STANDARD.decode(&img.data).unwrap()
}

/// The PNG header's colour type: 0 is grayscale, 6 is RGBA.
fn color_type(png: &[u8]) -> u8 {
    png[25]
}

async fn active_layer_id(client: &RunningService<RoleClient, Client>) -> u64 {
    let doc: Value = serde_json::from_str(&text(&call(client, "doc_inspect", json!({})).await)).unwrap();
    doc["activeLayer"].as_u64().or_else(|| doc["layers"][0]["id"].as_u64()).expect("a layer id")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_layer_previews_alone_and_differs_from_the_composite_that_covers_it() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 64, "height": 48, "background": "transparent"})).await;
    run(&client, "layer.new.layer", json!({"name": "Lower"})).await;
    run(&client, "edit.fill", json!({"color": "#ff0000"})).await;
    let lower = active_layer_id(&client).await;
    run(&client, "layer.new.layer", json!({"name": "Upper"})).await;
    run(&client, "edit.fill", json!({"color": "#0000ff"})).await;

    let composite = preview(&client, json!({})).await;
    let by_id = preview(&client, json!({"target": "layer", "layer": lower})).await;
    let by_name = preview(&client, json!({"target": "layer", "layer": "Lower"})).await;
    assert_ne!(by_id, composite, "the upper layer covers the lower one in the composite");
    assert_eq!(by_id, by_name, "a layer is found by id or by name");
    assert_eq!(color_type(&by_id), 6);
    assert_ne!(preview(&client, json!({"target": "layer", "layer": "Upper"})).await, by_id);

    // Previewing changes nothing: the active layer is still the upper one.
    let r = call(&client, "doc_inspect", json!({})).await;
    assert!(text(&r).contains("Upper"), "{}", text(&r));
    assert_eq!(preview(&client, json!({})).await, composite, "the composite is unchanged");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mask_previews_as_grayscale_and_changes_after_painting_on_it() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 64, "height": 48, "background": "white"})).await;
    run(&client, "layer.new.layer", json!({"name": "Ink"})).await;
    run(&client, "layer.layerMask.revealAll", json!({})).await;

    let before = preview(&client, json!({"target": "mask", "layer": "Ink"})).await;
    assert_eq!(color_type(&before), 0, "masks render as grayscale");
    run(&client, "select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 48})).await;
    let selection = preview(&client, json!({"target": "selection"})).await;
    assert_eq!(color_type(&selection), 0);
    // Previewing the selection leaves it in place for the next command.
    run(&client, "layer.layerMask.hideSelection", json!({})).await;
    let after = preview(&client, json!({"target": "mask", "layer": "Ink"})).await;
    assert_ne!(before, after, "the mask preview shows the edit");

    // Hiding through the selection used it up: nothing is selected now.
    let r = call(&client, "doc_render_preview", json!({"target": "selection"})).await;
    assert_eq!(r.is_error, Some(true), "no selection is an error, not an empty image");
    assert!(text(&r).contains("no selection"), "{}", text(&r));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn channels_render_and_bad_targets_are_errors() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 32, "height": 32, "background": "white"})).await;
    run(&client, "layer.new.layer", json!({"name": "Ink"})).await;
    run(&client, "channel.new", json!({"name": "Matte"})).await;
    let by_name = preview(&client, json!({"target": "channel", "channel": "Matte"})).await;
    assert_eq!(color_type(&by_name), 0);

    let failures = [
        json!({"target": "layer"}),
        json!({"target": "mask", "layer": "Ink"}),
        json!({"target": "layer", "layer": "Nope"}),
        json!({"target": "channel", "channel": "Nope"}),
        json!({"target": "sparkle"}),
        json!({"layer": "Ink"}),
    ];
    for args in failures {
        let r = call(&client, "doc_render_preview", args.clone()).await;
        assert_eq!(r.is_error, Some(true), "{args}: {}", text(&r));
    }
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn references_must_match_the_target_and_composite_is_still_a_target_with_rect() {
    let client = connect().await;
    let made = call(&client, "doc_new", json!({"width": 16, "height": 16})).await;
    assert_ne!(made.is_error, Some(true), "{}", text(&made));
    let cases = [
        (json!({"target": "composite", "layer": "x"}), "`layer` needs a `target` of layer or mask"),
        (json!({"target": "selection", "layer": "x"}), "`layer` needs a `target` of layer or mask"),
        (json!({"target": "layer", "layer": "x", "channel": "x"}), "`channel` needs a `target` of channel"),
        (json!({"target": "composite", "rect": {"x": 0, "y": 0, "width": 4, "height": 4}}), "can't be combined with `target`"),
    ];
    for (args, expected) in cases {
        let r = call(&client, "doc_render_preview", args.clone()).await;
        assert_eq!(r.is_error, Some(true), "{args}: {}", text(&r));
        assert!(text(&r).contains(expected), "{args}: {}", text(&r));
    }
    // A composite target on its own still previews headlessly.
    assert!(preview(&client, json!({"target": "composite"})).await.starts_with(b"\x89PNG"));
}
