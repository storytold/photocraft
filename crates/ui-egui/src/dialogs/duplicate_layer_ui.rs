//! Layer › Duplicate Layer… dialog (#3348): the copy's name and its destination document, as in
//! Photoshop. Only the menu, palette and Layers panel menu open it; ⌘J, Alt-drag and dragging onto
//! the New Layer button still duplicate at once.
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::text::TextField;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command the dialog runs; also the dialog's key.
pub const KEY: &str = "layer.duplicate";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Where the copy goes.
enum Destination {
    /// A new document holding just the copy.
    New,
    /// The open document at this index.
    Document(usize),
}

/// The destination the `document` field names; one rule for the held OK's check and for the run.
/// The field holds the document's id, looked up again here, so closing or reordering tabs while
/// the dialog is open never sends the copy to whichever document took the chosen one's place.
fn destination(app: &PhotocraftApp, fields: &DialogFields) -> Result<Destination, String> {
    match fields.text("document") {
        Some("new") => Ok(Destination::New),
        Some(id) => {
            let id = id.parse::<u64>().map_err(|_| tl!("no destination document").to_string())?;
            app.session
                .documents()
                .iter()
                .position(|d| d.doc.id.0 == id)
                .map(Destination::Document)
                .ok_or_else(|| tl!("The destination document is no longer open. Choose another one.").to_string())
        }
        None => Err(tl!("no destination document").to_string()),
    }
}

/// Opens the dialog on the selected layers. The document and the selection are captured for [`check`].
pub fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    // The dialog proposes "<name> copy": the name the text gives a new layer still being edited,
    // not its provisional "Layer N" (#12047).
    crate::type_tool::commit_before_reading(app);
    // Drops on New Layer and the control channel come here without the menu's greyed state (#27888).
    if let Some(why) = app.session.disabled_reason(KEY) {
        return Err(why);
    }
    let st = app.session.active().ok_or("no document")?;
    let source = st.doc.id.0;
    let selected = st.selected_layers();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("no active layer")?;
    let captured = json!({"document": st.doc.id.0, "selected": selected.iter().map(|id| id.0).collect::<Vec<_>>()});
    // Several selected layers keep their names, as in Photoshop's Duplicate Layers. The window
    // title is the menu item's name without its ellipsis (#16349).
    let (title, name) = if selected.len() > 1 {
        (tl!("Duplicate Layers"), None)
    } else if layer.artboard().is_some() {
        // An artboard is a group too, so it is asked for first.
        (tl!("Duplicate Artboard"), Some(st.doc.copy_name(&layer.name)))
    } else if layer.is_group() {
        (tl!("Duplicate Group"), Some(st.doc.copy_name(&layer.name)))
    } else {
        (tl!("Duplicate Layer"), Some(st.doc.copy_name(&layer.name)))
    };
    let mut options: Vec<(String, Label)> = destinations(app).into_iter().map(|(key, name)| (key, Label::from(name))).collect();
    // Several layers, a group or an artboard were not measured for another artboard of their own document (#27140).
    let boards = artboards(app, (selected.len() > 1 || layer.is_group()).then_some(source));
    // The document the Artboard row was last filled for: picking another one shows its artboards and preselection.
    let boards_for = std::sync::Mutex::new(String::new());
    options.push(("new".to_string(), Label::from(tl!("New"))));
    // Another document or New proposes the layer's or group's own name; the source document, "<name> copy" again
    // (#14604, #27856).
    let names = name.clone().map(|copy| (copy, layer.name.clone()));
    // The "Duplicate:" row names the active layer; it is empty with several layers selected (#14602).
    let duplicating = if selected.len() > 1 { String::new() } else { layer.name.clone() };
    let background = st.doc.is_background(layer.id).then(|| layer.name.clone());
    let shown_for = std::sync::Mutex::new(source.to_string());
    // The proposal the As: field currently holds: only an untouched one is replaced when the destination changes.
    let proposal = std::sync::Mutex::new(name.clone().unwrap_or_default());
    // Whether Document was New in the pass before, so only the change to New moves the focus. Set from the values the
    // dialog opens with once it is open: a remembered Document = New is no change and leaves the opening focus on As:
    // (#23551).
    let chose_new = std::sync::Arc::new(std::sync::Mutex::new(false));
    let opened_new = std::sync::Arc::clone(&chose_new);
    // Set by the change to New, done once Name keeps the focus into a later pass: building the rows (automation's set), a
    // measuring run or the dialog's opening focus on As: leaves it pending.
    let focus_name = std::sync::Arc::new(std::sync::Mutex::new(NameFocus::Done));
    let id = params::open_param(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        if let Some((copy, plain)) = &names {
            let chosen = fields.text("document").map(str::to_owned);
            let mut shown = shown_for.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut last = proposal.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // A name the user typed is theirs: keep it across destination changes (CodeRabbit on #16090). Seen in every
            // pass, so a typed name that later reads like the proposal is no untouched one either (#27859).
            if fields.text("name").is_some_and(|now| !now.is_empty() && now != *last) {
                last.clear();
            }
            if let Some(chosen) = chosen.filter(|chosen| *chosen != *shown) {
                let proposed = if chosen == source.to_string() { copy } else { plain };
                if fields.text("name").is_none_or(|now| now.is_empty() || now == *last) {
                    fields.set("name", FieldValue::Text(proposed.clone()));
                    *last = proposed.clone();
                }
                *shown = chosen;
            }
        }
        let mut rows = vec![Param::read_only_text("duplicating", tl!("Duplicate:"), duplicating.clone())];
        match &name {
            Some(name) => {
                let row = Param::new("name", tl!("As:"), ParamKind::text(name.clone()));
                // A Background stays the Background of a new document, under its own name (#28113).
                rows.push(match &background {
                    Some(own) if fields.text("document") == Some("new") => row.disabled_value(FieldValue::Text(own.clone())).disabled(),
                    _ => row,
                });
            }
            // Several layers keep their names: As: is shown greyed and empty, under a key OK does not read (#14602).
            None => rows.push(Param::new("asSeveral", tl!("As:"), ParamKind::text("")).disabled().not_remembered()),
        }
        // The copy's destination rows stand in a framed Destination group (#21920).
        rows.push(Param::framed(tl!("Destination")));
        rows.push(Param::new("document", tl!("Document"), ParamKind::choice(options.clone(), Some(source.to_string()))));
        rows.push(artboard_row(fields, &boards, &boards_for));
        // Photoshop's document `Name` starts empty; the engine defaults it when empty. It is always shown, taking input
        // only for a new document (#14602), and choosing New moves the focus into it (#21920).
        let new = fields.text("document") == Some("new");
        let mut was_new = chose_new.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if new != *was_new {
            *focus_name.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = if new { NameFocus::Pending } else { NameFocus::Done };
        }
        *was_new = new;
        rows.push(document_name(std::sync::Arc::clone(&focus_name)));
        // OK and Cancel stand in a column on the right, as in the reference (#21920).
        ParamDialog::command(KEY, title, rows).values(Bind::bound(fields)).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    });
    let new = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|dialog| dialog.fields().text("document") == Some("new"));
    *opened_new.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = new;
    Ok(id)
}

/// The value of the Artboard row that puts the copy on the canvas.
const CANVAS: &str = "canvas";

/// Each document's artboards, bottom to top as (layer id, name), and the one its active layer is on: what the Artboard
/// row lists and preselects for it (#14613, the source document's own: #27140). New has none here.
type Boards = std::collections::HashMap<String, (Vec<(String, String)>, Option<String>)>;

/// The [`Boards`] of the open documents but `without`, whose copies stay plain duplicates.
fn artboards(app: &PhotocraftApp, without: Option<u64>) -> Boards {
    app.session
        .documents()
        .iter()
        .filter(|d| Some(d.doc.id.0) != without)
        .map(|d| {
            let list: Vec<(String, String)> = d.doc.artboards().into_iter().map(|(id, name, _)| (id.0.to_string(), name.to_owned())).collect();
            let on = d.active_layer.and_then(|id| d.doc.artboard_of(id)).map(|id| id.0.to_string());
            (d.doc.id.0.to_string(), (list, on))
        })
        .collect()
}

/// Destination › Artboard (#14613): Canvas, then the chosen document's artboards bottom to top, preselecting the one
/// its active layer is on. Greyed on Canvas when the chosen document has none (also New).
fn artboard_row(fields: &mut DialogFields, boards: &Boards, shown_for: &std::sync::Mutex<String>) -> Param {
    let chosen = fields.text("document").unwrap_or_default().to_owned();
    let (list, preselect) = boards.get(&chosen).map(|(list, on)| (list.as_slice(), on.clone())).unwrap_or_default();
    let mut shown = shown_for.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if *shown != chosen {
        fields.set("artboard", FieldValue::Text(preselect.clone().unwrap_or_else(|| CANVAS.to_owned())));
        *shown = chosen;
    }
    let mut options = vec![(CANVAS.to_owned(), Label::from(tl!("Canvas")))];
    options.extend(list.iter().map(|(id, name)| (id.clone(), Label::from(name.clone()))));
    let row = Param::new("artboard", tl!("Artboard"), ParamKind::choice(options, Some(preselect.unwrap_or_else(|| CANVAS.to_owned())))).not_remembered();
    if list.is_empty() { row.disabled_value(FieldValue::Text(CANVAS.to_owned())).disabled() } else { row }
}

/// Where the move of the focus into Name stands after Document turned to New.
#[derive(Clone, Copy)]
enum NameFocus {
    /// Name is to take the focus at its next real draw.
    Pending,
    /// Name took the focus in this pass; the dialog's opening focus can still move it to As: after the row draws.
    HeldSince(u64),
    /// No move to make.
    Done,
}

/// The Destination › Name row: a text row that takes the focus while `focus` asks for it, until it keeps the focus
/// into a later pass.
fn document_name(focus: std::sync::Arc<std::sync::Mutex<NameFocus>>) -> Param {
    Param::custom("documentName", tl!("Name:"), move |ui, fields, cx| {
        let name = fields.text("documentName").unwrap_or_default().to_owned();
        let field = TextField::new(tl!("Name:"), Bind::given(name));
        // A measuring run draws the row too but moves no focus: only a real draw asks for it.
        let mut focus = focus.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let take = !craft::ui::runtime::measure::active(ui.ctx()) && !matches!(*focus, NameFocus::Done);
        let shown = if take { field.request_focus(FocusRequest::Take) } else { field }.show(ui);
        if take {
            let pass = ui.ctx().cumulative_pass_nr();
            *focus = match *focus {
                _ if !craft::ui::runtime::focus::is_focused(ui.ctx(), shown.response.id) => NameFocus::Pending,
                NameFocus::HeldSince(since) if since < pass => NameFocus::Done,
                NameFocus::HeldSince(since) => NameFocus::HeldSince(since),
                _ => NameFocus::HeldSince(pass),
            };
        }
        if let Some(value) = shown.value() {
            fields.set("documentName", FieldValue::Text(value.clone()));
        }
        cx.gesture(&shown.events);
        shown.response
    })
    .opens_with(FieldValue::Text(String::new()))
    .on_set(set_document_name)
    .enabled_when("document", "new")
}

/// Automation's value for the Name row: text, as the row keeps it.
fn set_document_name(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let name = value.as_str().ok_or_else(|| tl!("The document name must be text.").to_string())?;
    fields.set(key, FieldValue::Text(name.to_owned()));
    Ok(())
}

/// The Destination › Document entries before New: the open documents in tab order, keyed by
/// their document id, without those `layer.copyToDocument` refuses (Indexed Color and the other modes
/// outside `layered`), as the reference application leaves them out (#14612). The source stays: a copy
/// within it is a duplicate, into another of its artboards for one layer that is not a group (#27140).
pub(crate) fn destinations(app: &PhotocraftApp) -> Vec<(String, String)> {
    let source = app.session.active_index();
    app.session
        .documents()
        .iter()
        .enumerate()
        .filter(|(i, d)| Some(*i) == source || photocraft_engine::layer_copy_cmds::layered(d.doc.mode))
        .map(|(_, d)| (d.doc.id.0.to_string(), d.doc.name.clone()))
        .collect()
}

/// Refuses an OK after the document, the selection or the destination changed, so the dialog stays open with the reason.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = params::captured(app, KEY);
    let st = app.session.active().ok_or_else(|| Label::from(tl!("The document is closed")))?;
    let selected: Vec<u64> = st.selected_layers().iter().map(|id| id.0).collect();
    if captured["document"].as_u64() != Some(st.doc.id.0) || captured["selected"] != json!(selected) {
        return Err(Label::from(tl!("The document or selected layers changed. Choose Duplicate Layer again.")));
    }
    destination(app, &result.fields).map(|_| ()).map_err(Label::from)
}

/// OK: duplicates into the chosen document.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let outcome = duplicate(app, &result.fields);
    super::alerts::report(app, outcome);
}

/// The artboard picked in the Artboard row (#14613), by id: several can have the same name. `None` for Canvas.
fn picked_board(fields: &DialogFields) -> Option<photocraft_doc::LayerId> {
    fields.text("artboard").filter(|id| *id != CANVAS).and_then(|id| id.parse::<u64>().ok()).map(photocraft_doc::LayerId)
}

fn duplicate(app: &mut PhotocraftApp, fields: &DialogFields) -> Result<Value, String> {
    let index = app.session.active_index().ok_or("The document is closed")?;
    let mut params = serde_json::Map::new();
    let destination = destination(app, fields)?;
    match fields.text("name") {
        Some(name) if !name.is_empty() => {
            params.insert("name".into(), json!(name));
        }
        // An empty As: another document or New takes the layer's or group's own name, as the dialog proposes for them
        // (#14604, #27856).
        Some(_) if !matches!(destination, Destination::Document(d) if d == index) => {
            if let Some(layer) = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))) {
                params.insert("name".into(), json!(layer.name));
            }
        }
        _ => {}
    }
    match destination {
        Destination::New => {
            if let Some(doc_name) = fields.text("documentName").filter(|n| !n.is_empty()) {
                params.insert("documentName".into(), json!(doc_name));
            }
            // As: is greyed for a Background: its own name goes along, not one typed for another destination (#28113).
            if let Some(name) = params.get_mut("name")
                && let Some(own) = app.session.active().and_then(|st| st.doc.background().filter(|l| st.active_layer == Some(l.id)))
            {
                *name = json!(own.name);
            }
            params.insert("document".into(), json!("new"));
            app.run_command("layer.duplicate", Value::Object(params))
        }
        Destination::Document(destination) if destination == index => {
            // Canvas, or the artboard the layer is on, is a plain duplicate beside the original (#27140).
            let own = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.artboard_of(id)));
            if let Some(board) = picked_board(fields).filter(|board| Some(*board) != own) {
                params.insert("artboardId".into(), json!(board.0));
            }
            app.run_command("layer.duplicate", Value::Object(params))
        }
        Destination::Document(destination) => {
            params.insert("document".into(), json!(destination));
            // A copy that would land off the other document's canvas is centred on it (#14606).
            params.insert("centerOutside".into(), json!(true));
            // The dialog keeps the source active; a tab drop still shows the destination.
            params.insert("activate".into(), json!(false));
            let target = &app.session.documents()[destination].doc;
            if let Some(board) = picked_board(fields).filter(|id| target.layer(*id).is_some_and(|l| l.artboard().is_some())) {
                params.insert("artboardId".into(), json!(board.0));
            }
            app.run_command("layer.copyToDocument", Value::Object(params))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_layer_ui::testing::{set, top};

    fn make_app() -> Box<PhotocraftApp> {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width":8,"height":8,"name":"Poster"})).unwrap();
        s.execute("layer.new.layer", json!({"name":"Ink"})).unwrap();
        PhotocraftApp::new(s, crate::Services::default())
    }
    fn invoke(app: &mut PhotocraftApp) -> DialogId {
        let ctx = app.ctx().clone();
        crate::menus::invoke(app, &ctx, "layer.duplicate", json!({})).unwrap();
        top(app)
    }
    /// OK on `dialog`; the passes after it deliver the held answer to the family that runs it.
    fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId) -> Result<(), String> {
        let answered = crate::dialogs::confirm(app, ctx, dialog);
        for _ in 0..2 {
            crate::dialogs::testing::show(app);
        }
        answered
    }
    fn names(app: &PhotocraftApp, i: usize) -> Vec<String> {
        app.session.documents()[i].doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
    }
    /// The Document choice's value for the document at tab `i`: its id.
    fn key(app: &PhotocraftApp, i: usize) -> serde_json::Value {
        json!(app.session.documents()[i].doc.id.0.to_string())
    }
    /// Poster (active, with Ink), Card and Spare.
    fn three_docs() -> Box<PhotocraftApp> {
        let mut app = make_app();
        for name in ["Card", "Spare"] {
            app.session.execute("file.new", json!({"width":8,"height":8,"name":name})).unwrap();
        }
        app.session.set_active(0);
        app
    }

    #[test]
    fn the_menu_opens_the_dialog_and_ok_duplicates_under_the_typed_name() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        assert_eq!(app.session.active().unwrap().doc.layer_count(), 2, "nothing is copied until OK");
        set(&mut app, dialog, "name", json!("Shadow")).unwrap();
        confirm(&mut app, &ctx, dialog).unwrap();
        assert!(names(&app, 0).contains(&"Shadow".to_string()));
        assert_eq!(app.session.active().unwrap().doc.layer_count(), 3);
    }

    #[test]
    fn another_destination_document_receives_the_copy() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        app.session.execute("file.new", json!({"width":8,"height":8,"name":"Card"})).unwrap();
        app.session.set_active(0);
        let state = |app: &PhotocraftApp, i: usize| {
            let st = &app.session.documents()[i];
            (st.history.entries(), st.active_layer, st.selected_layers().to_vec())
        };
        let (source, target) = (state(&app, 0), state(&app, 1).0);
        let dialog = invoke(&mut app);
        let pick = key(&app, 1);
        set(&mut app, dialog, "document", pick).unwrap();
        confirm(&mut app, &ctx, dialog).unwrap();
        assert_eq!(app.session.documents()[0].doc.layer_count(), 2);
        assert!(names(&app, 1).contains(&"Ink".to_string()));
        assert_eq!(app.session.active_index(), Some(0), "the source document stays active");
        assert_eq!(state(&app, 0), source, "the source's history, active layer and selected layers are unchanged");
        let (history, active, _) = state(&app, 1);
        assert_eq!(history.len(), target.len() + 1, "{history:?}");
        assert_eq!(history.last().map(String::as_str), Some("Duplicate Layer"));
        let dest = &app.session.documents()[1].doc;
        assert_eq!(active.and_then(|id| dest.layer(id)).map(|l| l.name.as_str()), Some("Ink"), "the copy is the destination's active layer");
    }

    #[test]
    fn a_new_destination_makes_a_named_document_holding_just_the_copy() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        set(&mut app, dialog, "document", json!("new")).unwrap();
        set(&mut app, dialog, "documentName", json!("Card")).unwrap();
        confirm(&mut app, &ctx, dialog).unwrap();
        assert_eq!(app.session.documents().len(), 2);
        assert_eq!(app.session.active_index(), Some(1));
        assert_eq!(app.session.documents()[1].doc.name, "Card");
        assert_eq!(app.session.documents()[0].doc.layer_count(), 2, "the source is untouched");
        assert!(names(&app, 1).contains(&"Ink".to_string()));
    }

    #[test]
    fn a_new_destination_without_a_name_defaults_it_and_refuses_an_unknown_document() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        set(&mut app, dialog, "document", json!("new")).unwrap();
        confirm(&mut app, &ctx, dialog).unwrap();
        assert_eq!(app.session.documents()[1].doc.name, "Untitled-1");
        let dialog = invoke(&mut app);
        // Either the select refuses the id or the held OK does.
        if set(&mut app, dialog, "document", json!(u64::MAX.to_string())).is_ok() {
            assert!(confirm(&mut app, &ctx, dialog).is_err());
        }
        assert_eq!(app.session.documents().len(), 2);
    }

    #[test]
    fn a_changed_document_refuses_and_keeps_the_dialog() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        app.session.execute("file.new", json!({"width":8,"height":8})).unwrap();
        assert!(confirm(&mut app, &ctx, dialog).is_err());
        assert!(app.framework.dialogs.stack().contains(dialog), "the dialog stays open");
        assert_eq!(app.session.documents()[0].doc.layer_count(), 2, "nothing was copied");
    }

    /// The choice names a document, not a tab position: reordering tabs or closing another
    /// document while the dialog is open still copies into the one picked.
    #[test]
    fn the_picked_document_receives_the_copy_after_tabs_move_or_close() {
        for change in ["move", "close"] {
            let mut app = three_docs();
            let ctx = app.ctx().clone();
            let dialog = invoke(&mut app);
            let pick = key(&app, 2);
            set(&mut app, dialog, "document", pick).unwrap();
            if change == "move" {
                // Spare to the front: Card now sits where Spare was.
                app.session.move_document(2, 0).unwrap();
            } else {
                // Card closes: Spare moves up into its place.
                app.session.close(1).unwrap();
            }
            confirm(&mut app, &ctx, dialog).unwrap();
            let docs = app.session.documents();
            let spare = docs.iter().position(|d| d.doc.name == "Spare").unwrap();
            let spare_names: Vec<_> = docs[spare].doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect();
            assert!(spare_names.contains(&"Ink".to_string()), "{change}: Spare receives the copy: {spare_names:?}");
            if let Some(card) = docs.iter().position(|d| d.doc.name == "Card") {
                assert_eq!(docs[card].doc.layer_count(), 1, "{change}: Card is untouched");
            }
            let poster = docs.iter().position(|d| d.doc.name == "Poster").unwrap();
            assert_eq!(docs[poster].doc.layer_count(), 2, "{change}: the source is untouched");
        }
    }

    /// Poster (active, with Ink) and "ab" with the artboards AB One and AB Two, its active layer on AB Two (#14613).
    fn artboard_docs() -> Box<PhotocraftApp> {
        let mut app = make_app();
        app.session.execute("file.new", json!({"width":600,"height":400,"name":"ab"})).unwrap();
        app.session.execute("layer.new.artboard", json!({"name":"AB One","rect":[0,0,200,150]})).unwrap();
        app.session.execute("layer.new.artboard", json!({"name":"AB Two","rect":[300,100,200,150]})).unwrap();
        app.session.execute("layer.new.layer", json!({"name":"Inside"})).unwrap();
        app.session.set_active(0);
        app
    }
    /// The id of the artboard `name` in the document at tab `i`.
    fn board(app: &PhotocraftApp, i: usize, name: &str) -> photocraft_doc::LayerId {
        app.session.documents()[i].doc.artboards().into_iter().find(|(_, n, _)| *n == name).map(|(id, _, _)| id).unwrap()
    }
    fn artboard_field(app: &mut PhotocraftApp) -> Option<String> {
        crate::dialogs::testing::show(app);
        crate::new_layer_ui::testing::fields(app, top(app)).text("artboard").map(str::to_owned)
    }

    #[test]
    fn the_artboard_row_preselects_the_board_of_the_active_layer_and_the_copy_goes_into_the_picked_board() {
        let mut app = artboard_docs();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        assert_eq!(artboard_field(&mut app).as_deref(), Some(CANVAS), "the source has no artboard to pick");
        let ab = key(&app, 1);
        set(&mut app, dialog, "document", ab).unwrap();
        let two = board(&app, 1, "AB Two");
        assert_eq!(artboard_field(&mut app), Some(two.0.to_string()), "AB Two holds ab's active layer");
        let one = board(&app, 1, "AB One");
        set(&mut app, dialog, "artboard", json!(one.0.to_string())).unwrap();
        confirm(&mut app, &ctx, dialog).unwrap();
        let doc = &app.session.documents()[1].doc;
        let ink = doc.walk().into_iter().find(|(_, _, l)| l.name == "Ink").map(|(_, _, l)| l.id).expect("the copy");
        assert_eq!(doc.artboard_of(ink), Some(one), "the copy is inside the picked board");
        let step = app.session.journal.iter().rev().find(|(id, _)| id == "layer.copyToDocument").map(|(_, p)| p.clone()).unwrap();
        assert_eq!(step["artboard"], json!("AB One"), "the step names the board");
    }

    /// Two artboards of one name: the copy goes into the one preselected or picked, not into the first of that name.
    #[test]
    fn of_two_artboards_with_the_same_name_the_copy_goes_into_the_picked_one() {
        // `pick`: the entry chosen, counted from the bottom of the stack; `None` leaves the preselected upper one.
        for (pick, lands) in [(None, 1), (Some(1usize), 1), (Some(0), 0)] {
            let mut app = make_app();
            app.session.execute("file.new", json!({"width":600,"height":400,"name":"ab"})).unwrap();
            for rect in [[0, 0, 200, 150], [300, 100, 200, 150]] {
                app.session.execute("layer.new.artboard", json!({"name":"Same","rect":rect})).unwrap();
                app.session.execute("layer.new.layer", json!({"name":"Inside"})).unwrap();
            }
            app.session.set_active(0);
            let boards: Vec<_> = app.session.documents()[1].doc.artboards().into_iter().map(|(id, _, _)| id).collect();
            let ctx = app.ctx().clone();
            let dialog = invoke(&mut app);
            let ab = key(&app, 1);
            set(&mut app, dialog, "document", ab).unwrap();
            assert_eq!(artboard_field(&mut app), Some(boards[1].0.to_string()), "the upper one holds ab's active layer");
            if let Some(i) = pick {
                set(&mut app, dialog, "artboard", json!(boards[i].0.to_string())).unwrap();
            }
            confirm(&mut app, &ctx, dialog).unwrap();
            let doc = &app.session.documents()[1].doc;
            let ink = doc.walk().into_iter().find(|(_, _, l)| l.name == "Ink").map(|(_, _, l)| l.id).expect("the copy");
            assert_eq!(doc.artboard_of(ink), Some(boards[lands]), "{pick:?}");
            assert_eq!(doc.layer(boards[lands]).unwrap().children().unwrap().last().map(|l| l.id), Some(ink), "{pick:?}: on top of the board");
        }
    }

    /// Closing the picked document refuses OK with the reason and keeps the dialog open.
    #[test]
    fn a_closed_destination_refuses_and_keeps_the_dialog() {
        let mut app = three_docs();
        let ctx = app.ctx().clone();
        let dialog = invoke(&mut app);
        let pick = key(&app, 2);
        set(&mut app, dialog, "document", pick).unwrap();
        app.session.close(2).unwrap();
        let err = confirm(&mut app, &ctx, dialog).unwrap_err();
        assert!(err.contains("no longer open"), "{err}");
        assert!(app.framework.dialogs.stack().contains(dialog), "the dialog stays open");
        assert_eq!(app.session.documents()[1].doc.layer_count(), 1, "Card, now in Spare's place, is untouched");
        assert_eq!(app.session.documents()[0].doc.layer_count(), 2, "nothing was copied");
    }
}

#[cfg(test)]
#[path = "duplicate_layer_indexed_tests.rs"]
mod duplicate_layer_indexed_tests;
