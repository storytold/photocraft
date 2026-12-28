//! The canvas layer context menu (#307): right-click with the Move tool, or ⌘/Ctrl+right-click
//! with any tool (and a plain right-click with the Frame tool, #13885), lists the layers with
//! visible pixels under the pointer, topmost first, as Photoshop does. Choosing one selects it.
//! A plain right-click inside an artboard with the Artboard tool lists them too (#33167).
//! The Move tool's, the Artboard tool's and the ⌘/Ctrl picker also list, before each layer, the artboard and groups
//! that hold it (whether or not they have pixels there), so they can be selected from the canvas
//! too (#9951, `hierarchy_rows`). A plain right-click with the Move tool ends the list with
//! Isolate Layers (#27740).
//!
//! The hit test is `layer.pickAt` with `"list": true` (non-transparent pixels, text bounds,
//! layer masks, hidden layers and hidden groups), and choosing runs `layer.select`, so the menu is the same
//! two commands an agent would run. Painting tools keep their plain right-click (the Brush
//! Preset picker, #268); the ⌘/Ctrl variant reaches the layer list from them too. The menu is
//! `canvas_tool_menu::MenuKind::Layers`, shown by `canvas_tool_menu::run`. With the Move tool,
//! Alt+right-click selects the topmost layer under the pointer at once (#8484).

use craft::keymap::Mods;
use craft::layers::ui::panel::Groups;
use craft::ui::contract::Entry; // PLAN: assumed path of the framework `Entry`
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// The id prefix of a layer row: `layer.select.<layer id>`.
pub const ROW: &str = "layer.select.";

/// The row id of layer `layer`.
pub fn row_id(layer: u64) -> String {
    format!("{ROW}{layer}")
}

/// Is `tool` with `mods` the Gradient gestures of #17509 (Ctrl(+Shift)+right-click lists Isolate
/// Layers; Ctrl+Alt+right-click opens nothing)? They are for Windows and Linux; macOS is
/// unmeasured and keeps its Cmd+right-click layer list.
pub fn is_gradient_ctrl_gesture(tool: Tool, mods: Mods) -> bool {
    tool == Tool::Gradient && mods.cmd && !cfg!(target_os = "macos")
}

/// Is this the Artboard tool's plain right-click inside a board (#33167)? It opens the Move tool's list, ended by
/// Isolate Layers. A macOS Control-click is a plain right-click. With other keys held, or outside the boards, it was
/// not measured and keeps what it did.
pub fn is_artboard_gesture(app: &PhotocraftApp, tool: Tool, mods: Mods, [x, y]: [f64; 2]) -> bool {
    let inside = |r: photocraft_geom::Rect| (f64::from(r.x0)..f64::from(r.x1)).contains(&x) && (f64::from(r.y0)..f64::from(r.y1)).contains(&y);
    tool == Tool::Artboard
        && Mods { ctrl: false, ..mods } == Mods::NONE
        && app.session.active().is_some_and(|st| st.doc.artboards().iter().any(|(_, _, board)| inside(board.rect)))
}

/// Does a right-click with `tool` and `mods` open the layer menu (rather than the tool's own)?
/// Gradient Ctrl+Alt+right-click opens nothing (#17509); other tools keep today's Cmd list.
pub fn is_gesture(tool: Tool, mods: Mods) -> bool {
    tool == Tool::Move || tool == Tool::Frame || (mods.cmd && !(is_gradient_ctrl_gesture(tool, mods) && mods.alt))
}

/// The command of the row that ends the Frame (#13885), Move (#27740) and Gradient (#17509) pickers.
pub const ISOLATE: &str = "select.isolateLayers";

/// The Frame tool's rows (#13885): each layer inside a frame comes right after its frame, one
/// level in, the frame listed even where only its image has pixels under the pointer. Returns the
/// rows and each row's level.
pub fn frame_rows(app: &PhotocraftApp, layers: Vec<(u64, String)>) -> (Vec<(u64, String)>, Vec<u8>) {
    let Some(st) = app.session.active() else { return (layers, Vec::new()) };
    let doc = &st.doc;
    let (mut rows, mut depth) = (Vec::new(), Vec::new());
    for (id, name) in layers {
        let frame = photocraft_engine::frame_cmds::frame_of(doc, photocraft_doc::LayerId(id)).filter(|f| f.0 != id);
        if let Some(frame) = frame {
            if !rows.iter().any(|(r, _)| *r == frame.0) {
                rows.push((frame.0, doc.layer(frame).map(|l| l.name.clone()).unwrap_or_default()));
                depth.push(0);
            }
            rows.push((id, name));
            depth.push(1);
        } else if !rows.iter().any(|(r, _)| *r == id) {
            rows.push((id, name));
            depth.push(0);
        }
    }
    (rows, depth)
}

/// The Move tool's and the ⌘/Ctrl picker's rows (#9951): each layer comes after the artboard and
/// groups that hold it, outermost first, each one level further in, so a board or group can be
/// chosen from the canvas. A parent is listed once, right before the first of its layers; the
/// layers keep their topmost-first order. Frames are not parents here: the Frame tool lists them
/// (`frame_rows`, #13885). The exception is a framed artboard, which is still listed as a parent
/// (it was a pick hit before). Returns the rows and each row's level.
pub fn hierarchy_rows(app: &PhotocraftApp, layers: Vec<(u64, String)>) -> (Vec<(u64, String)>, Vec<u8>) {
    let Some(st) = app.session.active() else { return (layers, Vec::new()) };
    let doc = &st.doc;
    let level = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
    let (mut rows, mut depth): (Vec<(u64, String)>, Vec<u8>) = (Vec::new(), Vec::new());
    // The parents of the last row, outermost first. The hits come in stack order, so a parent's
    // layers follow one another and the parents open and close like a tree's branches.
    let mut open: Vec<u64> = Vec::new();
    for (id, name) in layers {
        let path = doc.path_of(photocraft_doc::LayerId(id)).unwrap_or_default();
        let parents: Vec<(u64, String)> = (1..path.len())
            .filter_map(|n| doc.layer_at(path.get(..n)?))
            .filter(|l| l.artboard().is_some() || l.frame.is_none())
            .map(|l| (l.id.0, l.name.clone()))
            .collect();
        let kept = open.iter().zip(&parents).take_while(|(a, b)| **a == b.0).count();
        open.truncate(kept);
        for (i, (parent, parent_name)) in parents.iter().enumerate().skip(kept) {
            if !rows.iter().any(|(r, _)| r == parent) {
                rows.push((*parent, parent_name.clone()));
                depth.push(level(i));
            }
            open.push(*parent);
        }
        // A board is hit below its layers: it is listed already when one of them was.
        if !rows.iter().any(|(r, _)| *r == id) {
            rows.push((id, name));
            depth.push(level(parents.len()));
        }
    }
    (rows, depth)
}

/// The layers at document point (x, y), topmost first, including text between glyphs.
pub fn layers_at(app: &mut PhotocraftApp, x: f64, y: f64) -> Vec<(u64, String)> {
    if !(x.is_finite() && y.is_finite()) {
        return Vec::new();
    }
    let Ok(v) = app.session.execute("layer.pickAt", json!({"x": x, "y": y, "list": true})) else { return Vec::new() };
    v.get("layers")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|l| Some((l.get("layer")?.as_u64()?, l.get("name").and_then(Value::as_str).unwrap_or_default().to_string()))).collect())
        .unwrap_or_default()
}

/// How far one level of `depth` indents a row's label: the menu rows have no indent of their own.
const INDENT: &str = "    ";

/// The menu's rows: one per layer, the active one checked, each indented by its level in `depth`
/// (none where `depth` is shorter); with `isolate`, a separator and Isolate Layers end it.
pub fn entries(layers: &[(u64, String)], depth: &[u8], isolate: bool, active: Option<u64>) -> Vec<Entry<String>> {
    let mut out: Vec<Entry<String>> = layers
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let level = usize::from(depth.get(i).copied().unwrap_or(0));
            Entry::new(row_id(*id), format!("{}{name}", INDENT.repeat(level))).checked(Some(*id) == active)
        })
        .collect();
    if isolate {
        out.push(Entry::separator());
        out.push(Entry::new(ISOLATE.to_string(), tl!("Isolate Layers")));
    }
    out
}

/// Alt+right-click with the Move tool (#8484): select the topmost layer with pixels at document
/// point (x, y) without opening the menu. False when no layer has pixels there.
pub fn select_topmost(app: &mut PhotocraftApp, x: f64, y: f64) -> bool {
    let Some(&(layer, _)) = layers_at(app, x, y).first() else { return false };
    let groups = if app.ui.tool_options.move_expand_group_on_click { Groups::Open } else { Groups::Keep };
    choose_with_groups(app, layer, groups);
    true
}

/// Choose a layer from the menu: select it (one `layer.select`) and close the menu.
pub fn choose(app: &mut PhotocraftApp, layer: u64) {
    choose_with_groups(app, layer, Groups::Open);
}

fn choose_with_groups(app: &mut PhotocraftApp, layer: u64, groups: Groups) {
    let id = photocraft_doc::LayerId(layer);
    app.ui.canvas_tool_menu = None;
    match app.run("layer.select", json!({"layer": layer, "mode": "replace"})) {
        Ok(_) => {
            crate::layer_filter_ui::settle::refuse_hidden_pick(app);
            // This picker runs the command directly, so it requests the reveal itself.
            // Repeated picks also bring a row back after the user scrolls away.
            if app.session.active().is_some_and(|st| st.active_layer == Some(id)) {
                app.pending_reveal = Some((id, groups));
            }
        }
        Err(e) => app.ui.status = e,
    }
}

/// Close the picker and isolate the selected layers.
pub fn isolate(app: &mut PhotocraftApp) {
    app.ui.canvas_tool_menu = None;
    if let Err(e) = app.run(ISOLATE, json!({})) {
        app.ui.status = e;
    }
}

/// Marquee and lasso tools add Isolate Layers to their Cmd/Ctrl layer picker.
pub(super) fn selection_isolate(tool: Tool, mods: Mods) -> bool {
    mods.cmd
        && !mods.alt
        && matches!(
            tool,
            Tool::RectMarquee
                | Tool::EllipseMarquee
                | Tool::SingleRowMarquee
                | Tool::SingleColumnMarquee
                | Tool::Lasso
                | Tool::PolygonLasso
                | Tool::MagneticLasso
        )
}

#[cfg(test)]
#[path = "layer_pick_ui/frame_picker_tests.rs"]
mod frame_picker_tests;

#[cfg(test)]
#[path = "layer_pick_ui/hierarchy_picker_tests.rs"]
mod hierarchy_picker_tests;

#[cfg(test)]
#[path = "ctrl_right_click_isolate_tests.rs"]
mod ctrl_right_click_isolate_tests;

#[cfg(test)]
#[path = "move_right_click_isolate_tests.rs"]
mod move_right_click_isolate_tests;

#[cfg(test)]
mod tests {
    use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
    use egui_kittest::Harness;
    use serde_json::json;

    use super::*;
    use crate::canvas_tool_menu::MenuKind;

    /// 200 × 200: a white Background, "Red" (a square in the middle), and "Hidden" (all over,
    /// hidden). Returns the app and the (background, red, hidden) ids.
    fn app() -> (Box<PhotocraftApp>, u64, u64, u64) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        let bg = app.session.active().unwrap().active_layer.unwrap().0;
        app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
        app.run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        let red = app.session.active().unwrap().active_layer.unwrap().0;
        app.run("layer.new.layer", json!({"name": "Hidden"})).unwrap();
        app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
        let hidden = app.session.active().unwrap().active_layer.unwrap().0;
        app.run("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
        (app, bg, red, hidden)
    }

    fn layer_ids(app: &PhotocraftApp) -> Option<Vec<u64>> {
        match app.ui.canvas_tool_menu.as_ref().map(|m| &m.kind) {
            Some(MenuKind::Layers { layers, .. }) => Some(layers.iter().map(|l| l.0).collect()),
            _ => None,
        }
    }

    #[test]
    fn lists_visible_layers_with_pixels_topmost_first() {
        let (mut a, bg, red, _) = app();
        assert_eq!(layers_at(&mut a, 100.0, 100.0).iter().map(|l| l.0).collect::<Vec<_>>(), [red, bg]);
        assert_eq!(layers_at(&mut a, 10.0, 10.0).iter().map(|l| l.1.as_str()).collect::<Vec<_>>(), ["Background"]);
        choose(&mut a, red);
        assert_eq!(a.session.active().unwrap().active_layer.unwrap().0, red);
        assert!(a.ui.canvas_tool_menu.is_none());
    }

    #[test]
    fn alt_right_click_reveal_respects_the_move_group_option() {
        let (mut app, _, red, _) = app();
        for (expand, expected) in [(false, Groups::Keep), (true, Groups::Open)] {
            app.ui.tool_options.move_expand_group_on_click = expand;
            assert!(select_topmost(&mut app, 100.0, 100.0));
            let (layer, groups) = crate::layer_reveal::take(&mut app).unwrap();
            assert_eq!(layer.0, red);
            assert!(matches!((groups, expected), (Groups::Keep, Groups::Keep) | (Groups::Open, Groups::Open)));
        }
    }

    #[test]
    fn choosing_a_layer_requests_reveal_for_changed_and_repeated_picks() {
        let (mut app, _, red, _) = app();
        let id = photocraft_doc::LayerId(red);
        choose(&mut app, red);
        assert_eq!(crate::layer_reveal::take(&mut app).map(|(layer, _)| layer), Some(id));

        choose(&mut app, red);

        assert_eq!(crate::layer_reveal::take(&mut app).map(|(layer, _)| layer), Some(id));
    }

    #[test]
    fn nothing_there_or_bad_input_opens_nothing() {
        let (mut a, _, _, _) = app();
        let open = |app: &mut PhotocraftApp, x: f64, y: f64| crate::canvas_tool_menu::open_at(app, Tool::Move, Mods::NONE, pos2(0.0, 0.0), [x, y], None);
        for (x, y) in [(-5.0, 10.0), (500.0, 500.0), (f64::NAN, 1.0), (1.0, f64::INFINITY), (1e300, -1e300)] {
            assert!(layers_at(&mut a, x, y).is_empty(), "({x}, {y})");
        }
        for (x, y) in [(f64::NAN, 1.0), (1.0, f64::INFINITY)] {
            assert!(!open(&mut a, x, y), "({x}, {y})");
            assert!(a.ui.canvas_tool_menu.is_none());
        }
        // Off the canvas a right-click lists no layers: it opens the pasteboard menu.
        for (x, y) in [(-5.0, 10.0), (500.0, 500.0), (1e300, -1e300)] {
            assert!(open(&mut a, x, y), "({x}, {y})");
            assert!(a.ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, MenuKind::Pasteboard)), "({x}, {y})");
            a.ui.canvas_tool_menu = None;
        }
        // A transparent document: nothing to list.
        let mut b = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        assert!(!open(&mut b, 1.0, 1.0), "no document");
        b.run("file.new", json!({"width": 20, "height": 20, "background": "transparent"})).unwrap();
        assert!(!open(&mut b, 1.0, 1.0));
        // Choosing a layer that no longer exists reports it and keeps the app running.
        choose(&mut a, 987_654);
        assert!(!a.ui.status.is_empty());
    }

    fn harness(a: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
        let mut a = a;
        a.sync_views();
        let mut h = Harness::builder().with_context(a.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let ctx = ui.ctx().clone();
                if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    return;
                }
                egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            },
            a,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::default());
        h.run_steps(4);
        h
    }

    fn right_click(h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2, modifiers: Modifiers) {
        h.event(egui::Event::ModifiersChanged(modifiers));
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers });
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers });
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
    }

    /// ⌘/Ctrl+right-click beats the Erase preference: it lists the layers and erases nothing.
    #[test]
    fn erase_preference_does_not_take_the_command_right_click() {
        let (mut a, _, red, _) = app();
        a.run("prefs.set", json!({"path": "tools.rightClickWithPaintingTools", "value": "erase"})).unwrap();
        a.ui.tool = Tool::Brush;
        let mut h = harness(a);
        let c = h.state().last_canvas_rect.center();
        right_click(&mut h, c, Modifiers::COMMAND);
        assert_eq!(layer_ids(h.state()).and_then(|l| l.first().copied()), Some(red));
        assert!(!h.state().session.journal.iter().any(|(id, _)| id == "paint.stroke"), "nothing erased");
    }

    /// `ui.inspect` reports `layerMenu.layers` (docs/control-protocol.md). The injected press is
    /// delivered on the next pass, so the harness runs frames after `control::handle`.
    #[test]
    fn agents_open_it_with_a_right_pointer_press() {
        let (mut a, _, red, _) = app();
        a.ui.tool = Tool::Move;
        let mut h = harness(a);
        let ctx = h.ctx.clone();
        let events = json!([{"kind": "down", "x": 100, "y": 100}, {"kind": "up", "x": 100, "y": 100}]);
        let (req, _rx) = crate::control::ControlRequest::new("ui.pointer", json!({"tool": "move", "button": "right", "events": events}));
        let _ = crate::control::handle(h.state_mut(), &ctx, &req);
        h.run_steps(4);
        assert_eq!(layer_ids(h.state()).and_then(|l| l.first().copied()), Some(red));
        let (req, _rx) = crate::control::ControlRequest::new("ui.inspect", Value::Null);
        let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!("inspect") };
        assert_eq!(v["result"]["layerMenu"]["layers"][0]["name"], "Red");
    }

    /// With the Zoom tool, a right-click opens the view menu, and a ⌘ right-click the layer menu, as with the other
    /// tools (`docs/control-protocol.md`, `ui.pointer`; #9931).
    #[test]
    fn zoom_right_click_opens_the_view_menu_and_command_the_layer_menu() {
        for command in [false, true] {
            let (mut a, _, red, _) = app();
            a.ui.tool = Tool::Zoom;
            let mut h = harness(a);
            let ctx = h.ctx.clone();
            let events = json!([{"kind": "down", "x": 100, "y": 100}, {"kind": "up", "x": 100, "y": 100}]);
            let (req, _rx) = crate::control::ControlRequest::new("ui.pointer", json!({"button": "right", "command": command, "events": events}));
            let _ = crate::control::handle(h.state_mut(), &ctx, &req);
            h.run_steps(4);
            let kind = h.state().ui.canvas_tool_menu.as_ref().map(|m| m.kind.clone());
            if command {
                assert_eq!(layer_ids(h.state()).and_then(|l| l.first().copied()), Some(red), "{kind:?}");
            } else {
                assert_eq!(kind, Some(MenuKind::View));
            }
        }
    }
}
