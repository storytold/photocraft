//! What the Layers panel's events do, driven as the panel reports them: the lock column, thumbnail
//! clicks, footer and drop events, the row menu's values, and activations. Each trial sends
//! `LayersEvent`s through `apply_layers_events`, so the commands, targets and prompts run as they do
//! from the panel.

use craft::behavior::{EditEvent, Mixed, SelectionChange};
use craft::keymap::Mods;
use craft::layers::ui::panel::{
    ActivateOn, LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerSelect, LayerToggle, LayersEvent, LayersFooterAction, LayersFooterButton, MaskMove,
    MenuTarget, RowTransfer, SubRowMove,
};
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LayerTree, SubRowGroup};
use craft::ui::list::ThumbSize;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::super::layers_tree::{self, PhotoLayers};
use super::{apply_layers_events, menu_pick};
use crate::PhotocraftApp;

type Event = LayersEvent<LayerId>;

// ------------------------------------------------------------------------------------ fixtures

/// A 200×100 document: "Masked" (pixel + vector mask) and a "Badge" shape layer; "Masked" is active.
/// Returns the session and both layer ids.
pub(crate) fn session() -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let masked = s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": masked})).unwrap();
    let path = json!({"subpaths": [{"knots": [[20, 10], [120, 10], [120, 90], [20, 90]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": masked, "path": path})).unwrap();
    let shape =
        s.execute("shape.create", json!({"kind": "rect", "rect": [140, 20, 40, 40], "fill": "#cc3333", "name": "Badge"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": masked})).unwrap();
    (s, masked, shape)
}

/// [`session`] with a black dot painted into the layer mask at (50, 50).
pub(crate) fn dotted() -> (Session, u64, u64) {
    let (mut s, masked, shape) = session();
    s.execute("paint.stroke", json!({"points": [[50, 50]], "size": 20, "hardness": 1.0, "color": "#000000", "target": "mask"})).unwrap();
    (s, masked, shape)
}

/// Smart objects "Smart A" (Gaussian Blur, then Offset) and "Smart B" (no filters), and the pixel
/// layer "Pixels" on top (active): the session and the ids of A, B and Pixels.
fn smart_session() -> (Session, u64, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let smart = |s: &mut Session, name: &str| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "black"})).unwrap();
        let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.setProps", json!({"layer": id, "name": name})).unwrap();
        id
    };
    let a = smart(&mut s, "Smart A");
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 2})).unwrap();
    let b = smart(&mut s, "Smart B");
    let c = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": c, "name": "Pixels"})).unwrap();
    (s, a, b, c)
}

fn app_of(s: Session) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.background_jobs = false;
    // The app's first frame binds the Paths panel selection to the open document.
    app.sync_views();
    app
}

/// Sends each event in its own pass on the app's context, so a later event reads what the earlier ones did.
fn send(app: &mut PhotocraftApp, events: Vec<Event>) {
    let ctx = app.ctx().clone();
    for event in events {
        apply_layers_events(app, &ctx, vec![event]);
    }
}

fn layer(app: &PhotocraftApp, id: u64) -> photocraft_doc::Layer {
    app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().clone()
}

fn active(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().unwrap().active_layer
}

fn mods(shift: bool, alt: bool, cmd: bool) -> Mods {
    Mods { shift, alt, cmd, ..Mods::NONE }
}

/// A one-step change of `after`.
fn set<T>(after: T) -> EditEvent<T> {
    EditEvent::set(Mixed::Mixed, after, "test".into(), None)
}

fn select(ids: &[u64], part: Option<LayerPart>) -> Event {
    LayersEvent::Select(LayerSelect::new(SelectionChange::Set(ids.iter().map(|&id| LayerId(id)).collect()), part))
}

/// A click on a Smart Filter row of `layer`: it picks the layer and the row.
fn select_filter(app: &PhotocraftApp, layer: u64, command: &str) -> Event {
    let row = LayerRowKey::Filters(LayerId(layer), Some(filter_row(app, layer, command)));
    LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![LayerId(layer)]), None).on_row(&row))
}

fn thumb(layer: u64, part: LayerPart, mods: Mods) -> Event {
    LayersEvent::thumb_click(LayerId(layer), part, mods)
}

fn dropped(drop: LayerDrop<LayerId>) -> Event {
    LayersEvent::Drop(set(drop))
}

fn filter_commands(app: &PhotocraftApp, layer_id: u64) -> Vec<String> {
    match &layer(app, layer_id).content {
        LayerContent::Smart(sm) => sm.smart_filters.iter().map(|f| f.command.clone()).collect(),
        _ => Vec::new(),
    }
}

/// The row a smart filter shows in: the stack lists the last filter first, so the filter at document
/// index `i` of `n` is row `n - 1 - i` (A's two filters: Gaussian Blur is index 0, row 1; Offset is
/// index 1, row 0).
fn filter_row(app: &PhotocraftApp, layer_id: u64, command: &str) -> usize {
    let commands = filter_commands(app, layer_id);
    let index = commands.iter().position(|c| c == command).expect("the filter is recorded");
    commands.len() - 1 - index
}

const BLUR: &str = "filter.blur.gaussianBlur";
const OFFSET: &str = "filter.other.offset";

fn mask_view(app: &PhotocraftApp) -> Value {
    photocraft_engine::inspect::document(app.session.active().unwrap())["layerMaskView"].clone()
}

pub(crate) fn canvas_px(app: &PhotocraftApp) -> Option<Vec<egui::Color32>> {
    let st = app.session.active().unwrap();
    let look = crate::channel_view::Look::of(&app.session, st);
    crate::channel_view::render(&st.doc, &st.channel_view, photocraft_geom::Rect::new(0, 0, 200, 100), 1, look, st.active_layer)
}

fn selection_bounds(app: &PhotocraftApp) -> (i32, i32, u32, u32) {
    let b = app.session.active().unwrap().doc.selection.clone().expect("a selection").content_bounds();
    (b.x0, b.y0, b.width(), b.height())
}

// ------------------------------------------------------------------------------------ lock column

/// #76: the Lock column on the Background makes it a normal layer in one click (so the Eraser is
/// not shut out), and on a layer with a lock one click clears every lock.
#[test]
fn lock_column_converts_the_background_and_unlocks_in_one_click() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = app_of(Session::new());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.run("tools.setColors", json!({"background": "#ff0000"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 12, "hardness": 1.0}})).unwrap();
    let lock = |app: &mut PhotocraftApp| {
        let id = app.session.active().unwrap().doc.layers[0].id;
        let toggle = LayerToggle::new(vec![LayerRowKey::Layer(id)], LayerColumn::Lock, set(true));
        apply_layers_events(app, &ctx, vec![LayersEvent::Toggle(toggle)]);
    };
    lock(&mut app);
    let l = &app.session.active().unwrap().doc.layers[0];
    assert_eq!(l.name, "Layer 0", "the Background became a normal layer");
    assert!(!l.locks.any());
    app.ui.tool = crate::state::Tool::Eraser;
    let m = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 40.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 40.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 40.0 }, m);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.layers[0].surface().unwrap().rgba(50, 40)[3], 0.0, "the Eraser erased to transparency");
    // A layer with only transparency locked, then one with every lock: one click clears them.
    for locks in [json!({"transparency": true}), json!({"all": true})] {
        app.run("layer.setProps", json!({"locks": locks})).unwrap();
        assert!(app.session.active().unwrap().doc.layers[0].locks.any());
        lock(&mut app);
        assert!(!app.session.active().unwrap().doc.layers[0].locks.any(), "{locks}");
    }
}

// ------------------------------------------------------------------------------------ thumbnails

/// One table of thumbnail clicks and selects: each row sends its events, one pass each, and checks
/// the commands' outcome and the targets.
#[test]
fn thumb_clicks_pick_commands_and_targets() {
    type Setup = fn() -> (Session, u64, u64);
    type Case = (&'static str, Setup, fn(u64, u64) -> Vec<Event>, fn(&PhotocraftApp, u64, u64));
    const BLACK: egui::Color32 = egui::Color32::BLACK;
    /// "Masked" (a) and "Badge" (b) with a rectangle selected, so the ⌘-click operations have something to combine with.
    fn with_selection(command: &'static str, params: Value) -> (Session, u64, u64) {
        let (mut s, a, b) = session();
        s.execute(command, params).unwrap();
        (s, a, b)
    }
    /// An adjustment layer with both masks over "Masked": the table's `a` is the adjustment, `b` "Masked".
    fn adjustment(command: &str) -> (Session, u64, u64) {
        let (mut s, masked, _) = session();
        s.execute(command, json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        let path = json!({"subpaths": [{"knots": [[20, 10], [120, 10], [120, 90], [20, 90]]}]});
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": path})).unwrap();
        (s, id, masked)
    }
    let cases: Vec<Case> = vec![
        (
            "⇧-click disables a mask",
            session,
            |a, _| vec![thumb(a, LayerPart::LayerMask, Mods::SHIFT), thumb(a, LayerPart::VectorMask, Mods::SHIFT)],
            |app, a, _| {
                let l = layer(app, a);
                assert!(!l.mask.unwrap().enabled && !l.vector_mask.unwrap().enabled);
            },
        ),
        (
            "⌥-click views the mask in gray",
            dotted,
            |a, _| vec![thumb(a, LayerPart::LayerMask, Mods::ALT)],
            |app, a, _| {
                assert_eq!(mask_view(app), json!({"layer": a, "mode": "gray"}));
                let px = canvas_px(app).expect("the canvas shows the mask");
                assert_eq!(px[50 * 200 + 50], BLACK, "hidden reads black");
                assert_eq!(px[10 * 200 + 150], egui::Color32::WHITE, "revealed reads white");
            },
        ),
        (
            "⌥-click again returns to the composite",
            dotted,
            |a, _| vec![thumb(a, LayerPart::LayerMask, Mods::ALT), thumb(a, LayerPart::LayerMask, Mods::ALT)],
            |app, _, _| {
                assert_eq!(mask_view(app), Value::Null);
                assert!(canvas_px(app).is_none());
            },
        ),
        (
            "a plain click on the layer thumbnail leaves the mask view and targets the pixels",
            dotted,
            |a, _| vec![thumb(a, LayerPart::LayerMask, Mods::ALT), select(&[a], Some(LayerPart::Pixels))],
            |app, _, _| {
                assert_eq!(mask_view(app), Value::Null);
                assert!(!app.ui.mask_target);
            },
        ),
        (
            "⇧⌥-click shows a rubylith and keeps the mask enabled",
            dotted,
            |a, _| vec![thumb(a, LayerPart::LayerMask, mods(true, true, false))],
            |app, a, _| {
                assert_eq!(mask_view(app), json!({"layer": a, "mode": "overlay"}));
                let px = canvas_px(app).unwrap();
                assert_eq!(px[50 * 200 + 50], egui::Color32::from_rgba_premultiplied(128, 0, 0, 128), "50% red over hidden areas");
                assert_eq!(px[10 * 200 + 150], egui::Color32::TRANSPARENT, "the composite shows through elsewhere");
                assert!(layer(app, a).mask.unwrap().enabled);
            },
        ),
        (
            "⌘-click a vector mask loads its path as a selection and keeps the target",
            session,
            |a, _| vec![thumb(a, LayerPart::VectorMask, Mods::CMD)],
            |app, _, _| {
                assert_eq!(selection_bounds(app), (20, 10, 100, 80));
                assert!(!app.ui.vector_mask_target, "⌘-click doesn't retarget");
            },
        ),
        (
            "⌘⇧-click adds the path to the selection",
            || with_selection("select.rect", json!({"x": 150, "y": 50, "width": 4, "height": 4})),
            |a, _| vec![thumb(a, LayerPart::VectorMask, mods(true, false, true))],
            |app, _, _| {
                let sel = app.session.active().unwrap().doc.selection.clone().unwrap();
                assert!(sel.sample_channel(60, 50, 0) > 0.99 && sel.sample_channel(151, 51, 0) > 0.99, "added");
            },
        ),
        (
            "⌘⌥-click subtracts the path",
            || with_selection("select.all", json!({})),
            |a, _| vec![thumb(a, LayerPart::VectorMask, mods(false, true, true))],
            |app, _, _| {
                let sel = app.session.active().unwrap().doc.selection.clone().unwrap();
                assert!(sel.sample_channel(60, 50, 0) < 0.01 && sel.sample_channel(150, 50, 0) > 0.99, "subtracted");
            },
        ),
        (
            "⌘⇧⌥-click intersects the path",
            || with_selection("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})),
            |a, _| vec![thumb(a, LayerPart::VectorMask, mods(true, true, true))],
            |app, _, _| assert_eq!(selection_bounds(app), (100, 10, 20, 80)),
        ),
        (
            "mask view gestures without a mask do nothing",
            session,
            |a, b| vec![thumb(a, LayerPart::VectorMask, Mods::ALT), thumb(b, LayerPart::LayerMask, Mods::ALT), thumb(b, LayerPart::LayerMask, Mods::SHIFT)],
            |app, _, b| {
                assert_eq!(mask_view(app), Value::Null);
                assert!(layer(app, b).mask.is_none());
                assert!(!app.ui.status_error, "{}", app.ui.status);
            },
        ),
        (
            "the mask thumbnail targets the layer mask",
            session,
            |a, _| vec![select(&[a], Some(LayerPart::LayerMask))],
            |app, _, _| assert!(app.ui.mask_target && !app.ui.vector_mask_target),
        ),
        (
            "the vector mask thumbnail targets the vector mask and its path",
            session,
            |a, _| vec![select(&[a], Some(LayerPart::VectorMask))],
            |app, _, _| {
                assert!(app.ui.vector_mask_target && !app.ui.mask_target);
                assert_eq!(app.ui.selected_path.as_deref(), Some("layer"), "the Paths panel selects its path");
            },
        ),
        (
            "the layer thumbnail takes the target back from a mask",
            session,
            |a, _| vec![select(&[a], Some(LayerPart::VectorMask)), select(&[a], Some(LayerPart::LayerMask)), select(&[a], Some(LayerPart::Pixels))],
            |app, _, _| assert!(!app.ui.mask_target && !app.ui.vector_mask_target),
        ),
        (
            "selecting an adjustment layer from another layer targets its mask",
            || adjustment("layer.newAdjustmentLayer.curves"),
            |a, b| vec![select(&[b], None), select(&[a], None)],
            |app, a, _| {
                assert_eq!(active(app), Some(LayerId(a)));
                assert!(app.ui.mask_target && !app.ui.vector_mask_target);
                assert_eq!(crate::canvas::paint_target(app), json!("mask"));
            },
        ),
        (
            "selecting a masked pixel layer by its row targets its contents",
            || adjustment("layer.newAdjustmentLayer.hueSaturation"),
            |a, b| vec![select(&[a], None), select(&[b], None)],
            |app, _, b| {
                assert_eq!(active(app), Some(LayerId(b)));
                assert!(!app.ui.mask_target && !app.ui.vector_mask_target);
            },
        ),
        (
            "the filter mask thumbnail targets the filter mask",
            || {
                let (s, a, b, _) = smart_session();
                (s, a, b)
            },
            |a, _| vec![select(&[a], Some(LayerPart::FilterMask))],
            |app, _, _| assert!(app.filter_mask_targeted()),
        ),
        (
            "a plain click on the filter mask thumbnail picks the smart object and targets it",
            || {
                let (s, a, b, _) = smart_session();
                (s, a, b)
            },
            |a, _| vec![thumb(a, LayerPart::FilterMask, Mods::NONE)],
            |app, a, _| {
                assert_eq!(active(app), Some(LayerId(a)));
                assert!(app.filter_mask_targeted());
            },
        ),
    ];
    for (case, setup, events, after) in cases {
        let (s, a, b) = setup();
        let mut app = app_of(s);
        send(&mut app, events(a, b));
        eprintln!("{case}");
        after(&app, a, b);
    }
}

// ------------------------------------------------------------------------------------ footer and drops

/// Rules with bug history the footer tests do not cover: Delete with a Smart Filter picked (#4751),
/// the smart object's own row clearing the pick, and filters moved or copied by a drop.
#[test]
fn footer_and_drop_events_follow_the_targets() {
    let fresh = || {
        let (s, a, b, c) = smart_session();
        (app_of(s), a, b, c)
    };
    let picked = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer)
    };

    // A click on a filter row picks the filter and makes its smart object active (the layer index is
    // the row counted from the other end).
    let (mut app, a, _, c) = fresh();
    assert_eq!(active(&app), Some(LayerId(c)));
    let ev = select_filter(&app, a, BLUR);
    send(&mut app, vec![ev]);
    assert_eq!(active(&app), Some(LayerId(a)), "the smart object becomes active");
    assert_eq!(picked(&app), Some((a, Some(0))), "Gaussian Blur is index 0");
    // Another layer: the filter is no longer picked.
    send(&mut app, vec![select(&[c], None)]);
    assert_eq!(picked(&app), None);

    // #4751: Delete with a filter picked removes that filter, not the smart object, and the pick does not
    // carry over to the filter now at its index.
    let (mut app, a, _, _) = fresh();
    let ev = select_filter(&app, a, BLUR);
    send(&mut app, vec![ev]);
    send(&mut app, vec![LayersEvent::Footer(LayersFooterAction::delete(true))]);
    assert_eq!(filter_commands(&app, a), [OFFSET]);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 4, "no layer was deleted");
    assert_eq!(picked(&app), None);
    send(&mut app, vec![LayersEvent::Footer(LayersFooterAction::delete(true))]);
    assert_eq!(filter_commands(&app, a), [OFFSET], "the second Delete takes no filter");

    // The smart object's own row leaves its filters: nothing is picked.
    let (mut app, a, _, _) = fresh();
    let ev = select_filter(&app, a, OFFSET);
    send(&mut app, vec![ev, select(&[a], None)]);
    assert_eq!(picked(&app), None);
    assert_eq!(filter_commands(&app, a).len(), 2, "the filters stay");

    // Filters dropped on the footer's Delete: a filter's row removes it, the Smart Filters row clears them all.
    let (mut app, a, _, _) = fresh();
    let row = LayerRowKey::Filters(LayerId(a), Some(filter_row(&app, a, OFFSET)));
    send(&mut app, vec![LayersEvent::footer_drop(LayersFooterButton::Delete, vec![row])]);
    assert_eq!(filter_commands(&app, a), [BLUR]);
    send(&mut app, vec![LayersEvent::footer_drop(LayersFooterButton::Delete, vec![LayerRowKey::Filters(LayerId(a), None)])]);
    assert!(filter_commands(&app, a).is_empty());

    // A drop within the stack: Gaussian Blur (row 1) onto row 0 lands above Offset's row, so the document order
    // is [Offset, Blur] and the moved filter (now index 1) stays picked.
    let (mut app, a, _, _) = fresh();
    let from = filter_row(&app, a, BLUR);
    assert_eq!(from, 1);
    let steps = app.session.active().unwrap().history.past_len();
    send(&mut app, vec![dropped(LayerDrop::SubRows(SubRowMove::new(LayerId(a), SubRowGroup::SmartFilters, from, 0, false)))]);
    assert_eq!(filter_commands(&app, a), [OFFSET, BLUR]);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(picked(&app), Some((a, Some(1))), "the moved filter stays picked");

    // The report's case: a Camera Raw Filter ⌥-dropped on another smart object keeps its settings, and
    // activating the copy opens Camera Raw on that smart object.
    let (mut app, a, b, _) = fresh();
    send(&mut app, vec![select(&[a], None)]);
    app.run("filter.cameraRaw", json!({"exposure": 1.0, "contrast": 20})).unwrap();
    let raw = |app: &PhotocraftApp, id: u64| match &layer(app, id).content {
        LayerContent::Smart(sm) => sm.smart_filters.iter().find(|f| f.command == "filter.cameraRaw").map(|f| f.params.clone()),
        _ => None,
    };
    let row = LayerRowKey::Filters(LayerId(a), Some(filter_row(&app, a, "filter.cameraRaw")));
    send(&mut app, vec![dropped(LayerDrop::Transfer(RowTransfer::new(vec![row], LayerId(b), true)))]);
    assert_eq!(raw(&app, b), raw(&app, a), "copied with its settings");
    assert_eq!(raw(&app, b).unwrap()["exposure"], 1.0);
    send(&mut app, vec![LayersEvent::activate(LayerRowKey::Filters(LayerId(b), Some(0)), ActivateOn::Row)]);
    assert!(app.dialog_open(), "Camera Raw opened");
    assert_eq!(active(&app), Some(LayerId(b)), "on the copy's smart object");
}

/// Smart filters dropped on another layer's row: a smart object takes them, and a pixel layer is converted to one
/// first (#12991).
#[test]
fn smart_filter_drops_move_copy_or_convert() {
    let fresh = || {
        let (s, a, b, c) = smart_session();
        (app_of(s), a, b, c)
    };
    // A filter dropped on another smart object moves there; with ⌥ it is copied. A pixel layer with pixels is
    // converted to a smart object that takes the filter, in the same undo step (#12991); an empty one refuses, as
    // Convert to Smart Object does, and nothing happens.
    enum Onto {
        Smart,
        Pixels,
        Empty,
    }
    type Transfer = (&'static str, &'static str, bool, Onto, &'static [&'static str], &'static [&'static str]);
    let transfers: [Transfer; 6] = [
        ("onto another smart object: moves", OFFSET, false, Onto::Smart, &[BLUR], &[OFFSET]),
        ("⌥ onto another smart object: copies", BLUR, true, Onto::Smart, &[BLUR, OFFSET], &[BLUR]),
        ("onto a pixel layer: converts it and moves", OFFSET, false, Onto::Pixels, &[BLUR], &[OFFSET]),
        ("⌥ onto a pixel layer: converts it and copies", BLUR, true, Onto::Pixels, &[BLUR, OFFSET], &[BLUR]),
        ("onto an empty pixel layer: nothing", BLUR, false, Onto::Empty, &[BLUR, OFFSET], &[]),
        ("onto an empty pixel layer with ⌥: nothing", BLUR, true, Onto::Empty, &[BLUR, OFFSET], &[]),
    ];
    for (case, filter, copy, onto, on_a, on_b) in transfers {
        let (mut app, a, b, c) = fresh();
        if matches!(onto, Onto::Pixels) {
            app.session.execute("edit.fill", json!({"contents": "black"})).unwrap();
        }
        let steps = app.session.active().unwrap().history.past_len();
        let to = if matches!(onto, Onto::Smart) { b } else { c };
        let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &app.ui.layer_filter, false, None);
        assert!(tree.takes_smart_filters(&LayerId(to)), "{case}: the panel offers the drop");
        let row = LayerRowKey::Filters(LayerId(a), Some(filter_row(&app, a, filter)));
        send(&mut app, vec![dropped(LayerDrop::Transfer(RowTransfer::new(vec![row], LayerId(to), copy)))]);
        // The converted pixel layer is a new smart object, active as the pixel layer was.
        let target = if matches!(onto, Onto::Pixels) { active(&app).unwrap().0 } else { to };
        assert_eq!(filter_commands(&app, a), on_a.to_vec(), "{case}: Smart A");
        assert_eq!(filter_commands(&app, target), on_b.to_vec(), "{case}: the target");
        let changed = !on_b.is_empty();
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + usize::from(changed), "{case}: one undo step");
    }
}

/// Layer masks moved or copied onto a group (#10485) and refused onto a masked row, and a layer dropped into a frame.
#[test]
fn mask_and_frame_drops_follow_the_targets() {
    // #10485: a layer mask dropped on a group moves there, with ⌥ it is copied.
    for copy in [false, true] {
        let (mut s, masked, shape) = session();
        let group = s.execute("layer.groupLayers", json!({"layer": shape, "name": "Grp"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.select", json!({"layer": masked})).unwrap();
        let mut app = app_of(s);
        let mv = MaskMove::new(LayerId(masked), LayerPart::LayerMask, LayerId(group), copy);
        send(&mut app, vec![dropped(LayerDrop::Mask(mv))]);
        assert!(layer(&app, group).mask.is_some(), "copy: {copy}: the group has the mask");
        assert_eq!(layer(&app, masked).mask.is_some(), copy, "copy: {copy}: the original stays only with ⌥");
    }

    // A layer mask dropped on a row that has one asks "Replace Layer Mask?" (#16787); its own row refuses it.
    let (mut s, masked, shape) = session();
    s.execute("layer.layerMask.hideAll", json!({"layer": shape})).unwrap();
    let app = app_of(s);
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(&app, st, &app.ui.layer_filter, false, None);
    assert!(tree.accepts_mask_drop(&LayerId(masked), LayerPart::LayerMask, &LayerId(shape)), "onto a masked row");
    assert!(!tree.accepts_mask_drop(&LayerId(masked), LayerPart::LayerMask, &LayerId(masked)), "onto its own row");

    // A layer dropped into a frame becomes its content.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let pic = s.execute("layer.new.layer", json!({"name": "pic"})).unwrap()["layer"].as_u64().unwrap();
    // A frame takes a layer with pixels: an empty one has nothing to convert.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let frame = s.execute("layer.new.frame", json!({"x": 4, "y": 4, "width": 40, "height": 30})).unwrap()["layer"].as_u64().unwrap();
    let mut app = app_of(s);
    let mv = LayerMove::new(vec![LayerId(pic)], LayerId(frame), LayerPosition::Into, false);
    send(&mut app, vec![dropped(LayerDrop::Layers(mv))]);
    let content = layer(&app, frame);
    assert_eq!(content.children().map(<[_]>::len), Some(1), "the frame holds the one layer");
}

// ------------------------------------------------------------------------------------ menu picks

#[test]
fn fx_footer_menu_tracks_the_active_layer() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let mut app = app_of(s);
    let check = |app: &PhotocraftApp, enabled| {
        let st = app.session.active().unwrap();
        let tree = PhotoLayers::new(app, st, &app.ui.layer_filter, false, None);
        let footer = tree.footer();
        let entries: Vec<_> = footer.style_menu.iter().filter(|entry| entry.is_item()).collect();
        assert_eq!(entries.len(), 11);
        for entry in entries {
            let kind = entry.value().unwrap();
            let command = if kind.is_empty() { "layer.layerStyle.blendingOptions".into() } else { format!("layer.layerStyle.{kind}") };
            assert_eq!(entry.is_enabled(), enabled, "Layers panel: {command}");
            assert_eq!(crate::menus::is_enabled(app, &command), enabled, "Layer menu: {command}");
        }
    };
    check(&app, false);
    let ctx = app.ctx().clone();
    for command in ["layer.layerStyle.blendingOptions", "layer.layerStyle.dropShadow"] {
        let error = crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap_err();
        assert!(error.contains("Background"), "{command}: {error}");
    }
    send(&mut app, vec![LayersEvent::Footer(LayersFooterAction::Style("dropShadow".into()))]);
    assert!(!app.dialog_open());

    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    check(&app, true);
    send(&mut app, vec![LayersEvent::Footer(LayersFooterAction::Style("dropShadow".into()))]);
    assert!(app.dialog_open());
}

/// The row menu's `layersPanel:*` values run their rules.
#[test]
fn menu_pick_values_run_their_rules() {
    let (s, masked, _) = session();
    let mut app = app_of(s);
    let ctx = app.ctx().clone();
    let on = Some(LayerRowKey::Layer(LayerId(masked)));
    let pick = |app: &mut PhotocraftApp, row: &Option<LayerRowKey<LayerId>>, command: &str| {
        let mut actions = Vec::new();
        menu_pick(app, &ctx, &MenuTarget::new(row.clone()), command, &mut actions);
        actions
    };

    // A thumbnail size is set and saved: restoring from the saved options gives it back.
    let value = format!("{}{}", layers_tree::THUMB_SIZE, crate::layers_panel_ui::size_key(ThumbSize::Large));
    assert!(pick(&mut app, &None, &value).is_empty());
    assert_eq!(app.ui.layers_settings.options.thumbnail_size, ThumbSize::Large);
    app.ui.layers_settings.options.thumbnail_size = ThumbSize::Small;
    crate::layers_panel_ui::restore_options(&mut app);
    assert_eq!(app.ui.layers_settings.options.thumbnail_size, ThumbSize::Large, "the choice was saved");

    // A clip value runs `prefs.set` only when the preference differs.
    let now = app.session.prefs().interface.clip_thumbnails_to_layer_bounds;
    assert!(pick(&mut app, &None, &format!("{}{now}", layers_tree::CLIP_THUMBS)).is_empty(), "the same value does nothing");
    let actions = pick(&mut app, &None, &format!("{}{}", layers_tree::CLIP_THUMBS, !now));
    assert_eq!(actions, [("prefs.set".to_string(), json!({"path": "interface.clipThumbnailsToLayerBounds", "value": !now}))]);

    // Select Pixels and Load Mask build their params from the row's layer.
    assert_eq!(pick(&mut app, &on, layers_tree::SELECT_PIXELS), [("select.loadSelection".to_string(), layers_tree::select_pixels(LayerId(masked)))]);
    let actions = pick(&mut app, &on, &format!("{}add", layers_tree::LOAD_MASK));
    assert_eq!(actions, [("select.loadSelection".to_string(), json!({"channel": "mask", "layer": masked, "operation": "add"}))]);

    // Rename asks the panel to edit the row's name.
    assert!(pick(&mut app, &on, layers_tree::RENAME).is_empty());
    assert_eq!(app.layers_rename, Some(LayerId(masked)));

    // Any other value is a command that runs as the menu item does; with no row there is nothing to act on.
    assert_eq!(pick(&mut app, &on, "layer.duplicate"), [("layer.duplicate".to_string(), Value::Null)]);
    assert!(pick(&mut app, &None, "layer.duplicate").is_empty());
    assert!(pick(&mut app, &None, layers_tree::SELECT_PIXELS).is_empty());

    // As an event from the panel, Select Pixels loads the layer's pixels as the selection.
    assert!(app.session.active().unwrap().doc.selection.is_none());
    send(&mut app, vec![LayersEvent::menu(MenuTarget::new(on), layers_tree::SELECT_PIXELS)]);
    assert!(app.session.active().unwrap().doc.selection.is_some());
}

/// Lock Layers… in a layer row's menu opens the Lock Layers dialog, as the panel menu's entry does, and locks nothing
/// until OK; a lone group's Lock Group still locks at once.
#[test]
fn row_lock_layers_opens_the_dialog() {
    let (s, masked, shape) = session();
    let mut app = app_of(s);
    let on = MenuTarget::new(Some(LayerRowKey::Layer(LayerId(masked))));
    let steps = app.session.active().unwrap().history.past_len();
    send(&mut app, vec![LayersEvent::menu(on, "layer.lockLayers")]);
    let dialog = app.framework.dialogs.open_dialogs().pop().expect("a dialog opened");
    assert!(crate::layers_panel_ui::owns(dialog.key.as_deref().unwrap_or_default()), "the Lock Layers dialog");
    assert!(!layer(&app, masked).locks.any(), "nothing is locked before OK");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no history step yet");
    // The dialog opens on the layer's own locks (none), so the test ticks All itself (#30761).
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, dialog.id, "all", json!(true)).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog.id).unwrap();
    assert!(layer(&app, masked).locks.all, "OK locks the clicked layer with All ticked");

    app.run("layer.select", json!({"layer": shape})).unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = active(&app).unwrap().0;
    let dialogs = app.framework.dialogs.open_dialogs().len();
    send(&mut app, vec![LayersEvent::menu(MenuTarget::new(Some(LayerRowKey::Layer(LayerId(group)))), "layer.lockLayers")]);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), dialogs, "Lock Group opens no dialog");
    assert!(layer(&app, group).locks.any(), "Lock Group locks the group at once");
}

/// An invalid panel lock action is prechecked before the Type session can commit.
#[test]
fn rejected_panel_lock_all_keeps_the_active_type_session_open() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut app = app_of(s);
    app.ui.tool = crate::state::Tool::Type;
    crate::canvas::testing::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 50.0, y: 30.0, pressure: 1.0 }, egui::Modifiers::NONE);
    crate::canvas::testing::tool_event(&mut app, crate::canvas::ToolEvent::Up { x: 50.0, y: 30.0 }, egui::Modifiers::NONE);
    let edit = app.ui.text_edit.clone().expect("a new Type session started");
    app.run("type.edit", json!({"layer": edit.layer, "text": "Hi", "coalesce": edit.session})).unwrap();
    let ctx = app.ctx().clone();

    super::run_actions(
        &mut app,
        &ctx,
        vec![(super::COMMIT_TYPE_BEFORE_LOCK_ALL.into(), json!({"layer": edit.layer, "locks": {"all": true}, "invalid": true}))],
    );

    assert!(app.ui.text_edit.is_some(), "a rejected command must not end the Type session");
    assert_eq!(layer(&app, edit.layer).name, "Layer 1", "the provisional name remains while editing");
    assert!(!layer(&app, edit.layer).locks.all, "the rejected lock does not apply");
    assert!(app.ui.status_error, "the preflight rejection reaches the status bar");
}

/// Lock All keeps its target and session when an empty new Type layer would be deleted on commit.
#[test]
fn panel_lock_all_preserves_an_empty_new_type_layer() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut app = app_of(s);
    app.ui.tool = crate::state::Tool::Type;
    crate::canvas::testing::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 50.0, y: 30.0, pressure: 1.0 }, egui::Modifiers::NONE);
    crate::canvas::testing::tool_event(&mut app, crate::canvas::ToolEvent::Up { x: 50.0, y: 30.0 }, egui::Modifiers::NONE);
    let edit = app.ui.text_edit.clone().expect("a new Type session started");
    app.run("type.edit", json!({"layer": edit.layer, "text": "", "coalesce": edit.session})).unwrap();
    let ctx = app.ctx().clone();

    super::run_actions(&mut app, &ctx, vec![(super::COMMIT_TYPE_BEFORE_LOCK_ALL.into(), json!({"layer": edit.layer, "locks": {"all": true}}))]);

    assert!(app.ui.text_edit.is_some(), "the empty Type session stays open");
    assert!(layer(&app, edit.layer).locks.all, "Lock All applies to the still-existing target");

    // #30489: ending the edit drops the layer the tool made and keeps nothing of, whatever lock the panel put on it.
    crate::type_tool::commit(&mut app);
    assert!(app.ui.text_edit.is_none(), "the edit ends");
    assert!(app.session.active().unwrap().doc.layer(LayerId(edit.layer)).is_none(), "the empty layer is gone");
    assert!(!app.ui.status_error, "and says nothing");
}

/// #15753: the row menu follows and toggles the clicked layer's vector mask.
#[test]
fn vector_mask_toggle_in_layer_row_menu() {
    let (s, masked, other) = session();
    let mut app = app_of(s);
    let target = MenuTarget::new(Some(LayerRowKey::Layer(LayerId(masked))));
    let other_row = MenuTarget::new(Some(LayerRowKey::Layer(LayerId(other))));
    let mut multi = target.clone();
    multi.on_selection = true;
    let id = format!("{}layer.vectorMask.enabled", layers_tree::VECTOR_MASK);
    let rows = |app: &PhotocraftApp, target: &MenuTarget<LayerId>| {
        let st = app.session.active().unwrap();
        let tree = PhotoLayers::new(app, st, &app.ui.layer_filter, false, None);
        layers_tree::row_menu(app, &tree, target)
    };
    let toggle = |app: &PhotocraftApp| {
        let entries = rows(app, &target);
        let entry = entries.iter().find(|r| r.value().is_some_and(|v| v == &id)).expect("vector mask toggle in the layer row menu");
        assert!(entry.is_enabled());
        entry.label().as_str().to_owned()
    };
    for target in [&other_row, &multi] {
        assert!(!rows(&app, target).iter().any(|r| r.value().is_some_and(|v| v == &id)));
    }

    for (label, enabled) in [("Disable Vector Mask", false), ("Enable Vector Mask", true)] {
        assert_eq!(toggle(&app), label);
        // The menu can still be open when the active layer changes.
        app.run("layer.select", json!({"layer": other})).unwrap();
        send(&mut app, vec![LayersEvent::menu(target.clone(), &id)]);
        assert_eq!(active(&app), Some(LayerId(other)));
        let changed = layer(&app, masked);
        assert_eq!(changed.vector_mask.unwrap().enabled, enabled);
        assert!(changed.mask.unwrap().enabled, "the pixel mask is independent");
    }
    assert_eq!(toggle(&app), "Disable Vector Mask");
}

/// Layer › Vector Mask's `id` entry as the menu shows it: its label and whether it is enabled.
fn vector_mask_row(app: &PhotocraftApp, id: &str) -> (String, bool) {
    let rows = crate::menus::menu_rows(app);
    let row = rows.iter().find(|r| r.command.id == id).expect("Layer › Vector Mask's entry");
    assert_eq!(row.path, ["Layer", "Vector Mask"]);
    (row.label.clone(), row.enabled)
}

/// The title of the entry of command `id` in the menu bar's `nodes`, as the bar shows it: translated.
fn bar_title(nodes: &[craft::menu::Node], id: &str) -> Option<String> {
    nodes.iter().find_map(|node| match node {
        craft::menu::Node::Item(item) if item.command.id == id => Some(item.label.clone()),
        craft::menu::Node::Submenu { children, .. } => bar_title(children, id),
        _ => None,
    })
}

/// #27091: Layer › Vector Mask names what a pick does to the active layer's mask, and each pick flips the name.
#[test]
fn vector_mask_toggle_in_top_menu() {
    let (s, masked, _) = session();
    let mut app = app_of(s);
    let ctx = app.ctx().clone();
    let id = "layer.vectorMask.enabled";
    let fresh = app.run("layer.new.layer", json!({"name": "From path"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(vector_mask_row(&app, id), ("Enable Vector Mask".into(), false), "greyed without a vector mask");
    app.run("path.set", json!({"path": {"subpaths": [{"knots": [[20, 10], [120, 10], [120, 90], [20, 90]]}]}})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "layer.vectorMask.currentPath", json!({})).unwrap();
    for (expected, enabled) in [("Disable Vector Mask", false), ("Enable Vector Mask", true)] {
        assert_eq!(vector_mask_row(&app, id), (expected.into(), true));
        crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        assert_eq!(layer(&app, fresh).vector_mask.unwrap().enabled, enabled);
        assert!(layer(&app, masked).vector_mask.unwrap().enabled, "the other layer's mask stays on");
    }
    assert_eq!(vector_mask_row(&app, id).0, "Disable Vector Mask");
}

/// #27091: the entry below offers to unlink a linked vector mask and to link an unlinked one.
#[test]
fn vector_mask_link_entry_in_top_menu_names_what_it_does() {
    let (s, masked, _) = session();
    let mut app = app_of(s);
    let ctx = app.ctx().clone();
    let id = "layer.vectorMask.linked";
    for (expected, linked) in [("Unlink Vector Mask", false), ("Link Vector Mask", true)] {
        assert_eq!(vector_mask_row(&app, id), (expected.into(), true));
        crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        assert_eq!(layer(&app, masked).vector_mask.unwrap().linked, linked);
    }
    assert_eq!(vector_mask_row(&app, id).0, "Unlink Vector Mask");
    app.run("layer.new.layer", json!({"name": "Plain"})).unwrap();
    assert_eq!(vector_mask_row(&app, id), ("Unlink Vector Mask".into(), false), "greyed without a vector mask");
}

/// #27091: both entries follow the active layer, read apart from the layer mask's, and are translated by their text.
#[test]
fn vector_mask_entries_follow_the_active_layer_and_the_language() {
    let (mut s, masked, _) = session();
    s.execute("layer.vectorMask.enabled", json!({"enabled": false})).unwrap();
    s.execute("layer.vectorMask.linked", json!({"linked": false})).unwrap();
    let other = s.execute("layer.new.layer", json!({"name": "Other"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    let mut app = app_of(s);
    let labels = |app: &PhotocraftApp| ["layer.vectorMask.enabled", "layer.vectorMask.linked"].map(|id| vector_mask_row(app, id).0);
    assert_eq!(labels(&app), ["Disable Vector Mask", "Unlink Vector Mask"], "layer {other}");
    app.run("layer.select", json!({"layer": masked})).unwrap();
    assert_eq!(labels(&app), ["Enable Vector Mask", "Link Vector Mask"], "layer {masked}");
    let layer_mask = crate::menus::menu_rows(&app).into_iter().find(|r| r.command.id == "layer.layerMask.enabled").unwrap();
    assert_eq!(layer_mask.label, "Disable", "the layer mask of the same layer is on");
    let catalog = "\tDisable Vector Mask\tVektormaske deaktivieren\n\tEnable Vector Mask\tVektormaske aktivieren\n\tLink Vector Mask\tVektormaske verknüpfen\n\tUnlink Vector Mask\tVerknüpfung der Vektormaske aufheben\n";
    let german = crate::i18n::fixture_lang("de", catalog);
    let titles = |app: &PhotocraftApp| {
        let bar = crate::i18n::with_language(german, || crate::menus::fresh_bar(app));
        ["layer.vectorMask.enabled", "layer.vectorMask.linked"].map(|id| bar.menus.iter().find_map(|menu| bar_title(&menu.children, id)).expect(id))
    };
    assert_eq!(titles(&app), ["Vektormaske aktivieren", "Vektormaske verknüpfen"], "layer {masked}");
    app.run("layer.select", json!({"layer": other})).unwrap();
    assert_eq!(titles(&app), ["Vektormaske deaktivieren", "Verknüpfung der Vektormaske aufheben"], "layer {other}");
}

// ------------------------------------------------------------------------------------ activation

/// #10255: editing an existing adjustment reopens Properties in its customized tab group.
#[test]
fn double_clicking_an_adjustment_thumbnail_reopens_its_closed_properties_tab() {
    use craft::behavior::dock::{Action, DockPlacement};
    use egui_kittest::kittest::Queryable;

    use crate::layers_panel_nodes;
    use crate::panel_docking::{self, probe::group_of};

    const NAME: &str = "Curves for Properties";
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    session.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let curves = session.active().unwrap().active_layer.unwrap();
    session.execute("layer.setProps", json!({"layer": curves.0, "name": NAME})).unwrap();
    let mut app = app_of(session);
    let ctx = app.ctx().clone();
    panel_docking::apply(&mut app, vec![Action::move_beside("properties".into(), "layers".into(), DockPlacement::tab(None))]).unwrap();
    let customized_tabs = group_of(&app, "layers");
    assert!(customized_tabs.iter().any(|tab| tab == "properties"));
    crate::menus::invoke(&mut app, &ctx, "window.panel.close", json!({"panel": "properties"})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.layers", json!({"show": true})).unwrap();

    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    assert!(!panel_docking::is_shown(h.state(), "properties"), "Properties starts completely closed");
    let thumbnail = layers_panel_nodes::thumb(&h, NAME, LayerPart::Pixels).center();
    layers_panel_nodes::click(&mut h, thumbnail, egui::Modifiers::NONE);
    assert!(!panel_docking::is_shown(h.state(), "properties"), "one click leaves Properties closed");
    layers_panel_nodes::click(&mut h, thumbnail, egui::Modifiers::NONE);

    assert!(panel_docking::is_front(h.state(), "properties"), "the double-click opens and selects Properties");
    assert_eq!(group_of(h.state(), "properties"), customized_tabs, "Properties returns to its customized tab group");
    assert_eq!(active(h.state()), Some(curves));
    assert!(h.query_by_label("Clip to layer below").is_some(), "the active Curves layer's settings are visible");
}

/// An activation opens the right editor: a filter row's Blending Options part its blending dialog, the
/// row its own editor (also on a smart object that is not the active layer), and the effects disclosure
/// is a view change only.
#[test]
fn activate_and_fx_events_open_the_right_editor() {
    let top = |app: &PhotocraftApp| app.framework.dialogs.open_dialogs().pop().expect("a dialog opened");
    let (s, a, _, c) = smart_session();
    let mut app = app_of(s);
    let ctx = app.ctx().clone();
    assert_eq!(active(&app), Some(LayerId(c)));
    // Offset sits above Gaussian Blur: the notice about the filters above has its "Don't show again" ticked, so
    // the dialog opens alone (#26617).
    crate::dialogs::alerts::remember_skip(&mut app, crate::smart_filter_dialog::FILTERS_ABOVE_PREF);

    // Blending Options opens the blending dialog and picks the smart object.
    let blur_row = LayerRowKey::Filters(LayerId(a), Some(filter_row(&app, a, BLUR)));
    send(&mut app, vec![LayersEvent::activate(blur_row.clone(), ActivateOn::Options)]);
    assert_eq!(active(&app), Some(LayerId(a)), "the smart object becomes active");
    let dialog = top(&app);
    assert!(crate::smart_filter_dialog::owns(dialog.key.as_deref().unwrap_or_default()));
    crate::dialogs::testing::cancel(&mut app, dialog.id).unwrap();

    // The row opens the filter's editor on the recorded values; OK edits it in place.
    send(&mut app, vec![select(&[c], None)]);
    send(&mut app, vec![LayersEvent::activate(blur_row, ActivateOn::Row)]);
    assert_eq!(active(&app), Some(LayerId(a)), "an inactive smart object is selected before its editor opens");
    let dialog = top(&app);
    assert_eq!(dialog.fields.as_ref().unwrap()["radius"].as_f64(), Some(1.0), "the recorded radius");
    app.framework.dialogs.set_json_field(&ctx, dialog.id, "radius", json!(3.0)).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog.id).unwrap();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(filter_commands(&app, a).len(), 2, "edited in place, not added");
    let LayerContent::Smart(sm) = &layer(&app, a).content else { panic!("smart object") };
    assert_eq!(sm.smart_filters[0].params["radius"], json!(3.0));

    // Liquify: the workspace opens with the recorded strokes and a new one is kept on commit.
    let stroke = json!({"tool": "forwardWarp", "size": 8, "points": [[4.0, 8.0, 1.0], [8.0, 8.0, 1.0]]});
    app.run("layer.select", json!({"layer": a})).unwrap();
    app.run("filter.liquify", json!({"strokes": [stroke], "meshSize": 3.0})).unwrap();
    app.run("layer.select", json!({"layer": c})).unwrap();
    let row = LayerRowKey::Filters(LayerId(a), Some(filter_row(&app, a, photocraft_engine::distort_cmds::LIQUIFY)));
    send(&mut app, vec![LayersEvent::activate(row, ActivateOn::Row)]);
    assert!(app.liquify.is_some(), "the Liquify workspace opens");
    crate::liquify_ui::record_stroke(&mut app, &[[6.0, 4.0, 1.0], [10.0, 4.0, 1.0]]);
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(&mut app, &ctx, "filter.liquify", &json!({"commit": true})).unwrap();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let LayerContent::Smart(sm) = &layer(&app, a).content else { panic!("smart object") };
    let liquify = sm.smart_filters.iter().find(|f| f.command == photocraft_engine::distort_cmds::LIQUIFY).unwrap();
    assert_eq!(liquify.params["strokes"].as_array().map(Vec::len), Some(2), "the new stroke was kept");

    // The effects disclosure hides the effects and Smart Filters stacks together, as a view change only.
    let (s, a, _, c) = smart_session();
    let mut app = app_of(s);
    app.run("layer.layerStyle.dropShadow", json!({"layer": a})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let (revision, steps) = (app.session.active().unwrap().revision, app.session.active().unwrap().history.past_len());
    send(&mut app, vec![LayersEvent::fx_open(LayerId(a), false, false)]);
    let st = app.session.active().unwrap();
    assert!(st.fx_collapsed.contains(&LayerId(a)));
    assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "no pixel changed");
    assert_eq!((st.revision, st.history.past_len()), (revision, steps), "no history step");
    assert_eq!(st.active_layer, Some(LayerId(c)), "the selection is the same");
    send(&mut app, vec![LayersEvent::fx_open(LayerId(a), true, false)]);
    assert!(app.session.active().unwrap().fx_collapsed.is_empty());
}

/// #21727: with the Background active, a double click on another layer's row whose selecting click arrives in the
/// same pass opens Layer Style on that layer; the Background's greyed Layer Style must not drop it.
#[test]
fn a_same_pass_select_and_row_double_click_from_the_background_opens_layer_style() {
    let mut app = app_of(Session::new());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let layer = app.run("layer.new.layer", json!({"name": "Paint"})).unwrap()["layer"].as_u64().unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    let ctx = app.ctx().clone();
    apply_layers_events(&mut app, &ctx, vec![select(&[layer], None), LayersEvent::activate(LayerRowKey::Layer(LayerId(layer)), ActivateOn::Row)]);
    assert_eq!(active(&app), Some(LayerId(layer)));
    assert_eq!(crate::layer_style::open_layer(&app), Some(LayerId(layer)), "Layer Style opened on the clicked layer");
}

// ------------------------------------------------------------------------------------ text edit

/// #5584: a select commits an open text edit first, whether it picks the layer being edited or another.
#[test]
fn a_select_commits_an_open_text_edit_before_changing_the_selection() {
    for same in [true, false] {
        for thumbnail in [true, false] {
            let mut app = app_of(Session::new());
            app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
            let text = LayerId(app.run("type.create", json!({"text": "Before", "size": 24, "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap());
            let other = LayerId(app.run("layer.new.layer", json!({"name": "Other pixels"})).unwrap()["layer"].as_u64().unwrap());
            app.run("layer.select", json!({"layer": text.0})).unwrap();
            let ctx = app.ctx().clone();
            crate::type_tool::edit_active(&mut app, &ctx).unwrap();
            let session = app.ui.text_edit.as_ref().unwrap().session.clone();
            app.run("type.edit", json!({"layer": text.0, "text": "Preserved edit", "coalesce": session})).unwrap();
            let target = if same { text } else { other };
            send(&mut app, vec![select(&[target.0], thumbnail.then_some(LayerPart::Pixels))]);
            let case = format!("same={same}, thumbnail={thumbnail}");
            assert!(app.ui.text_edit.is_none(), "{case}: the edit committed");
            assert_eq!(active(&app), Some(target), "{case}");
            let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(text).unwrap().content else { panic!("type must remain editable") };
            assert_eq!(t.text, "Preserved edit", "{case}: the edit was kept");
        }
    }
}
