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

    // Previewing changes nothing: the active layer is still the upper one, checked by id straight after a Lower preview.
    let upper = active_layer_id(&client).await;
    assert_ne!(upper, lower);
    preview(&client, json!({"target": "layer", "layer": lower})).await;
    assert_eq!(active_layer_id(&client).await, upper, "previewing another layer does not activate it");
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

/// References the target does not read are refused, not ignored.
#[tokio::test(flavor = "multi_thread")]
async fn a_reference_the_target_does_not_use_is_an_error() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 32, "height": 32, "background": "white"})).await;
    run(&client, "layer.new.layer", json!({"name": "Ink"})).await;
    run(&client, "channel.new", json!({"name": "Matte"})).await;
    run(&client, "select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).await;
    let refused = [
        json!({"target": "selection", "layer": "Nope"}),
        json!({"target": "selection", "channel": "Matte"}),
        json!({"target": "layer", "layer": "Ink", "channel": "Matte"}),
        json!({"target": "channel", "channel": "Matte", "layer": "Ink"}),
    ];
    for args in refused {
        let r = call(&client, "doc_render_preview", args.clone()).await;
        assert_eq!(r.is_error, Some(true), "{args}: {}", text(&r));
    }
    // The same targets with only the references they read still work.
    preview(&client, json!({"target": "selection"})).await;
    preview(&client, json!({"target": "layer", "layer": "Ink"})).await;
    client.cancel().await.unwrap();
}

/// A Multichannel document paints its channels over opaque paper; a layer previewed alone is still on transparency.
#[tokio::test(flavor = "multi_thread")]
async fn a_layer_of_a_multichannel_document_previews_without_the_channels_behind_it() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 32, "height": 32, "background": "transparent"})).await;
    run(&client, "layer.new.layer", json!({"name": "Empty"})).await;
    let on_transparency = preview(&client, json!({"target": "layer", "layer": "Empty"})).await;

    call(&client, "doc_new", json!({"width": 32, "height": 32, "background": "white"})).await;
    run(&client, "image.mode.multichannel", json!({})).await;
    let in_multichannel = preview(&client, json!({"target": "layer", "layer": "Background"})).await;
    assert_eq!(in_multichannel, on_transparency, "the emptied Background layer shows nothing, not the channels");
    client.cancel().await.unwrap();
}

/// Two channels with one name are not told apart by it: the name is refused, the position still works.
#[tokio::test(flavor = "multi_thread")]
async fn a_channel_name_two_channels_share_is_an_error_and_a_position_still_works() {
    let client = connect().await;
    call(&client, "doc_new", json!({"width": 32, "height": 32, "background": "white"})).await;
    run(&client, "layer.new.layer", json!({"name": "Ink"})).await;
    run(&client, "channel.new", json!({"name": "Matte"})).await;
    run(&client, "channel.new", json!({"name": "Matte"})).await;
    let r = call(&client, "doc_render_preview", json!({"target": "channel", "channel": "Matte"})).await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
    assert!(text(&r).contains("channel"), "{}", text(&r));
    assert_eq!(color_type(&preview(&client, json!({"target": "channel", "channel": 0})).await), 0);
    assert_eq!(color_type(&preview(&client, json!({"target": "channel", "channel": 1})).await), 0);
    client.cancel().await.unwrap();
}
