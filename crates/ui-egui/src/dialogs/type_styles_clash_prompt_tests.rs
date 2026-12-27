use super::*;

/// #28285: the menu item asks about each kind in turn, and the answers of both reach the one load.
#[test]
fn the_menu_item_asks_per_kind_and_loads_with_both_answers() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Abc"})).unwrap();
    for (command, size) in [("type.paragraphStyle", 40.0), ("type.characterStyle", 48.0)] {
        app.run(&format!("{command}.new"), json!({"name": "Mine", "attrs": {"size": size}, "fromSelection": false})).unwrap();
    }
    app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
    app.session
        .edit("own", |doc, _| {
            doc.text_styles.paragraph[0].char_attrs["size_pt"] = json!(10.0);
            doc.text_styles.character[0].attrs["size_pt"] = json!(20.0);
            Ok(())
        })
        .unwrap();
    let sizes = |app: &PhotocraftApp| {
        let styles = &app.session.active().unwrap().doc.text_styles;
        (styles.paragraph[0].char_attrs["size_pt"].as_f64(), styles.character[0].attrs["size_pt"].as_f64())
    };
    let asked = |app: &PhotocraftApp| {
        let id = alerts::prompt_tagged::<StylesClash>(app)?;
        let kind = app.framework.dialogs.get::<StandardPrompt>()?.tag_as::<StylesClash>()?.kind;
        Some((id, kind == StyleKind::Paragraph))
    };

    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let (question, paragraph) = asked(&app).expect("the paragraph question");
    assert!(paragraph);
    // The control channel answers with this set; the second question must come all the same.
    app.automation_input = true;
    assert!(held_command(&app, question, true).is_none(), "Cancel only opens the next question");
    crate::dialogs::cancel(&mut app, &ctx, question).unwrap();
    let (question, paragraph) = asked(&app).expect("the character question comes after Cancel too");
    assert!(!paragraph);
    assert_eq!(sizes(&app), (Some(10.0), Some(20.0)), "nothing loads while a question is open");
    // Automation that answers is judged as the load it runs, with the answers so far.
    let (command, params) = crate::control::dialogs::hosted_command(&app, question).expect("the question stands for the load");
    assert_eq!((command.as_str(), &params["paragraph"]), (COMMAND, &json!("cancel")));
    assert!(held_command(&app, question, true).is_none(), "Cancel twice loads nothing");
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(asked(&app).is_none());
    assert_eq!(sizes(&app), (Some(10.0), Some(48.0)), "Replace is the default answer");
}
