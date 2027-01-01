use super::*;
use crate::control::{ControlRequest, Reply, handle};

/// A document with one style per kind whose name the saved set has, at 10 and 20 pt (saved: 40 and 48), and text. The
/// saved set has two more paragraph styles.
fn app(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Abc"})).unwrap();
    for (command, name, size) in [
        ("type.paragraphStyle", "Mine", 40.0),
        ("type.paragraphStyle", "Two", 5.0),
        ("type.paragraphStyle", "Three", 6.0),
        ("type.characterStyle", "Mine", 48.0),
    ] {
        app.run(&format!("{command}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap();
    }
    app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
    app.session
        .edit("own", |doc, _| {
            doc.text_styles.paragraph.retain(|d| d.name == "Mine");
            doc.text_styles.paragraph[0].char_attrs["size_pt"] = json!(10.0);
            doc.text_styles.character[0].attrs["size_pt"] = json!(20.0);
            Ok(())
        })
        .unwrap();
    app
}

fn sizes(app: &PhotocraftApp) -> (Option<f64>, Option<f64>) {
    let styles = &app.session.active().unwrap().doc.text_styles;
    (styles.paragraph[0].char_attrs["size_pt"].as_f64(), styles.character[0].attrs["size_pt"].as_f64())
}

/// The open question: its id, whether it is about paragraph styles, and what it says.
fn asked(app: &PhotocraftApp) -> Option<(craft::ui::dialog::DialogId, bool, String)> {
    let id = alerts::prompt_tagged::<StylesClash>(app)?;
    let prompt = app.framework.dialogs.get::<StandardPrompt>()?;
    let host = app.framework.host();
    let text = format!("{} {}", prompt.shown_message(host), prompt.shown_paragraphs(host).join(" "));
    Some((id, prompt.tag_as::<StylesClash>()?.kind == StyleKind::Paragraph, text))
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &request) else { panic!("an immediate reply") };
    reply
}

/// #28285: the menu item asks about each kind in turn, and the answers of both reach the one load.
#[test]
fn the_menu_item_asks_per_kind_and_loads_with_both_answers() {
    let mut app = app(crate::Services::default());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let (question, paragraph, text) = asked(&app).expect("the paragraph question");
    assert!(paragraph);
    assert!(text.contains("1 saved paragraph style is") && text.contains("2 styles are unique"), "{text}");
    // The control channel answers with this set; the second question must come all the same.
    app.automation_input = true;
    crate::dialogs::cancel(&mut app, &ctx, question).unwrap();
    let (question, paragraph, _) = asked(&app).expect("the character question comes after Cancel too");
    assert!(!paragraph);
    assert_eq!(sizes(&app), (Some(10.0), Some(20.0)), "nothing loads while a question is open");
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(asked(&app).is_none());
    assert_eq!(sizes(&app), (Some(10.0), Some(48.0)), "Replace is the default answer");
}

/// Cancel for both kinds loads nothing, so the policy is not asked.
#[test]
fn cancelling_both_questions_is_no_load() {
    let mut app = app(crate::Services::default());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    app.services.automation_command = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("load denied".into()))));
    for _ in 0..2 {
        let (question, ..) = asked(&app).expect("a question");
        let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "cancel"}));
        assert_eq!(reply["ok"], true, "{reply}");
    }
    assert!(asked(&app).is_none());
    assert_eq!(sizes(&app), (Some(10.0), Some(20.0)));
}

/// Over the control channel each answer's reply names the next question; the last one is judged as the load it runs,
/// with both answers, and a refusal is the reply's error.
#[test]
fn an_answer_over_the_control_channel_is_judged_as_the_load_it_runs() {
    // `by_user`: the person at the window gives the second answer.
    for (denied, character, by_user, expected) in
        [(true, "skip", false, 10.0), (true, "cancel", false, 10.0), (true, "cancel", true, 10.0), (false, "skip", false, 40.0)]
    {
        let what = format!("denied={denied}, {character}, by_user={by_user}");
        let mut app = app(crate::Services::default());
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        app.services.automation_command = Some(Box::new(move |id, params| {
            assert_eq!((id, params), (COMMAND, &json!({"paragraph": "replace", "character": character})));
            if denied { Err(photocraft_engine::EngineError::Other("load denied".into())) } else { Ok(()) }
        }));
        let (question, ..) = asked(&app).expect("the paragraph question");
        let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "replace"}));
        let (next, paragraph, _) = asked(&app).expect("the character question");
        assert!(!paragraph);
        assert_eq!(reply["result"]["dialog"], next.value().to_string(), "{what}: {reply}");
        if by_user {
            crate::dialogs::cancel(&mut app, &ctx, next).unwrap();
        } else {
            let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": next, "choice": character}));
            assert_eq!(reply["error"].as_str().is_some_and(|error| error.contains("load denied")), denied, "{what}: {reply}");
        }
        assert!(asked(&app).is_none(), "{what}");
        assert_eq!(sizes(&app), (Some(expected), Some(20.0)), "{what}");
    }
}
