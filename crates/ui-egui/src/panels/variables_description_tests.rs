//! The Define page follows the pointer without changing the definitions or moving focus.

use super::{FRAME, LayerRow, PHOTO, PhotocraftApp, ValueTable, VarDef, VariablesState, define_page, method_example};
use craft::ui::runtime::frame::take_output;
use egui::{accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type H = Harness<'static, VariablesState>;

fn page(ty: &str) -> H {
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, Default::default());
    let def = VarDef { name: "Cover".into(), layer: 1, ty: ty.into(), method: "fit".into(), align: "center".into(), clip: false };
    let layers = [
        LayerRow { id: 1, name: "Artwork".into(), visibility: true, pixel: true, text: false },
        LayerRow { id: 2, name: "Title".into(), visibility: true, pixel: false, text: true },
    ];
    let mut table = ValueTable::default();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(vec2(1400.0, 420.0))
        .build_ui_state(move |ui, state| define_page(ui, &layers, state, &mut table), VariablesState { defs: vec![def], layer: 1, ..Default::default() });
    h.run_steps(3);
    h
}

fn control<'a>(h: &'a H, role: Role, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|text| text.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("no {name} control"))
}

fn message(h: &H) -> String {
    let group = h.get_by_role_and_label(Role::Group, "Description").rect();
    h.query_all_by_role(Role::Label)
        .filter(|node| group.contains(node.rect().center()))
        .filter_map(|node| node.accesskit_node().label())
        .find(|label| !label.is_empty() && label != "Description")
        .expect("description inside the frame")
}

fn hover(h: &mut H, role: Role, name: &str) -> String {
    h.hover_at(control(h, role, name).rect().center());
    h.run_steps(2);
    message(h)
}

#[test]
fn focus_alone_keeps_the_overview_and_only_changed_hints_are_announced() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page("visibility");
    let initial = h.state().clone();
    let overview = message(&h);
    assert!(overview.contains("visibility") && overview.contains("text") && overview.contains("pixels"));
    assert!(h.get_by_role_and_label(Role::Group, "Description").rect().top() >= h.get_by_role_and_label(Role::Group, "Variable Type").rect().bottom());
    control(&h, Role::TextInput, "Name").focus();
    h.run_steps(2);
    assert!(control(&h, Role::TextInput, "Name").is_focused());
    assert_eq!(message(&h), overview);

    assert!(hover(&mut h, Role::TextInput, "Name").contains("existing variable"));
    assert!(hover(&mut h, Role::ComboBox, "Layer").contains("Choose the layer"));
    h.hover_at(control(&h, Role::CheckBox, "Visibility").rect().center());
    let mut spoken = Vec::new();
    for _ in 0..4 {
        h.step();
        spoken.extend(take_output(&h.ctx).announcements);
    }
    let visibility = message(&h);
    assert!(visibility.contains("show or hide"));
    assert_eq!(spoken.iter().filter(|s| s.as_str() == visibility).count(), 1);
    assert_eq!(hover(&mut h, Role::Button, "Next Layer"), overview);
    assert_eq!(h.state(), &initial);
}

#[test]
fn the_method_hint_tracks_the_current_selection_and_clears_on_exit() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page("pixelReplacement");
    let overview = message(&h);
    assert!(hover(&mut h, Role::CheckBox, "Pixel Replacement").contains("file path"));
    for (method, hint) in [("fit", "Fit scales"), ("fill", "Fill scales"), ("asIs", "As Is keeps"), ("conform", "Conform stretches")] {
        h.state_mut().defs[0].method = method.into();
        assert!(hover(&mut h, Role::ComboBox, "Method").starts_with(hint));
    }
    h.event(egui::Event::PointerGone);
    h.run_steps(2);
    assert_eq!(message(&h), overview);
    h.state_mut().defs[0] = VarDef { layer: 2, ty: "textReplacement".into(), ..h.state().defs[0].clone() };
    h.state_mut().layer = 2;
    h.run_steps(2);
    assert_eq!(hover(&mut h, Role::CheckBox, "Text Replacement"), overview);
}

#[test]
fn the_example_preserves_proportions_except_when_stretched_to_the_frame() {
    let fit = method_example("fit").1;
    let fill = method_example("fill").1;
    let original = method_example("asIs").1;
    let stretch = method_example("conform").1;
    assert_eq!(original, PHOTO);
    assert!(original.x > FRAME.x && original.y > FRAME.y);
    assert!(fit.x == FRAME.x && fit.y < FRAME.y);
    assert!(fill.x > FRAME.x && fill.y == FRAME.y);
    assert_eq!(fit.x / fit.y, original.x / original.y);
    assert_eq!(fill.x / fill.y, original.x / original.y);
    assert_eq!(stretch, FRAME);
    assert_ne!(stretch.x / stretch.y, original.x / original.y);
}
