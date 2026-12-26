//! #25351: with a type layer in the Free Transform box, ⌘ (Ctrl) on a corner shears the box, as measured in the
//! reference application, instead of scaling it.

use craft::host::target::Os;
use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

/// Free Transform over the red square "A" (100, 100 to 300, 300), with a line of type below it when `typed`.
fn open(typed: bool) -> (Box<PhotocraftApp>, LayerId, Option<LayerId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.panels.context_task_bar = false;
    app.ui.tool = crate::state::Tool::Move;
    let square = LayerId(app.run("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let text = typed.then(|| {
        let id = app.run("type.create", json!({"x": 150, "y": 600, "text": "Hello", "size": 60})).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.select", json!({"layer": square.0, "mode": "add"})).unwrap();
        LayerId(id)
    });
    let ctx = app.ctx().clone();
    craft::ui::testing::windows::set_os(&ctx, Os::Windows);
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    testing::shown(&mut app);
    (app, square, text)
}

fn quad(app: &PhotocraftApp) -> [[f64; 2]; 4] {
    app.ui.transform.as_ref().expect("Free Transform is open").session.quad().map(|p| [p.x, p.y])
}

/// Drags the top-left corner by (100, 50) with `mods` held; the box before and after.
fn drag_corner(app: &mut PhotocraftApp, mods: Modifiers) -> [[[f64; 2]; 4]; 2] {
    let before = quad(app);
    let [x, y] = before[0];
    let to = [x + 100.0, y + 50.0];
    testing::press(app, [x, y], mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
    [before, quad(app)]
}

/// How far each corner went, to a tenth of a pixel.
fn moves([before, after]: [[[f64; 2]; 4]; 2]) -> [[f64; 2]; 4] {
    std::array::from_fn(|k| std::array::from_fn(|axis| ((after[k][axis] - before[k][axis]) * 10.0).round() / 10.0))
}

fn bounds(app: &PhotocraftApp, layer: LayerId) -> Rect {
    app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().content_bounds()
}

#[test]
fn ctrl_corner_with_a_type_layer_shears_the_top_edge_and_keeps_the_type_live() {
    let (mut app, square, text) = open(true);
    let text = text.unwrap();
    let past = app.session.active().unwrap().history.past_len();

    let quads = drag_corner(&mut app, CTRL);

    assert_eq!(moves(quads), [[100.0, 50.0], [100.0, 50.0], [0.0, 0.0], [0.0, 0.0]], "the whole top edge follows the corner");

    super::commit(&mut app);
    let active = app.session.active().unwrap();
    assert_eq!((active.history.past_len(), active.history.undo_label()), (past + 1, Some("Free Transform")));
    assert!(matches!(&active.doc.layer(text).unwrap().content, LayerContent::Text(_)), "the type stays live");
    // The square keeps its place in the box: its rows move by their share of the way up from the still bottom edge.
    let [top, bottom] = [quads[0][0][1], quads[0][2][1]];
    let share = |y: f64| (bottom - y) / (bottom - top);
    let want = [100.0 + 100.0 * share(300.0), 100.0 + 50.0 * share(100.0), 300.0 + 100.0 * share(100.0), 300.0 + 50.0 * share(300.0)];
    let got = bounds(&app, square);
    for (got, want) in [got.x0, got.y0, got.x1, got.y1].into_iter().zip(want) {
        assert!((f64::from(got) - want).abs() <= 1.5, "the square lies at {got:?}, not at {want:?}");
    }
}

#[test]
fn ctrl_corner_without_type_still_moves_the_corner_alone() {
    let (mut app, ..) = open(false);
    assert_eq!(moves(drag_corner(&mut app, CTRL)), [[100.0, 50.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]]);
}
