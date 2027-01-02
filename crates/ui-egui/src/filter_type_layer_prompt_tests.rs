//! Keep text editable by default when a filter can run as a smart filter (#27247).

use egui_kittest::Harness;
use photocraft_doc::LayerContent;

use super::tests::{active_content, answer, app_with, choose, filter_dialog, menu, past, prompt};
use super::{Kind, PhotocraftApp, StandardPrompt};

const BOX_BLUR: &str = "filter.blur.boxBlur";

#[test]
fn enter_keeps_the_text_and_ok_adds_a_smart_filter() {
    let app = app_with(Kind::Type);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(820.0, 520.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let before = past(h.state());
    menu(h.state_mut(), BOX_BLUR).unwrap();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(prompt(h.state()).is_none());
    assert_eq!((past(h.state()), active_content(h.state())), (before, "Type"));

    menu(h.state_mut(), BOX_BLUR).unwrap();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(active_content(h.state()), "Smart Object");
    let blur = filter_dialog(h.state(), BOX_BLUR).expect("Box Blur opens after conversion");
    answer(h.state_mut(), blur);
    let st = h.state().session.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    assert_eq!(sm.smart_filters.iter().map(|f| f.command.as_str()).collect::<Vec<_>>(), [BOX_BLUR]);
}

#[test]
fn both_choices_are_explained_and_rasterize_still_opens_the_filter() {
    for filter in [BOX_BLUR, "filter.blur.gaussianBlur", "filter.liquify", "filter.vanishingPoint"] {
        let mut app = app_with(Kind::Type);
        menu(&mut app, filter).unwrap();
        let dialog = app.framework.dialogs.get::<StandardPrompt>().unwrap();
        let host = app.framework.host();
        let buttons = dialog.shown_buttons(host).into_iter().map(|(_, label)| label).collect::<Vec<_>>();
        let message = dialog.shown_message(host);
        let id = prompt(&app).unwrap();
        if filter == "filter.vanishingPoint" {
            assert_eq!(buttons, ["Rasterize", "Cancel"]);
            assert_eq!(message, Kind::Type.message());
        } else {
            assert_eq!(buttons, ["Convert to Smart Object", "Rasterize", "Cancel"], "{filter}");
            assert!(message.contains("keep the text editable") && message.contains("Rasterize"), "{message}");
            choose(&mut app, id, "proceed").unwrap();
        }
        answer(&mut app, id);
        assert_eq!(active_content(&app), "Pixel", "{filter}");
        if filter == BOX_BLUR {
            assert!(filter_dialog(&app, filter).is_some());
        }
    }
}
