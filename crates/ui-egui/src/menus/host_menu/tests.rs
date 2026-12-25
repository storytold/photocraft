use craft::menu::{MenuBar, MenuRole};
use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlRequest, Reply};

/// A menu file as a launcher writes it (one line of UTF-8 JSON, non-ASCII characters unescaped): three items, and a
/// separator around each of its sections, so one stands before the first item, two stand in a row and one stands
/// after the last.
const HOST_FILE: &str = r#"{"title": "Pipeline", "items": [{"separator": true}, {"id": "open", "label": "Open…"}, {"id": "save", "label": "Save Version"}, {"separator": true}, {"separator": true}, {"id": "publish", "label": "Publish…"}, {"separator": true}]}"#;

/// [`HOST_FILE`] as `ui.menu.list` rows: the command id and the label. Of the file's separators only the one a menu
/// draws is a row, the one between two items.
const HOST_ROWS: [(&str, &str); 4] = [("host.menu.open", "Open…"), ("host.menu.save", "Save Version"), ("", "---"), ("host.menu.publish", "Publish…")];

fn parse(file: &Value) -> Result<HostMenu, HostMenuError> {
    HostMenu::parse(file.to_string().as_bytes())
}

fn item(id: &str, label: &str) -> Value {
    json!({"id": id, "label": label})
}

fn app_with(file: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.set_host_menu(HostMenu::parse(file.as_bytes()).expect("a host menu"));
    app
}

/// The whole reply of a control request.
fn reply(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _response) = ControlRequest::new(method, params);
    let Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("{method} replies immediately") };
    answer
}

/// The result of a control request that must succeed.
fn request(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let answer = reply(app, method, params);
    assert_eq!(answer["ok"], true, "{method}: {answer}");
    answer["result"].clone()
}

/// Chooses item `id` as automation clicks a menu row.
fn choose(app: &mut PhotocraftApp, id: &str) {
    request(app, "ui.menu.invoke", json!({"id": format!("{PREFIX}{id}")}));
}

/// The `(seq, id)` of each event in a `host.events` result, in its order.
fn events(result: &Value) -> Vec<(u64, String)> {
    let event = |event: &Value| (event["seq"].as_u64().expect("a seq"), event["id"].as_str().expect("an id").to_owned());
    result["events"].as_array().expect("an events list").iter().map(event).collect()
}

/// The ids of the events in a `host.events` result, in its order.
fn ids(result: &Value) -> Vec<String> {
    events(result).into_iter().map(|(_, id)| id).collect()
}

/// The host menu's rows in `ui.menu.list`, as `(id, label, enabled)`, separators included.
fn listed(app: &mut PhotocraftApp, title: &str) -> Vec<(String, String, bool)> {
    let rows = request(app, "ui.menu.list", json!({}));
    let text = |row: &Value, key: &str| row[key].as_str().expect("a string").to_owned();
    rows.as_array()
        .expect("a list of rows")
        .iter()
        .filter(|row| row["path"] == json!([title]))
        .map(|row| (text(row, "id"), text(row, "label"), row["enabled"] == true))
        .collect()
}

/// Where the menus titled `title`, Window and Help sit in `bar`.
fn places(bar: &MenuBar, title: &str) -> (usize, usize, usize) {
    let at =
        |found: Option<usize>, what: &str| found.unwrap_or_else(|| panic!("the bar has {what}: {:?}", bar.menus.iter().map(|m| &m.title).collect::<Vec<_>>()));
    let host = bar.menus.iter().position(|menu| menu.title == title);
    let role = |role| bar.menus.iter().position(|menu| menu.role == role);
    (at(host, title), at(role(MenuRole::Window), "Window"), at(role(MenuRole::Help), "Help"))
}

#[test]
fn each_broken_rule_is_refused_with_its_own_reason() {
    use HostMenuError as E;
    let one = || json!([item("a", "A")]);
    let items = |items: Value| json!({"title": "Host", "items": items});
    let cases = [
        (json!(["Host"]), E::NotAnObject),
        (json!({"items": one()}), E::NoTitle),
        // Nothing is left of a blank title once the spaces around it are gone.
        (json!({"title": "   ", "items": one()}), E::Title),
        (json!({"title": "Two\nLines", "items": one()}), E::Title),
        // One of PhotoCraft's own menus, however it is cased or padded, and the application menu.
        (json!({"title": " HELP ", "items": one()}), E::TitleTaken("HELP".into())),
        (json!({"title": crate::native_menu::APP_NAME.to_lowercase(), "items": one()}), E::TitleTaken(crate::native_menu::APP_NAME.to_lowercase())),
        (json!({"title": "Host"}), E::NoItems),
        (items(json!([])), E::ItemCount),
        (items(json!([{"separator": true}, {"separator": true}])), E::OnlySeparators),
        (items(json!(["a"])), E::ItemNotAnObject(0)),
        (items(json!([{"label": "A"}])), E::ItemNoId(0)),
        // Only `true` makes a separator.
        (items(json!([item("a", "A"), {"separator": false}])), E::ItemNoId(1)),
        (items(json!([item("a b", "A")])), E::ItemId(0)),
        (items(json!([{"id": "a"}])), E::ItemNoLabel(0)),
        (items(json!([item("a", "  ")])), E::ItemLabel(0)),
        // A row labelled `---` would be drawn as a separator.
        (items(json!([item("a", "---")])), E::ItemLabel(0)),
        // Items are numbered as the file lists them, separators counted.
        (items(json!([item("a", "A"), {"separator": true}, item("a", "Again")])), E::DuplicateId(2, "a".into())),
    ];
    for (file, expected) in cases {
        assert_eq!(parse(&file), Err(expected.clone()), "{file}");
        let message = expected.message();
        assert!(!message.is_empty() && !message.contains('{'), "every placeholder of the reason is filled in: {message}");
    }
}

/// The bar must not show two menus with one name: PhotoCraft's own titles are taken as the interface shows them now,
/// not only in English.
#[test]
fn a_title_a_photocraft_menu_shows_in_the_interface_language_is_refused() {
    let file = |title: &str| json!({"title": title, "items": [item("a", "A")]});
    assert!(parse(&file("Fenster")).is_ok(), "no menu of the English interface reads Fenster");
    let german = crate::i18n::fixture_lang("de", "\tWindow\tFenster\n");
    crate::i18n::with_language(german, || {
        assert_eq!(parse(&file("Fenster")), Err(HostMenuError::TitleTaken("Fenster".into())));
        assert_eq!(parse(&file(" fenster ")), Err(HostMenuError::TitleTaken("fenster".into())), "however it is cased or padded");
        // Rows are filed under the English title in every language.
        assert_eq!(parse(&file("Window")), Err(HostMenuError::TitleTaken("Window".into())));
    });
}

/// The file comes from another program: whatever it holds, reading it ends in a menu or a reason.
#[test]
fn a_cut_or_damaged_file_never_panics() {
    let file = HOST_FILE.as_bytes();
    assert!(HostMenu::parse(file).is_ok());
    for cut in 0..file.len() {
        let _ = HostMenu::parse(&file[..cut]);
    }
    for at in 0..file.len() {
        for junk in [0x00, 0xff, b'"', b'\\', b'{', b']', b','] {
            let mut damaged = file.to_vec();
            damaged[at] = junk;
            let _ = HostMenu::parse(&damaged);
        }
    }
}

#[test]
fn the_menu_sits_between_window_and_help_in_the_window_and_on_macos() {
    let mut app = app_with(HOST_FILE);
    let ctx = app.ctx().clone();
    let (host, window, help) = places(&crate::menus::model(&mut app, &ctx).bar, "Pipeline");
    assert_eq!((host, help), (window + 1, window + 2), "in-window bar");
    let (host, window, help) = places(&crate::menus::native_menu::laid_out(&mut app, &ctx).bar, "Pipeline");
    assert_eq!((host, help), (window + 1, window + 2), "macOS bar");

    let rows = listed(&mut app, "Pipeline");
    let expected: Vec<(String, String, bool)> = HOST_ROWS.iter().map(|(id, label)| ((*id).to_owned(), (*label).to_owned(), true)).collect();
    assert_eq!(rows, expected, "only the rows the menu draws, in the file's order, each available");
}

#[test]
fn a_menu_set_after_the_menus_were_built_shows_up() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let shown = |app: &mut PhotocraftApp| crate::menus::model(app, &ctx).bar.menus.iter().filter(|menu| menu.title == "Pipeline").count();
    assert!(listed(&mut app, "Pipeline").is_empty());
    assert_eq!(shown(&mut app), 0);
    let before = crate::menus::holdings(&app);
    app.set_host_menu(HostMenu::parse(HOST_FILE.as_bytes()).expect("a host menu"));
    assert_eq!(listed(&mut app, "Pipeline").len(), HOST_ROWS.len());
    assert_eq!(shown(&mut app), 1);
    assert_ne!(crate::menus::holdings(&app), before, "the title bar draws its menus again");
}

/// The host's words are not PhotoCraft's: a title or label that reads like text PhotoCraft translates is still shown
/// as the host wrote it.
#[test]
fn host_text_is_never_translated() {
    let german = crate::i18n::fixture_lang("de", "\tWindow\tFenster\n\tPipeline\tLeitung\n\tOpen…\tÖffnen…\n\tPublish…\tVeröffentlichen…\n");
    for word in ["Pipeline", "Open…", "Publish…"] {
        assert_ne!(crate::i18n::tr(german, word), word, "the fixture translates the host's words");
    }
    let _language = crate::i18n::language_scope(german);
    let mut app = app_with(HOST_FILE);
    let ctx = app.ctx().clone();
    let labels: Vec<String> = listed(&mut app, "Pipeline").into_iter().map(|(_, label, _)| label).collect();
    assert_eq!(labels, HOST_ROWS.map(|(_, label)| label));
    let bar = &crate::menus::model(&mut app, &ctx).bar;
    let (host, window, _) = places(bar, "Pipeline");
    assert_ne!(bar.menus[window].title, "Window", "PhotoCraft's own titles are translated beside it");
    let labels: Vec<&str> =
        bar.menus[host].children.iter().filter_map(|node| if let craft::menu::Node::Item(item) = node { Some(item.label.as_str()) } else { None }).collect();
    assert_eq!(labels, ["Open…", "Save Version", "Publish…"]);
}

/// A click in the menu bar, or in the macOS menu, is a command the runtime fired from a menu: that path queues the
/// choice, tells the person it was taken, and touches nothing of the document.
#[test]
fn a_menu_click_queues_the_choice_says_so_and_leaves_the_document_alone() {
    let mut app = app_with(HOST_FILE);
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 32, "height": 32})).expect("a document");
    let document = |app: &PhotocraftApp| {
        let state = app.session.active().expect("a document");
        (state.revision, state.is_dirty(), state.history.past_len())
    };
    let before = document(&app);
    let _ = craft::ui::runtime::frame::take_output(&ctx);

    let click = Fired::new(CommandRef::new("host.menu.publish"), FireSource::Menu, FirePhase::Press, 0.0);
    crate::shortcut_dispatch::run_fired(&mut app, &ctx, &[click]);

    assert_eq!(document(&app), before, "the click is not an edit");
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("Publish…") && app.ui.status.contains("Pipeline"), "the status line names the item and its menu: {}", app.ui.status);
    let said = craft::ui::runtime::frame::take_output(&ctx).announcements;
    assert!(said.contains(&app.ui.status), "the live region says what the status line shows: {said:?}");
    assert_eq!(ids(&request(&mut app, "host.events", json!({}))), ["publish"]);
    assert_eq!(document(&app), before, "collecting it is not an edit either");
}

/// The reply to `host.events` can be lost on its way (a client's deadline, a dropped connection). A client that names
/// the last event it handled gets the later ones again, and only what it named is dropped.
#[test]
fn a_lost_reply_is_asked_for_again_and_only_acknowledged_choices_are_dropped() {
    let mut app = app_with(HOST_FILE);
    for id in ["open", "save", "publish"] {
        choose(&mut app, id);
    }
    let first = request(&mut app, "host.events", json!({"after": 0}));
    let queued = events(&first);
    assert_eq!(ids(&first), ["open", "save", "publish"], "oldest first");
    assert!(queued.windows(2).all(|pair| pair[0].0 < pair[1].0) && queued[0].0 > 0, "numbered in rising order: {queued:?}");
    assert_eq!(first["last"], queued[2].0, "the newest number issued");
    assert_eq!(first["events"][0]["label"], "Open…");

    // That reply never arrived: the same question gets the same answer.
    assert_eq!(request(&mut app, "host.events", json!({"after": 0})), first);

    // The client handled the first two: they are gone for good, the third is still there.
    let handled = queued[1].0;
    assert_eq!(ids(&request(&mut app, "host.events", json!({"after": handled}))), ["publish"]);
    assert_eq!(ids(&request(&mut app, "host.events", json!({"after": 0}))), ["publish"], "an older number brings nothing back");

    // A later choice joins the ones not acknowledged yet, under a number of its own.
    choose(&mut app, "open");
    let later = request(&mut app, "host.events", json!({"after": handled}));
    assert_eq!(ids(&later), ["publish", "open"]);
    assert!(events(&later)[1].0 > queued[2].0, "{later}");

    // A client that passes nothing takes everything, and the queue is empty after it.
    assert_eq!(ids(&request(&mut app, "host.events", json!({}))), ["publish", "open"]);
    let empty = request(&mut app, "host.events", json!({"after": handled}));
    assert!(ids(&empty).is_empty(), "{empty}");
    assert_eq!(empty["last"], later["last"], "the numbers go on from the last one issued");
}

/// A number PhotoCraft never issued in this run, or no number at all, must not cost the host its choices.
#[test]
fn an_after_that_is_no_number_of_this_run_drops_nothing() {
    let mut app = app_with(HOST_FILE);
    choose(&mut app, "open");
    choose(&mut app, "save");
    let last = request(&mut app, "host.events", json!({"after": 0}))["last"].as_u64().expect("a number");

    // Kept by a client from an earlier run of PhotoCraft, whose numbers went further.
    for _ in 0..2 {
        assert_eq!(ids(&request(&mut app, "host.events", json!({"after": last + 100}))), ["open", "save"]);
    }
    // The number of the first choice sent as text is not the `seq` of an event: read as 1 it would drop that choice.
    let answer = reply(&mut app, "host.events", json!({"after": "1"}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["errorCode"], "invalid_parameters", "{answer}");
    assert_eq!(ids(&request(&mut app, "host.events", json!({"after": 0}))), ["open", "save"], "the refused call dropped nothing");
}

#[test]
fn a_click_on_no_item_is_an_error_and_queues_nothing() {
    let mut app = app_with(HOST_FILE);
    // An item's id in another case is the id of no item: ids are compared as written.
    let answer = reply(&mut app, "ui.menu.invoke", json!({"id": "host.menu.Open"}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["errorCode"], "unknown_command", "{answer}");
    assert!(ids(&request(&mut app, "host.events", json!({}))).is_empty());

    // Without a host menu the method still answers, so a host can ask; a click finds no row.
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    let answer = reply(&mut app, "ui.menu.invoke", json!({"id": "host.menu.open"}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["errorCode"], "unknown_command", "{answer}");
    assert!(ids(&request(&mut app, "host.events", json!({}))).is_empty());
}

#[test]
fn behind_a_modal_dialog_the_rows_are_greyed_and_clicks_refused_but_the_host_can_still_ask() {
    let mut app = app_with(HOST_FILE);
    choose(&mut app, "open");
    request(&mut app, "ui.menu.invoke", json!({"id": "file.new"}));
    assert!(app.dialog_open(), "New Document is a modal dialog");

    let rows = listed(&mut app, "Pipeline");
    assert_eq!(rows.len(), HOST_ROWS.len());
    assert!(rows.iter().all(|(id, _, enabled)| id.is_empty() || !enabled), "every item is greyed: {rows:?}");
    let answer = reply(&mut app, "ui.menu.invoke", json!({"id": "host.menu.publish"}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["errorCode"], "command_disabled", "{answer}");
    assert_eq!(ids(&request(&mut app, "host.events", json!({}))), ["open"], "the choice from before the dialog is handed over, the refused one was not queued");
}
