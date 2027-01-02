//! Paste without Formatting uses the destination characters, never a clipboard style.
use super::*;
use crate::{Services, state::TextEdit};
use photocraft_doc::{LayerContent, LayerId};
use std::{cell::Cell, rc::Rc, sync::Arc};

fn app(text: Option<&str>) -> Box<PhotocraftApp> {
    let held = text.map(str::to_owned);
    let available = held.is_some();
    let services =
        Services { clipboard_has_text: Some(Box::new(move || available)), clipboard_get_text: Some(Box::new(move || Ok(held.clone()))), ..Services::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.sync_views();
    app
}
fn create(app: &mut PhotocraftApp, text: &str) -> u64 {
    app.run("type.create", json!({"text":text,"font":"Times New Roman","size":24,"color":"#0000ff","tracking":0,"underline":false})).unwrap()["layer"]
        .as_u64()
        .unwrap()
}
fn select(app: &mut PhotocraftApp, layer: u64, start: usize, end: usize) {
    app.ui.text_edit = Some(TextEdit {
        layer,
        document: None,
        caret: end,
        anchor: start,
        session: "plain-paste-session".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
}
fn text(app: &PhotocraftApp, id: u64) -> &photocraft_doc::TextLayer {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("text") };
    t
}
fn paste(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, PASTE_PLAIN, json!({})).unwrap();
}

fn style_at(app: &PhotocraftApp, id: u64, character: usize) -> photocraft_doc::text::CharStyle {
    let t = text(app, id);
    let byte = t.text.char_indices().nth(character).map(|(at, _)| at).unwrap();
    let mut offset = 0;
    t.char_runs()
        .into_iter()
        .find_map(|run| {
            let start = offset;
            offset += run.len;
            (start <= byte && byte < offset).then_some(run.style)
        })
        .unwrap()
}

/// Queue a genuinely changed framework box, as the canvas does before `type_transform::finish` commits it.
fn changed_box(app: &mut PhotocraftApp, id: u64) -> photocraft_geom::Affine {
    use craft::behavior::geometry::quad::BoxState;
    use craft::draw::ui::transform::TransformSession;
    app.ui.tool = crate::state::Tool::Type;
    let frame = crate::type_transform::frame(app).unwrap();
    let original = text(app, id).transform;
    let changed = photocraft_geom::Affine::translate(20.0, 10.0).mul(&original);
    let quad = crate::type_transform::quad_of(frame.rect, &changed).unwrap();
    let st = app.session.active().unwrap();
    app.ui.type_transform = Some(crate::state::TypeTransform {
        document: st.doc.id.0,
        revision: st.revision,
        original,
        session: TransformSession::with_state(frame.rect, BoxState::new(quad, frame.state.pivot)),
        from_reach: false,
    });
    assert_ne!(crate::type_transform::current_transform(app, LayerId(id)).unwrap(), original);
    changed
}

#[test]
fn paste_without_formatting_keeps_pending_style_when_finishing_a_changed_box() {
    let mut app = app(Some("X"));
    let id = create(&mut app, "World");
    select(&mut app, id, 2, 2);
    assert!(set_font(&mut app, &json!({"font":"Arial","size":48,"weight":700})));
    let expected = pending(&app).unwrap().style.clone();
    let transform = changed_box(&mut app, id);
    let revision = app.session.active().unwrap().revision;
    assert!(pending(&app).is_some(), "the live box has not advanced the revision yet");
    paste(&mut app);
    assert!(app.ui.type_transform.is_none(), "paste finishes the real transform session");
    assert!(app.session.active().unwrap().revision > revision);
    for (actual, expected) in text(&app, id).transform.m.into_iter().zip(transform.m) {
        assert!((actual - expected).abs() < 1e-6, "the changed box committed");
    }
    assert_eq!(text(&app, id).text, "WoXrld");
    assert_eq!(style_at(&app, id, 2), expected);
    assert_eq!(pending(&app).unwrap().style, expected);
    super::super::host::type_text(&mut app, "Z");
    assert_eq!(text(&app, id).text, "WoXZrld");
    assert_eq!(style_at(&app, id, 3), expected);
}

#[test]
fn paste_without_formatting_does_not_revive_stale_pending_style_after_a_changed_box() {
    for stale in ["document", "layer", "session", "caret", "revision"] {
        let mut app = app(Some("X"));
        let id = create(&mut app, "World");
        select(&mut app, id, 2, 2);
        let original = style_at(&app, id, 1);
        assert!(set_font(&mut app, &json!({"font":"Arial","size":48})));
        let p = app.ui.type_insertion_style.as_mut().unwrap();
        match stale {
            "document" => p.document += 1,
            "layer" => p.layer += 1,
            "session" => p.session.push_str("-stale"),
            "caret" => p.caret += 1,
            _ => p.revision += 1,
        }
        changed_box(&mut app, id);
        assert!(pending(&app).is_none(), "{stale}");
        let revision = app.session.active().unwrap().revision;
        paste(&mut app);
        assert!(app.session.active().unwrap().revision > revision, "{stale}: the box committed");
        assert_eq!(style_at(&app, id, 2), original, "{stale}");
        assert!(app.ui.type_insertion_style.is_none(), "{stale}");
        super::super::host::type_text(&mut app, "Z");
        assert_eq!(style_at(&app, id, 3), original, "{stale}: following typing");
    }
}

#[test]
fn paste_without_formatting_preserves_imported_metrics_with_a_pending_font() {
    let mut app = app(Some("X"));
    let id = create(&mut app, "World");
    // Simulate the authored size and shift an importer can supply without going through type.edit.
    let state = app.session.active_mut().unwrap();
    let layer = Arc::make_mut(state.doc_mut()).layer_mut(LayerId(id)).unwrap();
    let LayerContent::Text(layer) = &mut layer.content else { panic!("text layer") };
    photocraft_engine::type_cmds::style_range(layer, 0, 5, &|style| {
        style.size_pt = 1500.0;
        style.baseline_shift_pt = 6000.0;
    });
    select(&mut app, id, 2, 2);
    assert!(set_font(&mut app, &json!({"font":"Arial"})));
    let chosen = pending(&app).unwrap();
    assert!(!chosen.size_explicit && !chosen.baseline_shift_explicit);
    let style = chosen.style.clone();
    assert_eq!((style.size_pt, style.baseline_shift_pt), (1500.0, 6000.0));
    paste(&mut app);
    assert_eq!(text(&app, id).text, "WoXrld");
    assert_eq!(style_at(&app, id, 2), style);
}

#[test]
fn paste_without_formatting_keeps_the_pending_style_when_the_command_fails_after_finishing_a_box() {
    let mut app = app(Some("X"));
    let id = create(&mut app, "World");
    select(&mut app, id, 2, 2);
    assert!(set_font(&mut app, &json!({"font":"Arial","size":48})));
    // Force the engine to reject the paste after preflight and the box commit.
    app.ui.type_insertion_style.as_mut().unwrap().style.size_pt = 1500.0;
    let style = pending(&app).unwrap().style.clone();
    changed_box(&mut app, id);
    let revision = app.session.active().unwrap().revision;
    let error = plain_paste(&mut app).unwrap_err();
    assert!(error.contains("1296"), "{error}");
    assert!(app.session.active().unwrap().revision > revision, "the box advanced the revision");
    assert_eq!(text(&app, id).text, "World");
    assert_eq!(pending(&app).unwrap().style, style, "the failed paste did not clear the selected typing style");
}

#[test]
fn paste_without_formatting_pending_font_and_size_survive_paste_and_following_typed_text() {
    let mut app = app(Some("X\r\nY"));
    let id = create(&mut app, "WéD");
    let original = style_at(&app, id, 0);
    select(&mut app, id, 1, 1);
    assert!(set_font(&mut app, &json!({"font":"Arial","size":48,"weight":700,"italic":true})));
    let expected = pending(&app).unwrap().style.clone();
    assert_eq!(styles_at(&app).unwrap().0, expected, "the effective displayed caret style");
    assert_eq!(expected.font_family, "Arial");
    assert_eq!(expected.size_pt, 48.0);
    paste(&mut app);
    assert_eq!(text(&app, id).text, "WX\nYéD");
    assert_eq!(app.ui.text_edit.as_ref().unwrap().caret, 4, "CRLF is one stored character");
    for at in 1..4 {
        assert_eq!(style_at(&app, id, at), expected, "pasted character {at}");
    }
    assert_eq!(pending(&app).unwrap().style, expected, "pending style follows the new caret and revision");
    super::super::host::type_text(&mut app, "Z");
    assert_eq!(text(&app, id).text, "WX\nYZéD");
    assert_eq!(style_at(&app, id, 4), expected, "following typed text keeps the chosen style");
    assert_eq!(style_at(&app, id, 0), original);
    assert_eq!(style_at(&app, id, 5), original, "following original text is untouched");
}

#[test]
fn paste_without_formatting_keyboard_pending_baseline_survives_paste_and_following_typing() {
    for (key, shift) in [(egui::Key::ArrowUp, 1.0), (egui::Key::ArrowDown, -1.0)] {
        let mut app = app(Some("X"));
        let id = create(&mut app, "World");
        let original = style_at(&app, id, 0);
        let ctx = app.ctx().clone();
        let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |_cc| app);
        h.run_steps(4);
        let ctx = h.ctx.clone();
        super::super::edit_active(h.state_mut(), &ctx).unwrap();
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (2, 2);
        h.run_steps(3);
        let before = h.state().session.active().unwrap().history.entries().len();
        h.key_press_modifiers(egui::Modifiers::SHIFT | egui::Modifiers::ALT, key);
        h.run_steps(2);
        let expected = pending(h.state()).unwrap().style.clone();
        assert_eq!(expected.baseline_shift_pt, shift);
        assert_eq!(text(h.state(), id).text, "World");
        assert_eq!(style_at(h.state(), id, 2), original, "the shortcut changes only the pending caret");
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), before);
        paste(h.state_mut());
        assert_eq!(text(h.state(), id).text, "WoXrld");
        assert_eq!(style_at(h.state(), id, 2), expected, "pasted text uses the pending shift");
        super::super::host::type_text(h.state_mut(), "Z");
        assert_eq!(text(h.state(), id).text, "WoXZrld");
        assert_eq!(style_at(h.state(), id, 3), expected, "following typed text keeps the same shift");
        assert_eq!(style_at(h.state(), id, 1), original);
        assert_eq!(style_at(h.state(), id, 4), original);
    }
}

#[test]
fn paste_without_formatting_rejects_overflowing_variations_atomically() {
    let mut app = app(None);
    let id = create(&mut app, "World");
    let original = text(&app, id).clone();
    let before = app.session.active().unwrap().history.entries().len();
    let revision = app.session.active().unwrap().revision;
    let error = app
        .session
        .execute(
            PASTE_PLAIN,
            json!({"layer":id,"start":1,"end":3,"text":"XY",
        "runs":[{"start":1,"end":2,"font":"Arial","size":48},
            {"start":2,"end":3,"variations":{"wght":1e100}}]}),
        )
        .unwrap_err();
    assert!(error.to_string().contains("must fit a finite 32-bit number"), "{error}");
    assert_eq!(text(&app, id), &original, "neither replacement nor the first valid style run is applied");
    assert_eq!(app.session.active().unwrap().history.entries().len(), before);
    assert_eq!(app.session.active().unwrap().revision, revision);
}

#[test]
fn paste_without_formatting_replaces_features_of_a_pasted_style_run_and_merges_others() {
    let mut app = app(None);
    let id = create(&mut app, "World");
    app.run("type.setStyle", json!({"layer":id,"range":[0,5],"features":{"onum":1}})).unwrap();
    assert_eq!(style_at(&app, id, 0).features.len(), 1);
    let plain = json!({"layer":id,"start":5,"end":5,"text":"X","runs":[{"start":5,"end":6,"features":{}}]});
    app.session.execute(PASTE_PLAIN, plain).unwrap();
    assert_eq!(style_at(&app, id, 5).features.len(), 1, "a run without a pasted style merges its keys");
    let pasted = json!({"layer":id,"start":6,"end":6,"text":"Y","runs":[{"start":6,"end":7,"features":{},"pastedStyle":{"features":[]}}]});
    app.session.execute(PASTE_PLAIN, pasted).unwrap();
    assert!(style_at(&app, id, 6).features.is_empty(), "a pasted style without features clears the inherited ones");
    let listed = json!({"layer":id,"start":7,"end":7,"text":"Z","runs":[{"start":7,"end":8,"pastedStyle":{"features":[{"tag":"ss01","value":1}],"variations":[{"axis":"wdth","value":80.0}]}}]});
    app.session.execute(PASTE_PLAIN, listed).unwrap();
    let style = style_at(&app, id, 7);
    assert_eq!(style.features.iter().map(|f| (f.tag.as_str(), f.value)).collect::<Vec<_>>(), [("ss01", 1)], "listed features are applied");
    assert_eq!(style.variations.iter().map(|v| (v.axis.as_str(), v.value)).collect::<Vec<_>>(), [("wdth", 80.0)], "listed axes are applied");
    let before = text(&app, id).clone();
    let bad = json!({"layer":id,"start":8,"end":8,"text":"W","runs":[{"start":8,"end":9,"pastedStyle":{"features":"onum"}}]});
    assert!(app.session.execute(PASTE_PLAIN, bad).is_err());
    assert_eq!(text(&app, id), &before, "a malformed pasted style changes nothing");
}

#[test]
fn paste_without_formatting_range_ignores_stale_pending_caret_style() {
    let mut app = app(Some("X"));
    let id = create(&mut app, "World");
    let original = style_at(&app, id, 0);
    select(&mut app, id, 2, 2);
    assert!(set_font(&mut app, &json!({"font":"Arial","size":48})));
    select(&mut app, id, 1, 4);
    assert!(pending(&app).is_none());
    paste(&mut app);
    assert_eq!(text(&app, id).text, "WXd");
    assert_eq!(style_at(&app, id, 1), original);
    assert!(app.ui.type_insertion_style.is_none());
}

#[test]
fn paste_without_formatting_rejects_invalid_pending_runs_before_mutation() {
    let mut app = app(None);
    let id = create(&mut app, "World");
    let before = app.session.active().unwrap().history.entries().len();
    for runs in [
        json!(false),
        json!([{"start":0,"end":2}]),
        json!([{"start":1,"end":2,"size":-1}]),
        json!([{"start":"bad","end":2}]),
        json!([{"start":1,"end":2,"font":"Arial"},{"start":1,"end":3}]),
    ] {
        assert!(app.session.execute(PASTE_PLAIN, json!({"layer":id,"start":1,"end":1,"text":"X","runs":runs})).is_err());
        assert_eq!(text(&app, id).text, "World");
        assert_eq!(app.session.active().unwrap().history.entries().len(), before);
    }
}

#[test]
fn paste_without_formatting_app_menu_preserves_target_style_and_session_history() {
    let mut app = app(Some("Hello"));
    let id = create(&mut app, "World");
    let expected = text(&app, id).char_runs()[0].style.clone();
    select(&mut app, id, 5, 5);
    let before = app.session.active().unwrap().history.entries().len();
    assert!(crate::menus::is_enabled(&app, PASTE_PLAIN));
    paste(&mut app);
    assert_eq!(text(&app, id).text, "WorldHello");
    assert_eq!(text(&app, id).char_runs().len(), 1);
    assert_eq!(text(&app, id).char_runs()[0].style, expected);
    assert_eq!(plain_paste_undo_label(&app), Some("Undo Paste Text with no Formatting"));
    assert!(crate::menus::menu_rows(&app).iter().any(|row| row.command.id == "edit.undo" && row.label == "Undo Paste Text with no Formatting"));
    paste(&mut app);
    assert_eq!(app.session.active().unwrap().history.entries().len(), before + 1);
    super::super::commit(&mut app);
    assert_eq!(plain_paste_undo_label(&app), None);
    assert_eq!(app.session.active().unwrap().history.entries().len(), before + 1);
    assert!(app.session.undo());
    assert_eq!(text(&app, id).text, "World");
}
#[test]
fn paste_without_formatting_engine_uses_first_selected_style_and_caret_boundaries() {
    for (start, end, expected_style, expected_text) in [(0, 0, 0, "XabéD"), (2, 2, 0, "abXéD"), (2, 4, 1, "abX"), (1, 4, 0, "aX")] {
        let mut app = app(None);
        let id = create(&mut app, "abéD");
        app.run(
            "type.edit",
            json!({"layer":id,"runs":[{"start":2,"end":4,"font":"Arial","weight":700,"size":48,"color":"#ff0000","tracking":200,"underline":true}]}),
        )
        .unwrap();
        let expected = text(&app, id).char_runs()[expected_style].style.clone();
        let reply = app.session.execute(PASTE_PLAIN, json!({"layer":id,"start":start,"end":end,"text":"X"})).unwrap();
        assert_eq!(reply["caret"], start + 1);
        assert_eq!(text(&app, id).text, expected_text);
        if start == 1 && end == 4 {
            assert_eq!(text(&app, id).char_runs().len(), 1, "mixed replacement merges into the first selected style");
        }
        let mut offset = 0;
        let style = text(&app, id)
            .char_runs()
            .into_iter()
            .find_map(|run| {
                let at = offset;
                offset += run.len;
                (at <= start && start < offset).then_some(run.style)
            })
            .unwrap();
        assert_eq!(style, expected, "{start}..{end}");
    }
}
#[test]
fn paste_without_formatting_enablement_and_invalid_input_do_not_mutate() {
    let mut app = app(Some("text"));
    assert!(!crate::menus::is_enabled(&app, PASTE_PLAIN));
    let id = create(&mut app, "World");
    select(&mut app, id, 0, 5);
    app.services.clipboard_has_text = Some(Box::new(|| false));
    crate::menus::forget_clipboard_kinds(app.ctx());
    app.services.clipboard_get_text = Some(Box::new(|| Ok(None)));
    assert!(!crate::menus::is_enabled(&app, PASTE_PLAIN));
    let before = app.session.active().unwrap().history.entries().len();
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, PASTE_PLAIN, json!({})).is_err());
    for params in [json!({}), json!({"start":5,"end":2,"text":"X"}), json!({"start":0,"end":100,"text":"X"})] {
        assert!(app.session.execute(PASTE_PLAIN, params).is_err());
    }
    assert_eq!(text(&app, id).text, "World");
    assert_eq!(app.session.active().unwrap().history.entries().len(), before);
}
#[test]
fn paste_without_formatting_menu_does_not_read_the_clipboard_until_invoked() {
    let mut app = app(Some("plain"));
    let id = create(&mut app, "World");
    select(&mut app, id, 5, 5);
    let reads = Rc::new(Cell::new(0));
    let called = Rc::clone(&reads);
    app.services.clipboard_get_text = Some(Box::new(move || {
        called.set(called.get() + 1);
        Ok(Some("plain".into()))
    }));
    for _ in 0..3 {
        assert!(crate::menus::is_enabled(&app, PASTE_PLAIN));
    }
    assert_eq!(reads.get(), 0);
    paste(&mut app);
    assert_eq!(reads.get(), 1);
}
#[test]
fn paste_without_formatting_runtime_clipboard_fallback_uses_a_mock_host() {
    use craft::platform::clipboard::{Clipboard, MemoryClipboard};
    use craft::ui::runtime::{
        InstallSpec,
        commands::{ClipItem, ClipboardHandle},
    };
    let ctx = egui::Context::default();
    craft::ui::install(
        &ctx,
        InstallSpec::new(craft::host::target::ShellInfo::default(), Arc::new(craft::window::system::NoWindows))
            .clipboard(Clipboard::new(MemoryClipboard::default())),
    )
    .unwrap();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::default());
    let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.sync_views();
    let id = create(&mut app, "World");
    select(&mut app, id, 5, 5);
    ClipboardHandle::of(app.ctx()).put(&[ClipItem::Html("<b>Hello</b>".into()), ClipItem::Text("Hello".into())]);
    assert!(crate::menus::is_enabled(&app, PASTE_PLAIN));
    paste(&mut app);
    assert_eq!(text(&app, id).text, "WorldHello");
    ClipboardHandle::of(app.ctx()).put(&[ClipItem::Image(Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::BLACK)))]);
    assert!(!crate::menus::is_enabled(&app, PASTE_PLAIN), "image-only clipboard is unavailable");
    ClipboardHandle::of(app.ctx()).put(&[]);
    assert!(!crate::menus::is_enabled(&app, PASTE_PLAIN), "empty clipboard is unavailable");
}

#[test]
fn paste_without_formatting_new_placeholder_keeps_tool_style_and_auto_name() {
    let mut app = app(Some("Hello"));
    let id = app
        .run("type.create", json!({"text":"Lorem Ipsum","font":"Times New Roman","size":24,"color":"#0000ff","coalesce":"plain-paste-session"}))
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    let style = text(&app, id).char_runs()[0].style.clone();
    select(&mut app, id, 0, 11);
    app.ui.text_edit.as_mut().unwrap().created = true;
    let before = app.session.active().unwrap().history.entries().len();
    paste(&mut app);
    assert_eq!(text(&app, id).text, "Hello");
    assert_eq!(text(&app, id).char_runs()[0].style, style);
    assert_eq!(app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().name, "Hello");
    super::super::commit(&mut app);
    assert_eq!(app.session.active().unwrap().history.entries().len(), before);
}
