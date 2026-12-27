//! #27215: "..." in the Move tool's options bar opens a compact panel of icons, and the gear's three options are on
//! by default, saved and reset with the tool.

use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{Tool, ToolOptions};
use craft::ui::bars::AlignAction;

const BAR: [&str; 8] = [
    "Align left edges",
    "Align horizontal centers",
    "Align right edges",
    "Distribute vertically",
    "Align top edges",
    "Align vertical centers",
    "Align bottom edges",
    "Distribute horizontally",
];
const ALIGN: [&str; 6] = [BAR[0], BAR[1], BAR[2], BAR[4], BAR[5], BAR[6]];
const DISTRIBUTE: [&str; 6] = [
    "Distribute top edges",
    "Distribute vertical centers",
    "Distribute bottom edges",
    "Distribute left edges",
    "Distribute horizontal centers",
    "Distribute right edges",
];

type App = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with the Move tool and three painted layers, `selected` of them selected. Their heights differ, so
/// distributing the tops, the centres and the bottoms moves the middle layer to different places.
fn app(selected: usize) -> (App, Vec<LayerId>) {
    let mut layers = Vec::new();
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 120, "height": 120})).unwrap();
        for rect in [Rect::new(0, 0, 10, 10), Rect::new(12, 40, 32, 60), Rect::new(70, 60, 100, 100)] {
            app.run("layer.new.layer", json!({})).unwrap();
            app.session
                .edit("paint", |doc, a| {
                    doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            layers.push(app.session.active().unwrap().active_layer.unwrap());
        }
        app.run("layer.select", json!({"layer": layers[0].0})).unwrap();
        for id in &layers[1..selected] {
            app.run("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
        }
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(5);
    (h, layers)
}

/// The rects of the nodes named `label` in the bar and the panel under it, top to bottom.
fn rects(h: &App, label: &str) -> Vec<egui::Rect> {
    // The Properties panel shows the same bar at the right; the options bar and its panel are left of it.
    let mut found: Vec<egui::Rect> = h.query_all_by_label(label).map(|node| node.rect()).filter(|rect| rect.right() < 1200.0).collect();
    found.sort_by(|a, b| a.top().total_cmp(&b.top()));
    found
}

/// The one icon named `label` in the open panel, below the bar: its rect and whether it is greyed.
fn panel_icon(h: &App, label: &str) -> (egui::Rect, bool) {
    let bar = rects(h, BAR[0])[0];
    let icons: Vec<_> = h
        .query_all_by_label(label)
        .map(|node| (node.rect(), node.accesskit_node().is_disabled()))
        .filter(|(rect, _)| rect.right() < 1200.0 && rect.top() > bar.bottom())
        .collect();
    assert_eq!(icons.len(), 1, "{label} is in the panel once");
    icons[0]
}

/// Presses and releases the pointer on the options bar's "...": the one just after its last align button.
fn click_more(h: &mut App) {
    let after = rects(h, BAR[7])[0];
    let more = h
        .query_all_by_label("More")
        .map(|node| node.rect())
        .filter(|rect| (rect.center().y - after.center().y).abs() < 4.0 && rect.left() >= after.right())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the bar's More button");
    click_at(h, more.center());
}

fn click_at(h: &mut App, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    h.drag_at(pos);
    h.run_steps(1);
    h.drop_at(pos);
    h.run_steps(4);
}

fn open(h: &App) -> bool {
    !rects(h, DISTRIBUTE[0]).is_empty()
}

fn top(h: &App, id: LayerId) -> i32 {
    let doc = &h.state().session.active().unwrap().doc;
    photocraft_compose::bounds::content_bounds(doc.layer(id).unwrap().surface().unwrap()).y0
}

#[test]
fn more_opens_a_panel_of_icons_in_the_align_and_distribute_groups() {
    let (mut h, _) = app(2);
    let bar: Vec<f32> = BAR.iter().map(|label| rects(&h, label)[0].left()).collect();
    assert!(bar.is_sorted_by(|a, b| a < b), "the bar runs in order: {bar:?}");
    assert!(!open(&h));
    click_more(&mut h);
    let row = |labels: [&str; 6]| labels.map(|label| panel_icon(&h, label).0);
    let (align, distribute) = (row(ALIGN), row(DISTRIBUTE));
    for icons in [align, distribute] {
        assert!(icons.windows(2).all(|pair| pair[0].right() <= pair[1].left() && pair[0].top() == pair[1].top()), "one row in order: {icons:?}");
    }
    assert!(align[0].bottom() < distribute[0].top(), "Align is above Distribute");
    // Each icon is greyed as its command is in the Layer menu: two layers can be aligned but not distributed.
    let groups = [(ALIGN, AlignAction::ALIGN.as_slice()), (DISTRIBUTE, &AlignAction::DISTRIBUTE[..6])];
    for (label, action) in groups.into_iter().flat_map(|(labels, actions)| labels.into_iter().zip(actions)) {
        let id = super::align_bar::command_id(*action).unwrap();
        assert_eq!(!panel_icon(&h, label).1, crate::menus::is_enabled(h.state(), id), "{label}");
    }
    assert!(!panel_icon(&h, ALIGN[0]).1 && panel_icon(&h, DISTRIBUTE[0]).1);
}

#[test]
fn a_panel_icon_runs_its_command_and_only_a_second_click_on_more_closes_the_panel() {
    let (mut h, layers) = app(3);
    let tops = |h: &App| [0, 1, 2].map(|at| top(h, layers[at]));
    assert_eq!(tops(&h), [0, 40, 60]);
    click_more(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(open(&h), "Escape leaves the panel open");
    let icon = panel_icon(&h, DISTRIBUTE[0]).0.center();
    click_at(&mut h, icon);
    assert_eq!(tops(&h), [0, 30, 60], "the middle layer's top is halfway between the others");
    assert!(open(&h), "the panel stays for the next command");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(open(&h), "Escape with an icon focused leaves the panel open");
    click_more(&mut h);
    assert!(!open(&h));
}

#[test]
fn the_gears_options_are_on_by_default_saved_and_reset_with_the_move_tool() {
    let flags = |o: &ToolOptions| [o.move_show_hover_bounds, o.move_expand_group_on_click, o.move_show_layers_hover_bounds];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = Tool::Move;
    assert_eq!(flags(&app.ui.tool_options), [true; 3]);
    let options = &mut app.ui.tool_options;
    (options.move_show_hover_bounds, options.move_expand_group_on_click, options.move_show_layers_hover_bounds) = (false, false, false);
    let saved = serde_json::to_value(&app.ui.tool_options).unwrap();
    assert_eq!(flags(&serde_json::from_value(saved).unwrap()), [false; 3], "saved with the tool options");
    crate::tool_reset::invoke(&mut app, crate::tool_reset::RESET, &json!({})).unwrap().unwrap();
    assert_eq!(flags(&app.ui.tool_options), [true; 3], "Reset Tool turns them on again");
}
