//! #12078: while a Horizontal or Vertical Type Mask is edited, the layer active before the click
//! stays active (the tab title and Properties follow it) and the Layers panel is disabled; commit
//! and cancel leave that layer active, and the edit does not end just because its hidden working
//! layer is not the active one. The Type tool's new text layer still becomes active.

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::mask_replace_selection_tests::{bounds, click, new_app, selection};
use crate::PhotocraftApp;
use crate::state::Tool;

const MASKS: [Tool; 2] = [Tool::HorizontalTypeMask, Tool::VerticalTypeMask];

/// [`new_app`] with a pixel layer "Pix" active above the Background and `tool` in hand.
fn pix(tool: Tool) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = new_app();
    let id = LayerId(app.run("layer.new.layer", json!({"name": "Pix"})).unwrap()["layer"].as_u64().unwrap());
    app.ui.tool = tool;
    (app, id)
}

/// The active layer, the selected layers and the layer count.
fn layers(app: &PhotocraftApp) -> (Option<LayerId>, Vec<LayerId>, usize) {
    let st = app.session.active().unwrap();
    (st.active_layer, st.selected_layers().to_vec(), st.doc.layers.len())
}

/// A mask started on the canvas with "MASK" typed, as the frame then checks it.
fn masking(tool: Tool) -> (Box<PhotocraftApp>, LayerId) {
    let (mut app, id) = pix(tool);
    click(&mut app, 100.0, 200.0, Modifiers::NONE);
    super::host::type_text(&mut app, "MASK");
    super::end_if_left(&mut app);
    (app, id)
}

#[test]
fn a_mask_edit_keeps_the_layer_active_before_the_click() {
    for tool in MASKS {
        let (app, id) = masking(tool);
        let ed = app.ui.text_edit.as_ref().unwrap_or_else(|| panic!("{tool:?}: the edit outlives the frame"));
        assert!(ed.mask && ed.layer != id.0, "{tool:?}");
        let (active, selected, _) = layers(&app);
        assert_eq!((active, selected), (Some(id), vec![id]), "{tool:?}: Pix stays active");
        let title = crate::canvas::tabs::tab_title_at(&app, 0, 100.0);
        assert!(title.contains("(Pix, ") && !title.contains("MASK"), "{tool:?}: {title}");
    }
}

#[test]
fn commit_and_cancel_leave_the_same_layer_active() {
    for tool in MASKS {
        for commit in [true, false] {
            let (mut app, id) = masking(tool);
            if commit {
                super::commit(&mut app)
            } else {
                super::cancel(&mut app)
            }
            assert!(app.ui.text_edit.is_none(), "{tool:?}, commit={commit}");
            assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}, commit={commit}: Pix active, no layer left behind");
            let text = bounds(&selection(&app)).is_some_and(|r| r.x1 < 600);
            assert_eq!(text, commit, "{tool:?}, commit={commit}: the glyphs are selected only on commit");
        }
    }
}

/// The whole window over `app`, with the Layers and Properties panels.
fn window(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).with_context(ctx).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        app
    });
    h.run_steps(8);
    h
}

#[test]
fn properties_shows_the_layer_active_before_the_click() {
    for tool in MASKS {
        let (app, _) = masking(tool);
        let h = window(app);
        assert!(h.query_all_by_label("MASK").next().is_none(), "{tool:?}: Properties is not headed by the working layer");
        // The Layers panel names "Pix" in its row; the Properties header is the other node.
        let pix: Vec<_> = h.query_all_by_label("Pix").map(|n| n.accesskit_node().role()).collect();
        assert!(pix.iter().any(|r| *r != egui::accesskit::Role::TreeItem), "{tool:?}: Properties is headed by Pix: {pix:?}");
    }
}

#[test]
fn the_layers_panel_is_disabled_while_a_mask_is_edited() {
    for tool in MASKS {
        let (app, id) = masking(tool);
        let mut h = window(app);
        let row = |h: &Harness<'static, Box<PhotocraftApp>>, name: &str| {
            h.query_all_by_label(name).find(|n| n.accesskit_node().role() == egui::accesskit::Role::TreeItem).map(|n| n.accesskit_node().is_disabled())
        };
        assert_eq!(row(&h, "Pix"), Some(true), "{tool:?}: the rows are greyed");
        let at = crate::layers_panel_nodes::row(&h, "Background").center();
        crate::layers_panel_nodes::click(&mut h, at, Modifiers::NONE);
        let app = h.state();
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{tool:?}: a row click does not end the mask");
        assert_eq!(layers(app).0, Some(id), "{tool:?}: nor selects the row");
    }
}

#[test]
fn the_type_tool_still_makes_its_new_layer_active() {
    for tool in [Tool::Type, Tool::VerticalType] {
        let (mut app, id) = pix(tool);
        click(&mut app, 100.0, 200.0, Modifiers::NONE);
        let ed = app.ui.text_edit.as_ref().unwrap_or_else(|| panic!("{tool:?}: new text"));
        assert!(!ed.mask && ed.layer != id.0, "{tool:?}");
        assert_eq!(layers(&app).0, Some(LayerId(ed.layer)), "{tool:?}: the new text layer is active");
    }
}

/// The bottom layer, below Pix.
fn background(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().doc.layers[0].id
}

/// Whether the selection is the typed glyphs rather than [`new_app`]'s rectangle at x 600.
fn glyphs_selected(app: &PhotocraftApp) -> bool {
    bounds(&selection(app)).is_some_and(|r| r.x1 < 600)
}

#[test]
fn choosing_another_layer_still_ends_the_mask() {
    // Switching to Background commits a populated mask as a glyph selection and rolls back an
    // empty mask. Background stays active in both cases. The vertical mask starts with placeholder
    // text (#29459), so the empty case deletes the placeholder first.
    for (tool, text, clear) in [(Tool::HorizontalTypeMask, "MASK", false), (Tool::VerticalTypeMask, "MASK", false), (Tool::VerticalTypeMask, "", true)] {
        let (mut app, _) = pix(tool);
        click(&mut app, 100.0, 200.0, Modifiers::NONE);
        if clear {
            crate::canvas::testing::frame(&mut app);
            crate::canvas::testing::key(&mut app, egui::Key::Backspace, Modifiers::NONE);
        }
        if !text.is_empty() {
            super::host::type_text(&mut app, text);
        }
        let bg = background(&app);
        app.run("layer.select", json!({"layer": bg.0})).unwrap();
        super::end_if_left(&mut app);
        assert!(app.ui.text_edit.is_none(), "{tool:?} {text:?}: the mask ends");
        assert_eq!(layers(&app), (Some(bg), vec![bg], 2), "{tool:?} {text:?}: Background stands, no working layer left");
        assert_eq!(glyphs_selected(&app), !text.is_empty(), "{tool:?} {text:?}");
        assert!(app.ui.type_mask_layer_changes.is_none(), "{tool:?} {text:?}");
    }
}

#[test]
fn undo_and_redo_of_a_committed_mask_keep_the_layer_active() {
    for tool in MASKS {
        let (mut app, id) = masking(tool);
        super::commit(&mut app);
        assert!(app.ui.type_mask_layer_changes.is_none(), "{tool:?}");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}: undo");
        assert!(bounds(&selection(&app)).is_some_and(|r| r.x0 >= 600), "{tool:?}: undo brings back the rectangle");
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}: redo");
        assert!(glyphs_selected(&app), "{tool:?}: redo selects the glyphs again");
    }
}

#[test]
fn warp_and_the_type_menu_work_on_the_mask_over_a_pixel_layer() {
    for tool in MASKS {
        let (mut app, _) = masking(tool);
        let working = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        for id in ["type.warpText", "type.antiAlias.sharp", "type.orientation.vertical", "type.increaseSize", "type.decreaseSizeMore"] {
            assert!(crate::menus::is_enabled(&app, id), "{tool:?}: {id}");
        }
        let dialog = crate::filter_dialog::open(&mut app, "type.warpText").expect("Warp Text opens");
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, dialog, "style", json!("arc")).unwrap();
        PhotocraftApp::setup_context(&ctx, Default::default());
        crate::dialogs::testing::confirm(&mut app, dialog).expect("OK is accepted");
        for _ in 0..3 {
            crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
        }
        let st = app.session.active().unwrap();
        assert!(super::text_layer(&st.doc, working).is_some_and(|t| t.warp.is_some()), "{tool:?}: the working layer is warped");
    }
}

#[test]
fn cancel_after_editing_the_kept_layer_removes_the_working_layer_and_keeps_the_edit() {
    for tool in MASKS {
        let (mut app, id) = masking(tool);
        // Properties edits the layer that stayed active, which ends the mask's history run.
        app.run("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        super::cancel(&mut app);
        assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}: Pix active, no working layer left behind");
        let opacity = app.session.active().unwrap().doc.layer(id).unwrap().opacity;
        assert!((opacity - 0.5).abs() < 1e-6, "{tool:?}: the Properties edit stays: {opacity}");
    }
}

/// Typing after that edit puts mask steps above it again; Cancel still keeps the edit and removes
/// only the working layer.
#[test]
fn cancel_after_typing_past_an_edit_of_the_kept_layer_keeps_the_edit() {
    for tool in MASKS {
        let (mut app, id) = masking(tool);
        app.run("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        super::host::type_text(&mut app, "MORE");
        super::end_if_left(&mut app);
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{tool:?}: the mask is still edited");
        super::cancel(&mut app);
        assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}: Pix active, no working layer left behind");
        let opacity = app.session.active().unwrap().doc.layer(id).unwrap().opacity;
        assert!((opacity - 0.5).abs() < 1e-6, "{tool:?}: the Properties edit stays: {opacity}");
    }
}

#[test]
fn committing_an_empty_mask_after_editing_the_kept_layer_removes_the_working_layer() {
    for tool in MASKS {
        let (mut app, id) = pix(tool);
        click(&mut app, 100.0, 200.0, Modifiers::NONE);
        super::end_if_left(&mut app);
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{tool:?}: an empty mask is being edited");
        // Properties edits the layer that stayed active, which ends the mask's history run.
        app.run("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        super::commit(&mut app);
        assert_eq!(layers(&app), (Some(id), vec![id], 2), "{tool:?}: Pix active, no working layer left behind");
        let opacity = app.session.active().unwrap().doc.layer(id).unwrap().opacity;
        assert!((opacity - 0.5).abs() < 1e-6, "{tool:?}: the Properties edit stays: {opacity}");
    }
}

#[test]
fn cancel_in_another_document_leaves_its_layer_with_the_same_id() {
    for tool in MASKS {
        let (mut app, id) = masking(tool);
        app.run("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        let working = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        // A file opened with persisted ids, made active before the edit is checked again.
        let copy = (*app.session.active().unwrap().doc).clone();
        app.session.add_document(copy, None);
        super::cancel(&mut app);
        assert!(app.session.active().unwrap().doc.layer(working).is_some(), "{tool:?}: the other document keeps its layer");
    }
}

#[test]
fn mask_start_and_finish_preserve_a_multiple_layer_selection_and_anchor() {
    for tool in MASKS {
        for commit in [true, false] {
            let (mut app, pix) = pix(tool);
            let background = background(&app);
            let selected = [background, pix];
            app.session.restore_layer_selection(Some(pix), &selected, Some(background)).unwrap();
            click(&mut app, 100.0, 200.0, Modifiers::NONE);
            super::host::type_text(&mut app, "MASK");
            super::end_if_left(&mut app);
            assert_eq!(layers(&app).0, Some(pix));
            assert_eq!(layers(&app).1, selected);
            assert_eq!(app.session.active().unwrap().layer_anchor, Some(background));
            if commit {
                super::commit(&mut app)
            } else {
                super::cancel(&mut app)
            }
            assert_eq!(layers(&app), (Some(pix), selected.to_vec(), 2));
            assert_eq!(app.session.active().unwrap().layer_anchor, Some(background));
        }
    }
}

#[test]
fn cancel_keeps_a_later_layer_choice_and_removes_only_the_worker() {
    for tool in MASKS {
        let (mut app, _) = masking(tool);
        let background = background(&app);
        let worker = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        app.run("layer.select", json!({"layer": background.0})).unwrap();
        super::cancel(&mut app);
        assert_eq!(layers(&app), (Some(background), vec![background], 2));
        assert!(app.session.active().unwrap().doc.layer(worker).is_none());
    }
}

#[test]
fn layers_memo_key_tracks_mask_editing_without_a_document_mutation() {
    for tool in MASKS {
        let (mut app, _) = masking(tool);
        let revision = app.session.active().unwrap().revision;
        let commands = app.commands_run;
        let disabled = crate::panels::region_versions::panel(&app, "layers");
        let edit = app.ui.text_edit.take();
        let enabled = crate::panels::region_versions::panel(&app, "layers");
        assert_ne!(disabled, enabled, "ending the mask invalidates the disabled panel replay");
        app.ui.text_edit = edit;
        assert_eq!(crate::panels::region_versions::panel(&app, "layers"), disabled);
        assert_eq!(app.session.active().unwrap().revision, revision);
        assert_eq!(app.commands_run, commands);
    }
}

#[test]
fn default_info_queries_the_live_mask_without_selecting_or_editing_its_worker() {
    for tool in MASKS {
        let (mut app, original) = masking(tool);
        let worker = app.ui.text_edit.as_ref().unwrap().layer;
        let document = app.session.active().unwrap().doc.clone();
        let revision = app.session.active().unwrap().revision;
        let history = app.session.active().unwrap().history.entries();
        for params in [json!({}), json!(null), json!({"layer": null})] {
            let reply = app.run("type.info", params).unwrap();
            assert_eq!(reply["layer"], worker, "{tool:?}: default query names the editor");
            assert_eq!(reply["text"], "MASK");
            assert_eq!(app.session.active().unwrap().active_layer, Some(original));
            assert!(std::sync::Arc::ptr_eq(&document, &app.session.active().unwrap().doc));
            assert_eq!(app.session.active().unwrap().revision, revision);
            assert_eq!(app.session.active().unwrap().history.entries(), history);
            assert!(app.ui.text_edit.as_ref().is_some_and(|edit| edit.mask));
        }
    }
}

#[test]
fn info_preserves_explicit_layer_selectors_during_a_mask_edit() {
    for tool in MASKS {
        let (mut app, original) = masking(tool);
        let worker = app.ui.text_edit.as_ref().unwrap().layer;
        let explicit = app.run("type.info", json!({"layer": worker})).unwrap();
        assert_eq!(explicit["layer"], worker);
        assert_eq!(explicit["text"], "MASK");
        for layer in [json!(original.0), json!("Pix"), json!({"name": "Pix"})] {
            let error = app.run("type.info", json!({"layer": layer})).unwrap_err();
            assert!(error.contains("not a type layer"), "{tool:?}: {error}");
            assert_eq!(app.session.active().unwrap().active_layer, Some(original));
            assert_eq!(app.ui.text_edit.as_ref().unwrap().layer, worker);
        }
        assert!(app.run("type.info", json!({"layer": true})).is_err(), "bad explicit selectors are not silently replaced");
    }
}

#[test]
fn default_info_cannot_redirect_to_a_mask_in_another_document() {
    for tool in MASKS {
        let (mut app, _) = masking(tool);
        let worker = app.ui.text_edit.as_ref().unwrap().layer;
        let other = photocraft_doc::Document::with_background(
            "Other",
            photocraft_geom::Size::new(10, 10),
            photocraft_doc::ColorMode::Rgb,
            photocraft_doc::SampleType::U8,
            photocraft_doc::Color::rgb(1.0, 1.0, 1.0),
        );
        app.session.add_document(other, None);
        let other = app.session.active().unwrap().doc.clone();
        assert!(app.run("type.info", json!({})).unwrap_err().contains("not a type layer"));
        assert!(std::sync::Arc::ptr_eq(&other, &app.session.active().unwrap().doc));
        assert_eq!(app.ui.text_edit.as_ref().unwrap().layer, worker);
    }
}

#[test]
fn default_info_does_not_revive_a_mask_after_the_layer_choice_changed() {
    for tool in MASKS {
        let (mut app, original) = masking(tool);
        let background = background(&app);
        app.session.select_layer(background).unwrap();
        app.session.select_layer(original).unwrap();
        assert!(app.run("type.info", json!({})).unwrap_err().contains("not a type layer"));
        assert_eq!(app.session.active().unwrap().active_layer, Some(original));
    }
}
