//! The Paragraph panel's Kinsoku and Mojikumi lists (#31542): shown with East Asian Features only, and a pick sets the
//! paragraphs the panel describes.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::text::{Kinsoku, Mojikumi};
use serde_json::json;

use super::super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

type Panel = Harness<'static, Box<PhotocraftApp>>;

fn features(h: &mut Panel, set: &str) {
    let context = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &context, &format!("type.languageOptions.{set}"), json!({})).unwrap();
    h.run_steps(3);
}

fn pick(h: &mut Panel, list: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

#[test]
fn the_lists_show_with_east_asian_features_and_set_the_targeted_paragraphs() {
    let _ = photocraft_text::shared();
    let mut app = new_app(Tool::Move);
    let id = LayerId(app.run("type.create", json!({"text": "One\nTwo", "x": 300, "y": 80})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 700.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    let steps = |h: &Panel| h.state().session.active().unwrap().history.past_len();
    let sets = |h: &Panel| -> Vec<_> {
        let text = super::super::text_layer(&h.state().session.active().unwrap().doc, id).unwrap();
        text.paragraph_runs().into_iter().map(|p| (p.style.kinsoku, p.style.mojikumi)).collect()
    };
    let before = steps(&h);
    for (set, listed) in [("defaultFeatures", false), ("middleEasternFeatures", false), ("eastAsianFeatures", true)] {
        features(&mut h, set);
        for list in ["Kinsoku", "Mojikumi"] {
            assert_eq!(h.query_by_role_and_label(Role::ComboBox, list).is_some(), listed, "{list} with {set}");
        }
    }
    let y = |h: &Panel, role, label| h.get_by_role_and_label(role, label).rect().center().y;
    assert!(y(&h, Role::ComboBox, "Kinsoku") < y(&h, Role::ComboBox, "Mojikumi"));
    assert!(y(&h, Role::ComboBox, "Mojikumi") < y(&h, Role::CheckBox, "Hyphenate"), "the lists stand above Hyphenate");
    assert_eq!(steps(&h), before, "a feature set is no history state");

    // Of the whole layer. The list shows the pick, and the panel says that the layout does not follow it.
    let note = |h: &Panel| h.query_by_label_contains("do not follow it yet").is_some();
    let shown = |h: &Panel, list| h.get_by_role_and_label(Role::ComboBox, list).value();
    let none = shown(&h, "Kinsoku");
    pick(&mut h, "Kinsoku", "None");
    assert!(steps(&h) == before && !note(&h), "the entry in force is no step");
    pick(&mut h, "Kinsoku", "JIS Maximum");
    assert_eq!(sets(&h), [(Kinsoku::JisMaximum, Mojikumi::None)]);
    assert_eq!(steps(&h), before + 1);
    assert!(note(&h) && shown(&h, "Kinsoku") != none && shown(&h, "Mojikumi") == none);
    // Of the paragraph with the caret alone. Another tool would end the edit.
    h.state_mut().ui.tool = Tool::Type;
    h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 5,
        anchor: 5,
        session: "set-caret".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    h.run_steps(3);
    pick(&mut h, "Mojikumi", "Mojikumi Set 3");
    assert_eq!(sets(&h), [(Kinsoku::JisMaximum, Mojikumi::None), (Kinsoku::JisMaximum, Mojikumi::Set3)]);
}

/// #31542: a pick sets every run of the paragraphs the selection or caret touches, so the lists describe all of them: a
/// paragraph whose runs differ shows mixed, also when the selection covers only one of its runs.
#[test]
fn a_paragraph_with_runs_of_two_sets_shows_them_mixed_for_a_selection_inside_one_run() {
    use photocraft_doc::LayerContent;
    use photocraft_doc::text::{ParagraphRun, ParagraphStyle};
    let _ = photocraft_text::shared();
    let mut app = new_app(Tool::Type);
    let id = LayerId(app.run("type.create", json!({"text": "abcd", "x": 300, "y": 80})).unwrap()["layer"].as_u64().unwrap());
    app.session
        .edit("two runs", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("not type") };
            let run = |len, mojikumi| ParagraphRun { len, style: ParagraphStyle { mojikumi, ..Default::default() } };
            t.paragraphs = vec![run(2, Mojikumi::Set1), run(2, Mojikumi::None)];
            Ok(())
        })
        .unwrap();
    let edit = |caret, anchor| crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "mixed".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    };
    for (caret, anchor) in [(1, 0), (1, 1)] {
        app.ui.text_edit = Some(edit(caret, anchor));
        let (_, mojikumi) = super::super::values::kinsoku_mojikumi(&app);
        assert!(matches!(mojikumi, craft::behavior::Mixed::Mixed), "caret {caret}, anchor {anchor}");
    }
}
