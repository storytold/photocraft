//! #29999: the File menu shows Close, Close All, Close Others, Save, Save As, Save a Copy, Save All and Revert as one
//! block, as in the reference: a separator above Close and one below Revert, none inside, in today's order.

use serde_json::json;

use super::*;

/// The ids of the top-level `File` entries `ui.menu.list` returns; a separator is `"---"`.
pub(super) fn file_list(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<String> {
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let reply = match crate::control::handle(app, ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("ui.menu.list: expected an immediate reply"),
    };
    reply["result"]
        .as_array()
        .expect("ui.menu.list returns an array")
        .iter()
        .filter(|it| it["path"] == json!(["File"]))
        .map(|it| {
            let label = it["label"].as_str().unwrap_or_default();
            if label == "---" { "---".to_string() } else { it["id"].as_str().unwrap_or_default().to_string() }
        })
        .collect()
}

#[test]
fn close_and_save_form_one_block() {
    let ctx = egui::Context::default();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let list = file_list(&mut app, &ctx);
    let at = |id: &str| list.iter().position(|i| i == id).unwrap_or_else(|| panic!("{id} in the File menu"));
    let (close, revert) = (at("file.close"), at("file.revert"));
    let block: Vec<&str> = list[close..=revert].iter().map(String::as_str).collect();
    assert_eq!(
        block,
        ["file.close", "file.closeAll", "file.closeOthers", "file.save", "file.saveAs", "file.saveACopy", "file.saveAll", "file.revert"],
        "one block, no separator inside, in today's order"
    );
    assert_eq!(list[close - 1], "---", "a separator above Close");
    assert_eq!(list[revert + 1], "---", "a separator below Revert");
}
