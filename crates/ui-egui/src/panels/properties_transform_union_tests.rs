//! #17862: Properties reads the selected layers' union and the open transform's live box.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

#[test]
fn projected_layer_frames_follow_the_content_geometry() {
    use photocraft_algo::transform::Homography;

    for (quad, expected) in [
        // Distort's geometric left edge rounds to 154. The reference's raster readout is one
        // pixel farther in (155, width 645), which still needs raster/visual verification.
        ([[200.0, 150.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [646.0, 363.0, 154.0, 137.0]),
        ([[200.0, 100.0], [900.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [700.0, 400.0, 150.0, 100.0]),
        ([[200.0, 100.0], [700.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [642.0, 400.0, 158.0, 100.0]),
    ] {
        let h = Homography::rect_to_quad([100.0, 100.0, 800.0, 500.0], quad).unwrap();
        let a = super::mapped_bounds(&h, [100.0, 100.0, 300.0, 300.0]).unwrap();
        let b = super::mapped_bounds(&h, [500.0, 300.0, 800.0, 500.0]).unwrap();
        let [x0, y0, x1, y1] = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])].map(f64::round);
        assert_eq!([x1 - x0, y1 - y0, x0, y0], expected);
    }
}

#[test]
fn native_pointer_drags_match_the_direct_quad_fixtures() {
    use crate::canvas::testing;

    for (id, from, to, expected_quad, expected_values) in [
        (
            "edit.transform.distort",
            [100.0, 100.0],
            [200.0, 150.0],
            [[200.0, 150.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]],
            [646.0, 363.0, 154.0, 137.0],
        ),
        ("edit.transform.skew", [450.0, 100.0], [550.0, 100.0], [[200.0, 100.0], [900.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [700.0, 400.0, 150.0, 100.0]),
        (
            "edit.transform.perspective",
            [100.0, 100.0],
            [200.0, 100.0],
            [[200.0, 100.0], [700.0, 100.0], [800.0, 500.0], [100.0, 500.0]],
            [642.0, 400.0, 158.0, 100.0],
        ),
    ] {
        let (mut app, ids) = app();
        app.sync_views();
        app.ui.tool = crate::state::Tool::Move;
        app.ui.extras.rulers = false;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app.ui.views[0].zoom = 1.0;
        app.ui.views[0].center = [500.0, 350.0];
        app.ui.views[0].clear_pending();
        testing::window(&mut app, egui::vec2(1440.0, 900.0));
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        testing::frame(&mut app);
        let before = app.session.active().unwrap().doc.clone();
        testing::press(&mut app, from, Modifiers::NONE);
        testing::move_to(&mut app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::NONE);
        {
            let t = app.ui.transform.as_ref().unwrap();
            eprintln!("{id}: during drag phase={:?}, mode={:?}, quad={:?}", t.session.phase(), t.session.current_mode(), t.quad_array());
        }
        testing::move_to(&mut app, to, Modifiers::NONE);
        testing::release(&mut app, to, Modifiers::NONE);
        let t = app.ui.transform.as_ref().unwrap();
        assert_eq!(t.session.phase(), craft::draw::ui::transform::TransformPhase::Box);
        let expected_mode = match id {
            "edit.transform.distort" => craft::behavior::geometry::TransformMode::Distort,
            "edit.transform.skew" => craft::behavior::geometry::TransformMode::Skew,
            _ => craft::behavior::geometry::TransformMode::Perspective,
        };
        assert_eq!(t.session.current_mode(), expected_mode);
        let actual_quad = t.quad_array();
        let layer = app.session.active().unwrap().doc.layer(LayerId(ids[1])).unwrap();
        let [x0, y0, x1, y1] = super::transform_bounds(&app, layer).unwrap();
        let actual_values = [x1 - x0, y1 - y0, x0, y0];
        eprintln!(
            "{id}: released phase={:?}, mode={:?}, rect={:?}, quad={actual_quad:?}, Properties={actual_values:?}",
            t.session.phase(),
            t.session.current_mode(),
            t.rect_array()
        );
        for (actual, expected) in actual_quad.into_iter().flatten().zip(expected_quad.into_iter().flatten()) {
            assert!((actual - expected).abs() < 1e-4, "{id}: actual quad differs from direct fixture: {actual_quad:?}");
        }
        assert_eq!(actual_values, expected_values, "{id}: native drag bounds");
        assert_eq!(app.session.active().unwrap().doc, before, "preview leaves document pixels unchanged");
        crate::transform_tool::cancel(&mut app);
    }
}

fn app() -> (Box<PhotocraftApp>, [u64; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let ids = [("A", [100, 100, 200, 200]), ("B", [500, 300, 300, 200])].map(|(name, [x, y, width, height])| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        id
    });
    app.run("layer.select", json!({"layer": ids[0]})).unwrap();
    app.run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    app.ui.tool = crate::state::Tool::Brush;
    (app, ids)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    // Opening can be queued by the dock pass. Wait for the actual visible group before
    // inspecting ownership or requesting geometry; a frame count alone is not evidence.
    for _ in 0..16 {
        h.run_steps(1);
        if crate::panel_docking::is_front(h.state(), "properties") && crate::panel_docking::probe::group_rect(&h, "properties").is_some() {
            break;
        }
    }
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "Properties is mounted and frontmost");
    assert!(crate::panel_docking::probe::group_rect(&h, "properties").is_some(), "the mounted Properties group has visible geometry");
    {
        let layout = h.state().ui.docking.layout();
        let place = layout.place(&"properties".to_owned()).expect("Properties is in the mounted layout");
        assert!(layout.group(&place).is_some(), "Properties belongs to a dock group, not an accordion stack");
    }
    // Combine Shapes precedes Transform. Resize the owning dock group, not a legacy
    // accordion stack, so the field locator still requires genuinely visible controls.
    let action = craft::behavior::dock::Action::resize_group("properties".to_owned(), Some(500.0));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "ui.dock", json!({"action": action})).unwrap();
    h.run_steps(8);
    let panel = crate::panel_docking::probe::group_rect(&h, "properties").expect("the Properties panel");
    assert!(panel.height() >= 400.0, "the resized field-editing fixture has enough visible room: {panel:?}");
    h
}

fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    let panel = crate::panel_docking::probe::group_rect(h, "properties").expect("the Properties panel");
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label) && panel.contains(n.rect().center()))
        .unwrap_or_else(|| {
            let spin_buttons: Vec<_> = h
                .query_all_by_role(Role::SpinButton)
                .map(|node| {
                    (
                        node.accesskit_node().label().map(|text| text.to_owned()),
                        node.accesskit_node().role(),
                        node.rect(),
                        node.accesskit_node().numeric_value(),
                    )
                })
                .collect();
            let named_nodes: Vec<_> = h
                .query_all_by_label(label)
                .map(|node| {
                    (
                        node.accesskit_node().label().map(|text| text.to_owned()),
                        node.accesskit_node().role(),
                        node.rect(),
                        node.accesskit_node().numeric_value(),
                    )
                })
                .collect();
            panic!("Properties has a {label} field; panel={panel:?}; spin_buttons={spin_buttons:?}; same_named_nodes={named_nodes:?}");
        })
}

fn values(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|label| field(h, label).accesskit_node().numeric_value().expect("a numeric transform field"))
}

fn begin(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some());
}

#[test]
fn several_selected_layers_show_the_union_before_and_after_opening_a_box() {
    let (app, _) = app();
    let mut h = harness(app);
    let doc = h.state().session.active().unwrap().doc.clone();
    let steps = h.state().session.active().unwrap().history.past_len();
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    begin(&mut h, "edit.transform.distort");
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    assert!(h.state().session.active().unwrap().doc == doc, "reading the panel never edits layers");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
}

#[test]
fn a_pixel_selection_with_empty_margins_keeps_the_static_and_live_content_union() {
    let (mut app, _) = app();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 900, "height": 600})).unwrap();
    let mut h = harness(app);
    let before = h.state().session.active().unwrap().doc.clone();
    let steps = h.state().session.active().unwrap().history.past_len();
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0], "the pixel selection's empty margins are not layer content");
    begin(&mut h, "edit.transform.distort");
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0], "opening an untouched box does not jump");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    assert_eq!(h.state().session.active().unwrap().doc, before);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
}

#[test]
fn a_surface_less_active_group_shows_read_only_union_and_raster_fields_stay_editable() {
    let (mut app, ids) = app();
    let group = app.run("layer.new.group", json!({"name": "Empty group"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": ids[1]})).unwrap();
    app.run("layer.select", json!({"layer": group, "mode": "add"})).unwrap();
    assert!(app.session.active().unwrap().doc.layer(LayerId(group)).unwrap().surface().is_none());
    let mut h = harness(app);
    assert_eq!(values(&h), [300.0, 200.0, 500.0, 300.0]);
    for label in ["Width", "Height", "X position", "Y position"] {
        assert!(field(&h, label).accesskit_node().is_disabled(), "{label}: no surface-dependent dead editor");
    }
    h.state_mut().run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    h.run_steps(4);
    for label in ["Width", "Height", "X position", "Y position"] {
        assert!(!field(&h, label).accesskit_node().is_disabled(), "{label}: raster edits remain available");
    }
}

#[test]
fn properties_follow_live_distort_skew_and_perspective_without_a_document_edit() {
    for (id, quad, expected) in [
        ("edit.transform.distort", [[200.0, 150.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [646.0, 363.0, 154.0, 137.0]),
        ("edit.transform.skew", [[200.0, 100.0], [900.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [700.0, 400.0, 150.0, 100.0]),
        ("edit.transform.perspective", [[200.0, 100.0], [700.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [642.0, 400.0, 158.0, 100.0]),
    ] {
        let (app, _) = app();
        let mut h = harness(app);
        begin(&mut h, id);
        let revision = h.state().session.active().unwrap().revision;
        let version = crate::panels::region_versions::panel(h.state(), "properties");
        h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| b.quad = quad.map(|[x, y]| (x, y).into()));
        assert_eq!(h.state().session.active().unwrap().revision, revision);
        assert_ne!(crate::panels::region_versions::panel(h.state(), "properties"), version, "a canvas edit invalidates the panel's replay");
        h.run_steps(4);
        assert_eq!(values(&h), expected, "{id}: transformed layer geometry excludes the empty corners of the enclosing box");
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
        assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    }
}

#[test]
fn returning_to_one_selected_layer_restores_its_own_bounds() {
    let (app, ids) = app();
    app.ctx().add_plugin(AccessAudit::default());
    let mut h = harness(app);
    assert_eq!(values(&h), [700.0, 400.0, 100.0, 100.0]);
    h.state_mut().run("layer.select", json!({"layer": ids[1]})).unwrap();
    h.run_steps(4);
    assert_eq!(values(&h), [300.0, 200.0, 500.0, 300.0]);
    h.state_mut().run("layer.select", json!({"layer": ids[0]})).unwrap();
    h.run_steps(4);
    assert_eq!(values(&h), [200.0, 200.0, 100.0, 100.0]);
}

#[test]
fn typing_an_absolute_position_keeps_editing_the_active_layer() {
    let (app, ids) = app();
    let mut h = harness(app);
    field(&h, "X position").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("200".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(LayerId(ids[0])).unwrap().surface().unwrap().content_bounds().x0, 100);
    assert_eq!(st.doc.layer(LayerId(ids[1])).unwrap().surface().unwrap().content_bounds().x0, 200);
}

/// Observes the unchanged update before kittest validates it. It never edits or drops nodes.
#[derive(Default)]
struct AccessAudit {
    pass: usize,
    root: Option<egui::accesskit::NodeId>,
    live: std::collections::HashMap<egui::accesskit::NodeId, egui::accesskit::Node>,
    parents: std::collections::HashMap<egui::accesskit::NodeId, Vec<String>>,
}

impl egui::Plugin for AccessAudit {
    fn debug_name(&self) -> &'static str {
        "Properties selection accessibility audit"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some(update) = output.platform_output.accesskit_update.as_ref() else { return };
        self.pass += 1;
        if let Some(tree) = &update.tree {
            self.root = Some(tree.root);
        }
        let previous = self.live.clone();
        for (id, node) in &update.nodes {
            self.live.insert(*id, node.clone());
        }
        let mut reached = std::collections::HashSet::new();
        let mut pending: Vec<_> = self.root.into_iter().collect();
        while let Some(id) = pending.pop() {
            if reached.insert(id)
                && let Some(node) = self.live.get(&id)
            {
                pending.extend(node.children().iter().copied());
            }
        }
        // Temporary failing-fixture trace: distinguish a lost frontend parent from a replayed subtree.
        // Keep this limited to the three updates around the known docked selection transition.
        if (14..=16).contains(&self.pass) {
            let memo: Vec<_> = craft::ui::runtime::measure::last_pass_memo_runs(ctx)
                .into_iter()
                .filter(|(name, _, _)| name.contains("BarKey") || name.contains("Panel") || name.contains("Properties"))
                .collect();
            eprintln!(
                "ACCESS FRAME pass={} cumulative={} index={} discard={} root={:?} memo={memo:?}",
                self.pass,
                ctx.cumulative_pass_nr(),
                ctx.current_pass_index(),
                ctx.will_discard(),
                self.root
            );
            for (phase, nodes) in [("before", &previous), ("after", &self.live)] {
                let mut lineage: std::collections::HashSet<_> =
                    nodes.iter().filter(|(_, node)| node.label() == Some("Align and distribute")).map(|(id, _)| *id).collect();
                loop {
                    let parents: Vec<_> =
                        nodes.iter().filter(|(_, node)| node.children().iter().any(|child| lineage.contains(child))).map(|(id, _)| *id).collect();
                    let count = lineage.len();
                    lineage.extend(parents);
                    if lineage.len() == count {
                        break;
                    }
                }
                // A removed edge will not be in the reverse lineage. Include Window roots to expose that removal.
                lineage.extend(nodes.iter().filter(|(_, node)| node.role() == Role::Window).map(|(id, _)| *id));
                let mut lineage: Vec<_> = lineage.into_iter().collect();
                lineage.sort_by_key(|id| id.0);
                for id in lineage {
                    if let Some(node) = nodes.get(&id) {
                        eprintln!(
                            "ACCESS LINEAGE pass={} phase={phase} node={id:?} role={:?} label={:?} reachable={} updated={} children={:?}",
                            self.pass,
                            node.role(),
                            node.label(),
                            reached.contains(&id),
                            update.nodes.iter().any(|(changed, _)| *changed == id),
                            node.children()
                        );
                    }
                }
            }
        }
        for (id, node) in &update.nodes {
            if !reached.contains(id) && !previous.contains_key(id) {
                eprintln!("ACCESS AUDIT pass={} detached={id:?} role={:?} label={:?} children={:?}", self.pass, node.role(), node.label(), node.children());
                eprintln!("ACCESS AUDIT former parents={:?}", self.parents.get(id));
                for (parent_id, parent) in &update.nodes {
                    if parent.children().contains(id) {
                        eprintln!("ACCESS AUDIT incoming parent={parent_id:?} role={:?} label={:?}", parent.role(), parent.label());
                    }
                }
                for (parent_id, parent) in &previous {
                    if parent.children().contains(id) {
                        eprintln!("ACCESS AUDIT previous parent={parent_id:?} role={:?} label={:?}", parent.role(), parent.label());
                    }
                }
            }
        }
        for (id, node) in &update.nodes {
            for child in node.children() {
                let entry = format!("pass={} parent={id:?} role={:?} label={:?}", self.pass, node.role(), node.label());
                let parents = self.parents.entry(*child).or_default();
                if parents.last() != Some(&entry) {
                    parents.push(entry);
                }
            }
        }
        self.live.retain(|id, _| reached.contains(id));
    }
}

#[test]
fn properties_ignore_a_different_documents_transform_when_layer_ids_are_reused() {
    let (mut app, ids) = app();
    let owner = app.session.active().unwrap().doc.id;
    let layers = app.session.active().unwrap().doc.layers.clone();
    app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    assert_ne!(owner, other);
    // Native copies can keep their layer IDs; the document identity still differs.
    app.session
        .edit("fixture copy", move |doc, _| {
            doc.layers = layers;
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": ids[0]})).unwrap();
    app.run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    app.session.set_active(0);
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.distort", json!({})).unwrap();
    assert_eq!(app.transform_preview.as_ref().unwrap().doc.id, owner);
    let quad = app.ui.transform.as_ref().unwrap().quad_array().map(|[x, y]| [x + 120.0, y + 70.0]);
    app.ui.transform.as_mut().unwrap().edit_box(|b| b.quad = quad.map(|[x, y]| (x, y).into()));
    let bounds = |app: &PhotocraftApp| {
        let state = app.session.active().unwrap();
        super::transform_bounds(app, state.doc.layer(LayerId(ids[1])).unwrap()).unwrap()
    };
    let stored = [100.0, 100.0, 800.0, 500.0];
    let live = bounds(&app);
    assert_ne!(live, stored, "the owning document must still show its translated live box");
    app.session.set_active(1);
    assert_eq!(app.session.active().unwrap().doc.id, other);
    assert_eq!(app.ui.transform.as_ref().unwrap().layer, ids[1], "the colliding layer ID alone matches");
    assert_eq!(bounds(&app), stored, "the other document uses its stored geometry before transform cleanup");
    app.session.set_active(0);
    assert_eq!(bounds(&app), live, "returning to the owner retains the live geometry");
    let preview = app.transform_preview.take().unwrap();
    assert_eq!(bounds(&app), stored, "without an owning preview there is no live geometry to borrow");
    app.transform_preview = Some(preview);
    crate::transform_tool::cancel(&mut app);
}
