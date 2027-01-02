//! CMYK regressions through the framework's tool and hosted picker paths.
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services, color_picker_ui};
use serde_json::json;

fn chart(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":16,"height":8,"mode":"cmyk","depth":depth,"background":"white"})).unwrap();
    app.session
        .edit("CMYK chart", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[0.95, 0.1, 0., 0., 1.]);
            surface.fill_rect(photocraft_geom::Rect::new(8, 0, 16, 8), &[0.95, 0.2, 0., 0., 1.]);
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    app
}

/// The app's dialogs alone, without the canvas or the rest of the window.
fn dialogs_only(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1440.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.state_mut().use_en_us_number_region_in_raw_ui();
    h
}

#[test]
fn framework_eyedropper_and_picker_preserve_native_inks_at_all_depths() {
    for depth in [8, 16, 32] {
        let mut app = chart(depth);
        for (x, which, mods, role) in [(3., "foreground", egui::Modifiers::NONE, 0), (11., "background", egui::Modifiers::ALT, 1)] {
            let expected = app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(x as i32, 3);
            tool_event(&mut app, ToolEvent::Down { x, y: 3., pressure: 1. }, mods);
            tool_event(&mut app, ToolEvent::Up { x, y: 3. }, mods);
            let inks = app.session.tools.picked_role_cmyk(role).expect("native pick association");
            assert!(inks.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6), "depth {depth}: {inks:?} vs {expected:?}");
            let picker = color_picker_ui::open(&mut app, which);
            let picked = color_picker_ui::testing::current(&app, picker).unwrap();
            assert!(color_picker_ui::same_inks(color_picker_ui::inks_of(&picked).unwrap(), inks));
            crate::dialogs::testing::cancel(&mut app, picker).unwrap();
        }
    }
}

#[test]
fn framework_dialog_dropper_keeps_native_model_values() {
    let mut app = chart(16);
    let id = color_picker_ui::open(&mut app, "foreground");
    crate::dialogs::canvas_input::arm_dropper(&mut app, id, "foreground".into());
    assert!(crate::dialogs::canvas_input::pick_color(&mut app, [3., 3.]));
    let picked = color_picker_ui::testing::current(&app, id).unwrap();
    let inks = color_picker_ui::inks_of(&picked).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(color_picker_ui::same_inks(app.session.tools.picked_role_cmyk(0).unwrap(), inks));
    let before = app.session.tools.foreground;
    assert_eq!(&before[..3], &picked.color.to_rgb_array());

    // The hosted Fill colour row must carry the same model through its child picker to edit.fill.
    let (rgb, expected) =
        crate::canvas::sampling::native_color(&app, [11., 3.], app.ui.tool_options.eyedropper.size, craft::color_ui::ui::SampleSource::All).unwrap();
    let fill = crate::fill_ui::open(&mut app);
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, fill, "contents", json!("color")).unwrap();
    let color = craft::theme::Srgba::from_rgb_array(rgb);
    let child = color_picker_ui::open_for_request(&mut app, fill, craft::ui::runtime::requests::ColorRequest::new("color", color));
    app.framework
        .dialogs
        .get_mut_by_id::<craft::color_ui::ui::ColorPickerDialog>(child)
        .unwrap()
        .set_color(craft::color_ui::ui::PickedColor::cmyk(color, expected.map(|v| v * 100.)));
    crate::dialogs::testing::confirm(&mut app, child).unwrap();
    crate::dialogs::testing::show(&mut app);
    crate::dialogs::testing::confirm(&mut app, fill).unwrap();
    let pixel = app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(3, 3);
    assert!(pixel.iter().zip(expected).all(|(actual, want)| (actual - want).abs() <= 1. / 65535. + 1e-6), "native Fill inks: {pixel:?} vs {expected:?}");
}

#[test]
fn foreground_picker_shows_and_keeps_inks_from_an_embedded_cmyk_profile() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use photocraft_doc::ColorMode;
    use photocraft_engine::color_cmds::ColorExt;

    let mut app = chart(8);
    app.run("edit.colorSettings", json!({"workingCmyk": "coated-cmyk"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    app.session
        .edit("Blue patch", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[1.0, 0.6, 0.1, 0.6, 1.0]);
            Ok(())
        })
        .unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.icc_profile.is_some());
    assert_ne!(app.session.color().document_profile(doc).content_hash(), app.session.color().working(ColorMode::Cmyk).content_hash());
    let source = doc.layers[0].surface().unwrap().pixel(3, 3);

    tool_event(&mut app, ToolEvent::Down { x: 3.0, y: 3.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 3.0, y: 3.0 }, egui::Modifiers::NONE);
    let mut h = dialogs_only(app);
    let picker = color_picker_ui::open(h.state_mut(), "foreground");
    h.run_steps(6);
    let channels = ["Cyan", "Magenta", "Yellow", "Black"];
    let shown = |h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>| {
        channels.map(|name| {
            let field = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node();
            field.value().unwrap().trim().trim_end_matches('%').trim().parse::<u8>().unwrap()
        })
    };
    assert_eq!(shown(&h), [100, 60, 10, 60]);

    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(color_picker_ui::testing::current(h.state(), picker).is_none());
    h.state_mut().run("paint.stroke", json!({"points": [[12, 4]], "size": 4, "hardness": 1})).unwrap();
    let painted = h.state().session.active().unwrap().doc.layers[0].surface().unwrap().pixel(12, 4);
    assert_eq!(painted, source, "accepting the picker preserves the inks actually painted");

    let picker = color_picker_ui::open(h.state_mut(), "foreground");
    h.run_steps(6);
    h.get_by_role_and_label(Role::SpinButton, "Black").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("35".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(shown(&h), [100, 60, 10, 35]);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(color_picker_ui::testing::current(h.state(), picker).is_none());
    color_picker_ui::open(h.state_mut(), "foreground");
    h.run_steps(6);
    assert_eq!(shown(&h), [100, 60, 10, 35]);

    // Tool colours saved with the old working-profile picker still reopen with their entered inks.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    let inks = [0.2, 0.4, 0.6, 0.3];
    let rgb = craft::cms::convert::CmykConverter::coated().to_srgb(inks).map(|v| v.clamp(0.0, 1.0));
    h.state_mut().run("tools.setColors", json!({"foreground": rgb, "foregroundCmyk": inks})).unwrap();
    color_picker_ui::open(h.state_mut(), "foreground");
    h.run_steps(6);
    assert_eq!(shown(&h), [20, 40, 60, 30]);
}

#[test]
fn typed_inks_reopen_in_another_document_whose_profile_differs() {
    use photocraft_engine::color_cmds::ColorExt;

    let mut app = chart(8);
    app.run("edit.colorSettings", json!({"workingCmyk": "coated-cmyk"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    let typed = [1.0, 0.6, 0.1, 0.35];
    let tagged = craft::cms::convert::CmykConverter::new(app.session.color().document_profile(&app.session.active().unwrap().doc)).unwrap();
    let color = craft::theme::Srgba::from_rgb_array(tagged.to_srgb(typed).map(|v| v.clamp(0.0, 1.0)));
    let picker = color_picker_ui::open(&mut app, "foreground");
    app.framework
        .dialogs
        .get_mut_by_id::<craft::color_ui::ui::ColorPickerDialog>(picker)
        .unwrap()
        .set_color(craft::color_ui::ui::PickedColor::cmyk(color, typed.map(|v| v * 100.)));
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    assert!(color_picker_ui::same_inks(app.session.tools.picked_role_cmyk(0).unwrap(), typed));

    for mode in ["cmyk", "rgb"] {
        app.run("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": "white"})).unwrap();
        let picker = color_picker_ui::open(&mut app, "foreground");
        let picked = color_picker_ui::testing::current(&app, picker).unwrap();
        let shown = color_picker_ui::inks_of(&picked).unwrap_or_else(|| panic!("{mode} document: the typed inks are not shown"));
        assert!(color_picker_ui::same_inks(shown, typed), "{mode} document: {shown:?}");
        crate::dialogs::testing::cancel(&mut app, picker).unwrap();
    }
}

#[test]
fn inks_edited_after_another_documents_pick_convert_through_the_working_profile() {
    use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
    use photocraft_engine::color_cmds::ColorExt;

    let mut app = chart(8);
    app.run("edit.colorSettings", json!({"workingCmyk": "coated-cmyk"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    let tagged = craft::cms::convert::CmykConverter::new(app.session.color().document_profile(&app.session.active().unwrap().doc)).unwrap();
    let working = craft::cms::convert::CmykConverter::new(app.session.color().working(photocraft_doc::ColorMode::Cmyk)).unwrap();
    let rgb8 = |c: &craft::cms::convert::CmykConverter, inks: [f32; 4]| c.to_srgb(inks).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let enter = |app: &mut PhotocraftApp, inks: [f32; 4]| {
        // The picker still converts the way it opened: the sampled document's profile.
        let color = craft::theme::Srgba::from_rgb_array(tagged.to_srgb(inks).map(|v| v.clamp(0.0, 1.0)));
        let id = color_picker_ui::open(app, "foreground");
        app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).unwrap().set_color(PickedColor::cmyk(color, inks.map(|v| v * 100.)));
        crate::dialogs::testing::confirm(app, id).unwrap();
    };
    enter(&mut app, [0.95, 0.1, 0.0, 0.0]);

    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    let edited = [0.95, 0.1, 0.0, 0.35];
    assert_ne!(rgb8(&tagged, edited), rgb8(&working, edited), "the two profiles must separate these inks differently");
    enter(&mut app, edited);
    let stored = app.session.tools.foreground;
    let stored = [stored[0], stored[1], stored[2]].map(|v| (v * 255.0).round() as u8);
    assert_eq!(stored, rgb8(&working, edited), "edited inks convert through the working CMYK, not the earlier document's");
    assert!(color_picker_ui::same_inks(app.session.tools.picked_role_cmyk(0).unwrap(), edited));
    let recent = crate::paint_picker::recent_colors(&app.session)[0].map(|v| (v * 255.0).round() as u8);
    assert_eq!(recent, stored, "the Recently Used Colors record the colour the swatch got");
}

#[test]
fn sampling_in_a_reopened_tool_picker_switches_to_the_sample_profile() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = chart(8);
    app.run("edit.assignProfile", json!({"profile":"coated-fogra39"})).unwrap();
    let id = color_picker_ui::open(&mut app, "foreground");
    crate::dialogs::canvas_input::arm_dropper(&mut app, id, "foreground".into());
    assert!(crate::dialogs::canvas_input::pick_color(&mut app, [3., 3.]));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    app.run("edit.assignProfile", json!({"profile":"coated-cmyk"})).unwrap();
    let mut h = dialogs_only(app);
    let id = color_picker_ui::open(h.state_mut(), "foreground");
    h.run_steps(4);
    crate::dialogs::canvas_input::arm_dropper(h.state_mut(), id, "foreground".into());
    assert!(crate::dialogs::canvas_input::pick_color(h.state_mut(), [11., 3.]));
    h.run_steps(4);
    let shown = ["Cyan", "Magenta", "Yellow", "Black"].map(|name| {
        h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().value().unwrap().trim().trim_end_matches('%').trim().parse::<u8>().unwrap()
    });
    assert_eq!(shown, [95, 20, 0, 0]);
    h.get_by_label("OK").click();
    h.run_steps(3);
    let inks = h.state().session.tools.picked_role_cmyk(0).unwrap();
    let pixel = h.state().session.active().unwrap().doc.layers[0].surface().unwrap().pixel(11, 3);
    assert!(color_picker_ui::same_inks(inks, [pixel[0], pixel[1], pixel[2], pixel[3]]));
}
