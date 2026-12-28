//! A family picked in the Character panel without a style leaves new type a style the family has.

use craft::behavior::{EditEvent, Mixed};
use craft::text::ui::character::CharacterChange;
use photocraft_text::fonts::{DEFAULT_FAMILY, MONO_FAMILY};

use super::{PhotocraftApp, json};

/// Sets `family` as the Character panel's font field reports a family name typed and committed with
/// Enter: the family alone (a row clicked in its menu also reports the row's style).
fn pick_family(app: &mut PhotocraftApp, family: &str) {
    let before = Mixed::Same(CharacterChange::Family(app.ui.tool_options.type_font.clone()));
    super::values::apply_character(app, &EditEvent::set(before, CharacterChange::Family(family.into()), "Font".into(), None));
}

fn has(family: &str, style: &str) -> bool {
    super::fonts::styles(family).iter().any(|s| s == style)
}

/// The Type tool keeps a family and a style for new type. A family name typed into the Character
/// panel changed only the family, so the style could be one the family has no face for: new type
/// then asked for that face, was drawn in the nearest one, and the panel's Style named none. A
/// family set without a style now keeps the tool's style where the family has it, else takes its
/// first face's, as the task bar's family field does; with a type layer selected or not.
#[test]
fn a_family_picked_without_a_style_leaves_new_type_a_style_it_has() {
    // The shared engine lists the bundled faces in the catalog, as it has by the time a panel shows.
    let _ = photocraft_text::shared();
    assert!(has(DEFAULT_FAMILY, "SemiBold") && !has(MONO_FAMILY, "SemiBold"), "a style one bundled family has and the other lacks");
    for with_layer in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        if with_layer {
            app.run("type.create", json!({"text": "Wendy", "font": DEFAULT_FAMILY, "fontStyle": "SemiBold"})).unwrap();
        }
        app.ui.tool_options.type_font = DEFAULT_FAMILY.into();
        app.ui.tool_options.type_style = "SemiBold".into();
        pick_family(&mut app, MONO_FAMILY);
        let style = app.ui.tool_options.type_style.clone();
        assert_eq!(app.ui.tool_options.type_font, MONO_FAMILY, "with a type layer: {with_layer}");
        assert_eq!(style, super::fonts::styles(MONO_FAMILY)[0], "new type takes {MONO_FAMILY}'s first style (with a type layer: {with_layer})");
        if with_layer {
            let st = app.session.active().unwrap();
            let runs = super::text_layer(&st.doc, st.active_layer.unwrap()).unwrap().char_runs();
            assert!(
                runs.iter().all(|r| r.style.font_family == MONO_FAMILY && r.style.font_style == "SemiBold"),
                "the layer's own type keeps its style: {runs:?}"
            );
        }
        // Back to a family that has that style too: it stays.
        pick_family(&mut app, DEFAULT_FAMILY);
        assert_eq!(app.ui.tool_options.type_style, style, "{DEFAULT_FAMILY} has {style:?} (with a type layer: {with_layer})");
    }
    // Of a family with several faces, the first one's style is taken, not just any it has.
    let styles = super::fonts::styles(DEFAULT_FAMILY);
    assert_ne!(styles.first(), styles.last(), "{DEFAULT_FAMILY} has several styles");
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.ui.tool_options.type_font = MONO_FAMILY.into();
    app.ui.tool_options.type_style = "No Such Style".into();
    pick_family(&mut app, DEFAULT_FAMILY);
    assert_eq!(app.ui.tool_options.type_style, styles[0], "new type takes {DEFAULT_FAMILY}'s first style");
    // A family the catalog doesn't list keeps the style: its faces aren't known.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.ui.tool_options.type_style = "SemiBold".into();
    pick_family(&mut app, "No Such Family");
    assert_eq!(app.ui.tool_options.type_style, "SemiBold");
}
