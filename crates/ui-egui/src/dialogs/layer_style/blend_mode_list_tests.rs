//! #14853: the Blending Options page's Blend Mode list has the reference application's group separators, and a group
//! is offered Pass Through first, set apart from Normal, so it can be chosen again after another mode.
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use serde_json::json;

use super::tests::{DialogId, edit, ok};
use super::{BLENDING, open};
use crate::PhotocraftApp;

/// The app on a new document whose active layer is a pixel layer, or a group when `group`.
fn harness(group: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1600.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.run(if group { "layer.new.group" } else { "layer.new.layer" }, json!({})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

fn active_blend(app: &PhotocraftApp) -> BlendMode {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().blend
}

/// Opens Blending Options, then its Blend Mode list: the dialog and the list's rows top to bottom, `None` for a
/// separator. The dialog's field is the last Blend Mode field; the Layers panel has the first.
fn open_list(h: &mut Harness<'static, Box<PhotocraftApp>>) -> (DialogId, Vec<Option<String>>) {
    let id = open(h.state_mut(), Some(BLENDING)).expect("the Layer Style dialog opens");
    h.run_steps(6);
    h.query_all_by_role(Role::ComboBox).rfind(|n| n.accesskit_node().label().as_deref() == Some("Blend Mode")).expect("the Blend Mode field").click();
    h.run_steps(6);
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    // A separator draws no node of its own: it shows as a gap wider than the step between two rows of one group.
    let step = options.windows(2).map(|pair| pair[1].0 - pair[0].0).fold(f32::INFINITY, f32::min);
    let mut rows = Vec::new();
    for (i, (top, label)) in options.iter().enumerate() {
        if i > 0 && top - options[i - 1].0 > step + 1.0 {
            rows.push(None);
        }
        rows.push(Some(label.clone()));
    }
    (id, rows)
}

/// The first label after each separator.
fn group_starts(rows: &[Option<String>]) -> Vec<&str> {
    rows.windows(2).filter(|pair| pair[0].is_none()).filter_map(|pair| pair[1].as_deref()).collect()
}

#[test]
fn a_pixel_layers_list_has_five_separators_and_no_pass_through() {
    let mut h = harness(false);
    let (_, rows) = open_list(&mut h);
    assert!(rows.iter().any(|r| r.as_deref() == Some("Normal")), "the list is open: {rows:?}");
    assert_eq!(group_starts(&rows), ["Darken", "Lighten", "Overlay", "Difference", "Hue"], "{rows:?}");
    assert_eq!(rows.iter().filter(|r| r.is_none()).count(), 5, "{rows:?}");
    assert!(!rows.iter().any(|r| r.as_deref() == Some("Pass Through")), "{rows:?}");
}

#[test]
fn a_group_reads_pass_through_and_can_return_to_it_after_normal() {
    let mut h = harness(true);
    assert_eq!(active_blend(h.state()), BlendMode::PassThrough);
    let (id, rows) = open_list(&mut h);
    let field = h.query_all_by_role(Role::ComboBox).rfind(|n| n.accesskit_node().label().as_deref() == Some("Blend Mode")).and_then(|n| n.value());
    assert_eq!(field.as_deref(), Some("Pass Through"));
    let head: Vec<_> = rows.iter().take(4).map(Option::as_deref).collect();
    assert_eq!(head, [Some("Pass Through"), None, Some("Normal"), Some("Dissolve")], "{rows:?}");
    edit(h.state_mut(), id, |d| d.style.blending.blend = "Normal".to_string());
    ok(h.state_mut(), id);
    h.run_steps(4);
    assert_eq!(active_blend(h.state()), BlendMode::Normal);

    // Reopened on the group, now in Normal: Pass Through is still offered first, and choosing it sticks on OK.
    let (id, rows) = open_list(&mut h);
    assert_eq!(rows.first().cloned().flatten().as_deref(), Some("Pass Through"), "{rows:?}");
    edit(h.state_mut(), id, |d| d.style.blending.blend = "Pass Through".to_string());
    ok(h.state_mut(), id);
    h.run_steps(4);
    assert_eq!(active_blend(h.state()), BlendMode::PassThrough);
}

#[test]
fn a_layers_own_imported_mode_stays_in_the_list() {
    let mut h = harness(false);
    let own = BlendMode::PAINT_NET_MODES[0];
    let st = h.state_mut().session.active_mut().unwrap();
    let layer = st.active_layer.unwrap();
    std::sync::Arc::make_mut(st.doc_mut()).layer_mut(layer).unwrap().blend = own;
    let (_, rows) = open_list(&mut h);
    assert!(rows.iter().any(|r| r.as_deref() == Some(own.label())), "{rows:?}");
}
