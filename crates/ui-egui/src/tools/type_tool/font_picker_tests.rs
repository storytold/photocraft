//! The Type tool's family field: the options bar's `FontPicker`, the font state it edits, and the preview text.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// Frames a harness may take to settle: opening the list loads the rows' samples over several passes.
const SETTLE_STEPS: u64 = 64;

fn app_with_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    app
}

/// The options bar over `app`, on the app's own context.
fn bar_harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // The full app frame: the app takes the window's context on its first pass.
    Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        app
    })
}

/// Runs `h` until it settles, waiting in real time between rounds of passes. Two open family lists read their rows'
/// samples on background threads; on a busy machine a round of passes can end before the reads do, so a fixed count of
/// passes is not a bound on settling.
fn settle(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.run_ok().is_none() {
        assert!(std::time::Instant::now() < deadline, "the harness did not settle within 60 s");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn field<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    h.query_all_by_label("Font family").next().expect("the family field")
}

/// Opens the family field and types `name` into it.
fn type_family(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str) {
    field(h).click();
    h.run();
    field(h).type_text(name);
    h.run();
}

fn layer_font(app: &PhotocraftApp) -> String {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.font_family.clone(),
        _ => panic!("type layer"),
    }
}

#[test]
fn font_cycle_in_options_bar_edits_the_layer_and_can_be_undone() {
    let mut h = bar_harness(app_with_layer());
    h.run_steps(4);
    type_family(&mut h, "JetBrains");
    assert_eq!(layer_font(h.state()), "Inter", "typing creates no document edit");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(layer_font(h.state()), "JetBrains Mono");
    let steps = h.state().session.active().unwrap().history.entries().len();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(layer_font(h.state()), "Inter");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps - 1, "one pick is one undoable step");
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(layer_font(h.state()), "JetBrains Mono");
}

/// #2368: each Type > Font Preview Size choice draws the open family list's samples taller than the choice before
/// it, Extra Large and Huge too.
#[test]
fn each_font_preview_size_draws_a_taller_sample_than_the_size_before_it() {
    let shown: Vec<(&str, egui::Rect)> = ["small", "medium", "large", "extraLarge", "huge"]
        .into_iter()
        .map(|size| {
            let mut app = app_with_layer();
            let ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &ctx, &format!("type.fontPreviewSize.{size}"), json!({})).unwrap();
            let mut h = bar_harness(app);
            h.run_steps(4);
            field(&h).click();
            h.run();
            // A family row's sample is named "<family>: Sample". Rows scrolled out of the list have no area, so take
            // the tallest sample the list shows, whichever families the machine has.
            let sample = h
                .query_all_by_label_contains(": Sample")
                .filter(|n| n.accesskit_node().role() == Role::Label)
                .map(|n| n.rect())
                .max_by(|a, b| a.height().total_cmp(&b.height()))
                .unwrap_or_else(|| panic!("{size}: a family's sample in the open list"));
            (size, sample)
        })
        .collect();
    for ((smaller, smaller_sample), (larger, sample)) in shown.iter().zip(&shown[1..]) {
        assert!(sample.height() > smaller_sample.height(), "{larger}'s sample {sample:?} is taller than {smaller}'s {smaller_sample:?}");
    }
}

#[test]
fn hovering_a_font_previews_the_same_face_as_committing_to_the_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"text": "abcdef", "font": "JetBrains Mono", "fontStyle": "Outline", "size": 18})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let runs = |doc: &photocraft_doc::Document| {
        let photocraft_doc::LayerContent::Text(text) = &doc.layer(layer).unwrap().content else {
            panic!("type layer");
        };
        text.char_runs()
    };
    let original = runs(&app.session.active().unwrap().doc);
    assert_eq!(original[0].style.font_style, "Outline");
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: layer.0,
        document: None,
        caret: 5,
        anchor: 3,
        session: "font-preview-test".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });

    crate::type_font_preview::set(&mut app, "Inter".into());
    let (preview, _) = crate::type_font_preview::display_doc(&mut app, 0).expect("preview document");
    let previewed = runs(&preview);
    assert_eq!(previewed.iter().map(|run| run.len).collect::<Vec<_>>(), [3, 2, 1]);
    assert_eq!(previewed[0].style, original[0].style);
    assert_eq!(previewed[1].style.postscript_name.as_deref(), Some("Inter-Regular"));
    assert!(previewed[1].style.font_style.is_empty());
    assert_eq!(previewed[2].style, original[0].style);
    assert_eq!(runs(&app.session.active().unwrap().doc), original);

    app.run("type.setStyle", json!({"layer": layer.0, "range": [3, 5], "font": "Inter"})).unwrap();
    assert_eq!(previewed, runs(&app.session.active().unwrap().doc));
}

/// A star goes to the engine's preferences library; a changed recent list lands in `UiState.recent_fonts`, capped
/// by the preference; the next pass's state starts from what was stored.
#[test]
fn a_clicked_star_is_saved_to_the_preferences_library() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let mut state = crate::type_tool::font_state(&app);
    state.settings.set_favorite("Bebas Neue", true);
    state.settings.note_recent("Arial");
    crate::type_tool::finish_font_state(&mut app, state);
    assert_eq!(app.session.prefs().type_.favorite_fonts, ["Bebas Neue"]);
    assert_eq!(app.ui.recent_fonts, ["Arial"]);
    let next = crate::type_tool::font_state(&app);
    assert_eq!(next.settings.favorites, ["Bebas Neue"]);
    assert_eq!(next.settings.recent, ["Arial"]);

    let mut state = crate::type_tool::font_state(&app);
    state.settings.set_favorite("Bebas Neue", false);
    crate::type_tool::finish_font_state(&mut app, state);
    assert!(app.session.prefs().type_.favorite_fonts.is_empty(), "un-starring removes the favourite");

    app.run("prefs.set", json!({"path": "type.recentFonts", "value": 1})).unwrap();
    let mut state = crate::type_tool::font_state(&app);
    state.settings.note_recent("Zeta");
    crate::type_tool::finish_font_state(&mut app, state);
    assert_eq!(app.ui.recent_fonts.len(), 1, "the recent list is capped at once");
}

#[test]
fn the_preview_sets_the_type_layers_text_or_the_selection_being_typed() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assert_eq!(super::preview_text(&app), None, "no document");
    app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
    let id = app.run("type.create", serde_json::json!({"text": "Hello\rworld  ", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", serde_json::json!({"id": id})).ok();
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id,
        document: None,
        caret: 0,
        anchor: 0,
        session: "s".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    assert_eq!(super::preview_text(&app).as_deref(), Some("Hello world"), "the whole text, on one line");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.anchor = 6;
        ed.caret = 11;
    }
    assert_eq!(super::preview_text(&app).as_deref(), Some("world"), "only the selection while typing");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.anchor = 50;
        ed.caret = 400;
    }
    assert_eq!(super::preview_text(&app), None, "an out-of-range selection is blank, not a panic");
}

/// #5152: with the Character panel's picker also shown, the open picker previews and the closed one never clears it.
#[test]
fn options_bar_hover_previews_with_the_character_picker_also_shown() {
    use photocraft_doc::LayerContent;

    let theme = crate::theme::AppTheme::pro();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.ui.theme = theme;
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    });
    h.run_steps(8);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let font = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        let LayerContent::Text(t) = &shown.layer(layer).unwrap().content else { panic!("type layer") };
        t.char_runs()[0].style.font_family.clone()
    };
    assert_eq!(h.query_all_by_label("Font family").count(), 2, "options bar and Character section both show the font picker");
    h.query_all_by_label("Font family").next().unwrap().click();
    h.run();
    h.query_all_by_label("Font family").next().unwrap().type_text("JetBrains Mono");
    h.run();
    // The search lists the family's faces as "Family Style" rows (#17345).
    h.get_by_role_and_label(Role::ListBoxOption, "JetBrains Mono Regular").hover();
    h.run();
    assert_eq!(font(&mut h), "JetBrains Mono");
    h.query_all_by_label("Font family").next().unwrap().hover();
    h.run();
    assert_eq!(font(&mut h), "Inter", "leaving the row restores the committed font");
    let _ = Role::ComboBox;
}

/// #23896: hiding the options bar while a font is hovered in its list ends the canvas preview and
/// never resurrects it when the bar returns.
#[test]
fn hiding_options_bar_ends_hovered_font_preview_without_resurrecting() {
    use photocraft_doc::LayerContent;

    let theme = crate::theme::AppTheme::pro();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.ui.theme = theme;
        app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 28, "x": 20, "y": 60})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        super::edit_active(&mut app, &cc.egui_ctx).unwrap();
        if let Some(ed) = app.ui.text_edit.as_mut() {
            ed.anchor = 0;
            ed.caret = 6;
        }
        app.sync_views();
        app
    });
    h.run_steps(8);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let shown_font = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        let LayerContent::Text(t) = &shown.layer(layer).unwrap().content else { panic!("type layer") };
        t.char_runs()[0].style.font_family.clone()
    };
    let rendered_pixels = |h: &mut Harness<'static, Box<PhotocraftApp>>| -> Vec<f32> {
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        photocraft_compose::composite_to_surface(&shown, shown.bounds(), photocraft_doc::PixelFormat::RGBA8, None).try_read_region(shown.bounds()).unwrap()
    };

    let committed_pixels = rendered_pixels(&mut h);
    assert_eq!(shown_font(&mut h), "Inter");

    // Pick the options-bar font field (highest on screen).
    let options_field = h.query_all_by_label("Font family").min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).expect("options bar font field");
    options_field.click();
    h.run();
    h.query_all_by_label("Font family").min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).unwrap().type_text("JetBrains Mono");
    h.run();
    // The search lists the family's faces as "Family Style" rows (#17345).
    h.get_by_role_and_label(Role::ListBoxOption, "JetBrains Mono Regular").hover();
    h.run();
    assert_eq!(shown_font(&mut h), "JetBrains Mono", "hover previews the family");
    assert_ne!(rendered_pixels(&mut h), committed_pixels, "the rendered canvas changes for the previewed font");

    // Hide the options bar through the window command while the preview is active.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.toggle.options", json!({})).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.panels.options_bar, "options bar is hidden");
    assert_eq!(shown_font(&mut h), "Inter", "hiding the options bar ends its font preview");
    assert_eq!(crate::type_font_preview::canvas_key(h.state()), None, "canvas key drops the ended preview");
    assert_eq!(rendered_pixels(&mut h), committed_pixels, "canvas pixels return to the committed font");
    assert!(h.state().ui.text_edit.is_some(), "text edit session stays open");

    // Showing the options bar again must not resurrect the stale hovered preview.
    crate::menus::invoke(h.state_mut(), &ctx, "window.toggle.options", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.panels.options_bar, "options bar returns");
    assert_eq!(shown_font(&mut h), "Inter", "reopening the options bar does not resurrect the old preview");
    assert_eq!(rendered_pixels(&mut h), committed_pixels);
}

/// #23896 / #5152: hiding the options bar leaves a preview owned by the Properties or Character
/// panel intact, and hiding that owning panel ends its preview without resurrecting it.
#[test]
fn hiding_a_panel_ends_only_the_font_preview_it_owns() {
    use photocraft_doc::LayerContent;

    for (panel_id, open_panel) in [("properties", false), ("character", true)] {
        let theme = crate::theme::AppTheme::pro();
        let mut h = Harness::builder().with_size(vec2(1600.0, 1200.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
            app.ui.theme = theme;
            app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
            app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 28, "x": 20, "y": 60})).unwrap();
            app.ui.tool = crate::state::Tool::Type;
            for other in ["color", "swatches", "gradients", "patterns", "layers", "channels", "paths"] {
                let _ = crate::panel_docking::show_panel(&mut app, other, Some(false));
            }
            if open_panel {
                for other in ["properties", "adjustments"] {
                    let _ = crate::panel_docking::show_panel(&mut app, other, Some(false));
                }
                crate::panel_docking::show_panel(&mut app, panel_id, Some(true)).unwrap();
            }
            app.sync_views();
            app
        });
        h.run_steps(8);
        let layer = h.state().session.active().unwrap().active_layer.unwrap();
        let shown_font = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
            let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
            let LayerContent::Text(t) = &shown.layer(layer).unwrap().content else { panic!("type layer") };
            t.char_runs()[0].style.font_family.clone()
        };

        // Pick the panel's font field (lower on screen than the options bar).
        assert_eq!(h.query_all_by_label("Font family").count(), 2, "{panel_id}: options bar and panel both show Font family");
        fn panel_field<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
            h.query_all_by_label("Font family").max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).expect("panel font field")
        }
        // Move the keyboard lead in the panel's font list so shifting the dock when the options bar
        // hides does not move a hovered row out from under the pointer.
        panel_field(&h).click();
        settle(&mut h);
        h.key_press(egui::Key::ArrowDown);
        settle(&mut h);
        if shown_font(&mut h) == "Inter" {
            h.key_press(egui::Key::ArrowDown);
            settle(&mut h);
        }
        let previewed = shown_font(&mut h);
        assert_ne!(previewed, "Inter", "{panel_id}: keyboard lead in panel previews another font");

        // Hiding the options bar must not disturb a preview owned by the panel (#5152).
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "window.toggle.options", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(shown_font(&mut h), previewed, "{panel_id}: hiding the options bar keeps the panel's preview");

        // Hiding the owning panel ends the preview and reopening it does not resurrect it.
        crate::panel_docking::show_panel(h.state_mut(), panel_id, Some(false)).unwrap();
        h.run_steps(4);
        assert_eq!(shown_font(&mut h), "Inter", "{panel_id}: hiding the owning panel ends its preview");
        crate::panel_docking::show_panel(h.state_mut(), panel_id, Some(true)).unwrap();
        h.run_steps(4);
        assert_eq!(shown_font(&mut h), "Inter", "{panel_id}: reopening the panel does not resurrect the preview");
    }
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// Keys typed into the font search stay there, on the first opening and during an edit session: the first key
/// switches no tool, and no text reaches the type layer.
#[test]
fn typed_keys_stay_in_the_font_search_and_reach_no_tool_or_layer() {
    for editing in [false, true] {
        let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
            app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
            app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
            app.ui.tool = crate::state::Tool::Type;
            if editing {
                super::edit_active(&mut app, &cc.egui_ctx).unwrap();
            }
            app.sync_views();
            app
        });
        h.run_steps(8);
        let layers = h.state().session.active().unwrap().doc.layer_count();
        field(&h).click();
        h.run();
        // Native typing carries a key event with the text: a key that left the search would pick a tool (J) or
        // replace the edited text.
        h.event(egui::Event::Key { key: egui::Key::J, physical_key: Some(egui::Key::J), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.event(egui::Event::Text("JetBrains".into()));
        h.run();
        assert_eq!(field(&h).value().as_deref(), Some("JetBrains"), "the search took the keys (editing: {editing})");
        assert_eq!(h.state().ui.tool, crate::state::Tool::Type, "no tool shortcut ran (editing: {editing})");
        let st = h.state().session.active().unwrap();
        let photocraft_doc::LayerContent::Text(text) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type layer") };
        assert_eq!(text.text, "Sample", "the layer's text is unchanged (editing: {editing})");
        assert_eq!(st.doc.layer_count(), layers, "no layer was added (editing: {editing})");
    }
}

/// Hovering a family previews it on the canvas and adds no history step; picking it commits one step.
#[test]
fn hovering_a_font_adds_no_history_step_and_a_pick_adds_one() {
    let mut h = bar_harness(app_with_layer());
    h.run_steps(4);
    let before = history_len(h.state());
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    type_family(&mut h, "JetBrains Mono");
    h.get_by_role_and_label(Role::ListBoxOption, "JetBrains Mono Regular").hover();
    h.run();
    let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
    let photocraft_doc::LayerContent::Text(text) = &shown.layer(layer).unwrap().content else { panic!("type layer") };
    assert_eq!(text.char_runs()[0].style.font_family, "JetBrains Mono", "the canvas previews the hovered family");
    assert_eq!(layer_font(h.state()), "Inter", "hover commits nothing");
    assert_eq!(history_len(h.state()), before, "hover adds no history step");
    h.get_by_role_and_label(Role::ListBoxOption, "JetBrains Mono Regular").click();
    h.run();
    assert_eq!(layer_font(h.state()), "JetBrains Mono");
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}

/// The toolbar's Script select offers the Indic scripts (#10996); picking Devanagari narrows the family list and is
/// kept as the pickers' filter. Fonts come from the host, so the test checks only the bundled Latin-only Inter.
#[test]
fn the_family_list_filters_by_an_indic_script() {
    let mut h = bar_harness(app_with_layer());
    h.run_steps(4);
    assert_eq!(h.state().ui.font_filters.script, None, "no script filter at first");
    field(&h).click();
    h.run();
    let inter = |h: &Harness<'static, Box<PhotocraftApp>>| h.query_by_role_and_label(Role::TreeItem, "Inter").is_some();
    assert!(inter(&h), "the layer's Latin-only family is listed before the filter");
    h.get_by_role_and_label(Role::ComboBox, "Script").click();
    h.run();
    h.get_by_label("Devanagari").click();
    h.run();
    assert_eq!(h.state().ui.font_filters.script, Some(craft::font_manager::picker::FontScript::Devanagari));
    assert!(!inter(&h), "a Latin-only family leaves the Devanagari list");
}

/// The caller uses Unicode scalar selection offsets and normalizes the selected lines.
#[test]
fn the_preview_applies_unicode_selection_ranges() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assert_eq!(super::preview_text(&app), None, "no document");
    app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
    let id = app.run("type.create", serde_json::json!({"text": "🙂e\u{301}中\rworld  ", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", serde_json::json!({"layer": id})).unwrap();
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id,
        document: None,
        caret: 0,
        anchor: 0,
        session: "s".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    assert_eq!(super::preview_text(&app).as_deref(), Some("🙂e\u{301}中 world"), "the whole text, on one line");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.anchor = 5;
        ed.caret = 10;
    }
    assert_eq!(super::preview_text(&app).as_deref(), Some("world"), "only the selection while typing");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.anchor = 1;
        ed.caret = 10;
    }
    assert_eq!(super::preview_text(&app).as_deref(), Some("e\u{301}中 world"), "the Unicode selection uses scalar offsets");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.anchor = 50;
        ed.caret = 400;
    }
    assert_eq!(super::preview_text(&app), None, "an out-of-range selection is blank, not a panic");
}

/// The preview matches trimming and joining nonempty lines before taking 60 Unicode scalars.
#[test]
fn preview_prefix_preserves_whitespace_unicode_and_character_ranges() {
    let cases = [
        String::new(),
        " \t\u{a0}\u{2003}".into(),
        "\n \t alpha \t beta  \r\n\n\u{2028}\u{a0}gamma\u{2003}\u{2029} delta \t".into(),
        "🙂e\u{301}中abc  ".repeat(20),
        format!("{}  \nX", "a".repeat(59)),
        format!("{}\tX", "a".repeat(59)),
        format!("{}\t \r\n", "a".repeat(59)),
        format!("{}\t \r\nB", "a".repeat(58)),
        format!("{}a\nb", " ".repeat(4096)),
        "a".repeat(4096),
        format!("{}{}\u{2028}X", "a".repeat(59), " ".repeat(4096)),
        format!("{}{}", "a".repeat(59), " ".repeat(4096)),
        format!("{}{}\nX", "🙂".repeat(59), "\u{3000}".repeat(100)),
        format!("{}\u{3000}X", "🙂".repeat(59)),
        format!("{}\u{3000}", "🙂".repeat(59)),
        "a\n".repeat(2000),
    ];
    for text in cases {
        let chars = text.chars().count();
        for range in [
            None,
            Some([0, 0]),
            Some([0, 1]),
            Some([1, 61]),
            Some([2, 400]),
            Some([60, 130]),
            Some([chars.saturating_sub(4), chars + 2]),
            Some([chars + 1, chars + 100]),
            Some([9, 3]),
        ] {
            let (start, len) = range.map_or((0, usize::MAX), |[a, b]| (a, b.saturating_sub(a)));
            // The original, complete normalization is an independent reference for the prefix.
            let chosen: String = text.chars().skip(start).take(len).collect();
            let joined = chosen.split(['\n', '\r', '\u{2028}', '\u{2029}']).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            let expected: String = joined.chars().take(60).collect();
            let expected = (!expected.is_empty()).then_some(expected);
            assert_eq!(super::fonts::preview_line(text.chars().skip(start).take(len)), expected, "{range:?}/{chars} characters");
        }
    }
    let text = "🙂".repeat(4096);
    let mut read = 0;
    let prefix = super::fonts::preview_line(text.chars().inspect(|_| read += 1)).unwrap();
    assert_eq!(prefix, "🙂".repeat(60));
    assert_eq!(read, 60, "a complete prefix does not read the remaining text");
}

/// #23896: targeting the type layer's mask swaps the Properties panel's Character controls for the mask's, which ends
/// a font preview those controls own.
#[test]
fn targeting_the_mask_ends_the_properties_font_preview() {
    use photocraft_doc::LayerContent;

    let theme = crate::theme::AppTheme::pro();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1200.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.ui.theme = theme;
        app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 28, "x": 20, "y": 60})).unwrap();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        for other in ["color", "swatches", "gradients", "patterns", "layers", "channels", "paths"] {
            let _ = crate::panel_docking::show_panel(&mut app, other, Some(false));
        }
        app.sync_views();
        app
    });
    let ctx = h.ctx.clone();
    let set = |h: &mut Harness<'static, Box<PhotocraftApp>>, params: serde_json::Value| {
        let (req, _reply) = crate::control::ControlRequest::new("ui.set", params);
        assert!(matches!(crate::control::handle(h.state_mut(), &ctx, &req), crate::control::Reply::Done(v) if v["ok"] == true));
    };
    set(&mut h, json!({"maskTarget": false}));
    h.run_steps(8);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let shown_font = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        let LayerContent::Text(t) = &shown.layer(layer).unwrap().content else { panic!("type layer") };
        t.char_runs()[0].style.font_family.clone()
    };
    // The Properties panel's font field is lower on screen than the options bar's.
    let panel_field = h.query_all_by_label("Font family").max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).expect("Properties font field");
    panel_field.click();
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.run();
    if shown_font(&mut h) == "Inter" {
        h.key_press(egui::Key::ArrowDown);
        h.run();
    }
    assert_ne!(shown_font(&mut h), "Inter", "the keyboard lead in the Properties font list previews another font");

    set(&mut h, json!({"maskTarget": true}));
    h.run_steps(4);
    assert_eq!(shown_font(&mut h), "Inter", "the mask's controls replaced the font list: its preview ends");
    set(&mut h, json!({"maskTarget": false}));
    h.run_steps(4);
    assert_eq!(shown_font(&mut h), "Inter", "targeting the layer again does not bring the preview back");
}
