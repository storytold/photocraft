use craft::keymap::Chord;
use craft::menu::Node;
use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::shortcut_dispatch::tests::app_harness;

#[test]
fn search_leads_the_edit_text_group_and_reports_its_menu_label_and_shortcut() {
    // Run the app so the menu reads the active keymap.
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()));
    let bar = crate::menus::fresh_bar(h.state());
    let edit = bar.menus.iter().find(|menu| menu.title == "Edit").unwrap();
    let search = edit
        .children
        .windows(5)
        .find_map(|group| match group {
            [Node::Separator, Node::Item(search), Node::Item(spelling), Node::Item(replace), Node::Separator]
                if search.command.id == "edit.search" && spelling.command.id == "edit.checkSpelling" && replace.command.id == "edit.findAndReplaceText" =>
            {
                Some(search)
            }
            _ => None,
        })
        .expect("Search, Check Spelling and Find and Replace Text form one Edit menu group");
    assert_eq!(search.label, "Search");
    let shortcut = search.shortcut.as_ref().expect("Search has a default shortcut");
    assert_eq!(shortcut, &Chord::parse("Cmd+F").unwrap());

    let ctx = h.state().ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.menu.list replies immediately") };
    let rows = reply["result"].as_array().unwrap();
    let listed = rows.iter().find(|row| row["id"] == "edit.search" && row["path"] == json!(["Edit"])).unwrap();
    assert_eq!(listed["label"], search.label);
    assert_eq!(listed["shortcut"], shortcut.to_string());
}
