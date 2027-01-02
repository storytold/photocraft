use super::*;

fn check_second_drop(web: bool) {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let t = app.ui.transform.as_mut().unwrap();
    t.edit_box(|b| *b = b.scaled_about_pivot(0.75, 0.75));
    let quad = t.session.applied_state().quad;
    let during = (layer_count(&app), history_steps(&app));
    if web {
        app.services.cursor_pos = Some(Box::new(|_: &egui::Context| Some(egui::pos2(400.0, 300.0))));
        let (routes, _) = app.dropped_on_canvas(&ctx, &["second.png".into()], egui::Modifiers::NONE);
        assert_eq!(routes, [CanvasDropFate::Refused], "the browser should neither open nor place the file");
    } else {
        app.open_dropped(&ctx, vec![dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    }
    assert_eq!(app.ui.transform.as_ref().expect("the first placement stays open").session.applied_state().quad, quad);
    assert_eq!((layer_count(&app), history_steps(&app)), during);
    assert!(app.ui.status_error && app.ui.status.contains("placing"), "{}", app.ui.status);
    assert!(app.drop_places.is_empty());
    crate::transform_tool::cancel(&mut app);
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_none());
    assert_eq!((layer_count(&app), history_steps(&app)), (layers, steps));
}

#[test]
fn desktop_drop_keeps_the_edited_box_cancellable() {
    check_second_drop(false);
}

#[test]
fn web_drop_keeps_the_edited_box_cancellable() {
    check_second_drop(true);
}

#[test]
fn a_drop_still_applies_a_plain_free_transform() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped("base.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    crate::transform_tool::commit(&mut app);
    menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let t = app.ui.transform.as_mut().unwrap();
    assert_eq!(t.made, None);
    t.edit_box(|b| *b = b.moved((2.0, 1.0).into()));
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("next.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    assert_eq!(history_steps(&app), steps + 1, "the move was applied before placing the next file");
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().unwrap().made, Some(crate::state::MadeLayer::Place));
}

#[test]
fn a_drop_on_another_pane_finishes_the_previous_documents_place() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.open_bytes("other.psd", b"x").unwrap();
    app.last_canvas_rect = app.drop_canvas_rect.unwrap();
    menus::invoke(&mut app, &ctx, "window.arrange.tile", json!({})).unwrap();
    let cells = crate::canvas::document_area::arranged_view_cells(&app, app.last_canvas_rect).unwrap();
    let point = cells.iter().find(|(_, d, _)| *d == 0).unwrap().2.center();
    assert_eq!(app.session.active_index(), Some(1));
    let first = app.session.documents()[0].doc.layers.len();
    let second = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped("a.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(app.ui.transform.as_ref().unwrap().made, Some(crate::state::MadeLayer::Place));
    assert!(crate::canvas::window_drop::activate_shown(&mut app, point));
    assert_eq!(app.session.active_index(), Some(0));
    app.open_dropped(&ctx, vec![dropped("b.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), first + 1);
    assert_eq!(app.session.documents()[1].doc.layers.len(), second + 1);
    assert_eq!(app.ui.transform.as_ref().unwrap().made, Some(crate::state::MadeLayer::Place));
    crate::transform_tool::cancel(&mut app);
    assert_eq!(layer_count(&app), first);
    assert_eq!(app.session.documents()[1].doc.layers.len(), second + 1);
}

#[test]
fn a_refused_drop_still_installs_the_preset_files_dropped_with_it() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped("second.png", Ok(png_bytes(2, 2))), dropped("set.abr", Ok(b"not a brush set".to_vec()))], DropTo::Canvas { at: None });
    assert!(app.ui.transform.is_some() && app.drop_places.is_empty(), "the file to place is refused");
    assert_eq!(layer_count(&app), layers);
    assert!(open_error_messages(&app).iter().any(|t| t.starts_with("Couldn't open set.abr: ")), "the preset still reached its library");

    app.services.cursor_pos = Some(Box::new(|_: &egui::Context| Some(egui::pos2(400.0, 300.0))));
    let names = ["second.png".to_owned(), "set.abr".to_owned()];
    assert_eq!(app.dropped_on_canvas(&ctx, &names, egui::Modifiers::NONE).0, [CanvasDropFate::Refused, CanvasDropFate::Open]);
}

#[test]
fn a_drop_while_the_placement_is_being_applied_in_the_background_queues() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    app.background_jobs = true;
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((2.0, 1.0).into()));
    crate::transform_tool::commit(&mut app);
    assert!(crate::transform_tool::committing(&app).is_some(), "the apply runs in the background");
    app.ui.status_error = false;
    app.services.cursor_pos = Some(Box::new(|_: &egui::Context| Some(egui::pos2(400.0, 300.0))));
    assert_eq!(app.dropped_on_canvas(&ctx, &["web.png".to_owned()], egui::Modifiers::NONE).0, [CanvasDropFate::Place]);
    app.open_dropped(&ctx, vec![dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.drop_places.len(), 1, "the file waits for the job to land");
}
