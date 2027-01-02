//! Arrange with several layers selected (#30463): the selection moves as one block. Rows are written top to bottom.

use serde_json::{Value, json};

use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use photocraft_doc::vector::{Path, Subpath};
use photocraft_doc::{Frame, Layer, LayerId};

use crate::Session;

const STACK: &str = "E D Grp{ G1 G2 } C B A Background";

/// The stack above, with the layers named in `select` selected and the last of them active.
fn stack(select: &[&str]) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    for name in ["A", "B", "C", "G2", "G1"] {
        run(&mut s, "layer.new.layer", json!({"name": name}));
    }
    choose(&mut s, &["G2", "G1"]);
    run(&mut s, "layer.groupLayers", json!({"name": "Grp"}));
    rename_active(&mut s, "Grp");
    for name in ["D", "E"] {
        run(&mut s, "layer.new.layer", json!({"name": name}));
    }
    assert_eq!(rows(&s), STACK);
    choose(&mut s, select);
    s
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn arrange(s: &mut Session, command: &str) -> Value {
    run(s, &format!("layer.arrange.{command}"), json!({}))
}

fn id(s: &Session, name: &str) -> LayerId {
    s.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap_or_else(|| panic!("no layer {name}"))
}

fn choose(s: &mut Session, names: &[&str]) {
    let ids = names.iter().map(|name| id(s, name)).collect::<Vec<_>>();
    crate::layer_multi_cmds::set_selection(s, ids.clone(), ids.last().copied(), None).unwrap();
}

fn open_group(s: &mut Session, open: bool) {
    let group = id(s, "Grp");
    run(s, "layer.setExpanded", json!({"layer": group.0, "expanded": open}));
}

fn rename_active(s: &mut Session, name: &str) {
    s.edit("Rename", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().name = name.into();
        Ok(())
    })
    .unwrap();
}

fn rows(s: &Session) -> String {
    fn list(layers: &[Layer]) -> String {
        layers.iter().rev().map(row).collect::<Vec<_>>().join(" ")
    }
    fn row(layer: &Layer) -> String {
        let clipped = if layer.clipped { "*" } else { "" };
        match layer.children() {
            Some(children) => format!("{}{{ {} }}", layer.name, list(children)),
            None => format!("{}{clipped}", layer.name),
        }
    }
    list(&s.active().unwrap().doc.layers)
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn the_selected_layers_move_as_one_block() {
    for (select, command, want) in [
        (["A", "C"], "bringToFront", "C A E D Grp{ G1 G2 } B Background"),
        (["B", "D"], "bringToFront", "D B E Grp{ G1 G2 } C A Background"),
        (["B", "D"], "sendToBack", "E Grp{ G1 G2 } C A D B Background"),
        (["B", "D"], "bringForward", "D B E Grp{ G1 G2 } C A Background"),
        (["B", "D"], "sendBackward", "E Grp{ G1 G2 } C A D B Background"),
        // The lowest one is at the bottom already: the other comes to it.
        (["A", "C"], "sendBackward", "E D Grp{ G1 G2 } B C A Background"),
        (["A", "G2"], "bringToFront", "G2 A E D Grp{ G1 } C B Background"),
        (["B", "G1"], "sendToBack", "E D Grp{ G2 } C A G1 B Background"),
        (["Grp", "G1"], "bringToFront", "Grp{ G1 G2 } E D C B A Background"),
        (["G1", "Grp"], "sendBackward", "E D C Grp{ G1 G2 } B A Background"),
        // The leading one steps into an open group and out of its own, and the other comes along.
        (["A", "C"], "bringForward", "E D Grp{ G1 G2 C A } B Background"),
        (["D", "E"], "sendBackward", "Grp{ E D G1 G2 } C B A Background"),
        (["C", "G1"], "bringForward", "E D G1 C Grp{ G2 } B A Background"),
        (["D", "G2"], "sendBackward", "E Grp{ G1 } D G2 C B A Background"),
        // Together already: the order stays.
        (["D", "E"], "bringToFront", STACK),
        // Both in one group: they stay in it.
        (["G1", "G2"], "bringToFront", STACK),
    ] {
        for select in [select, [select[1], select[0]]] {
            let mut s = stack(&select);
            // Group Layers leaves a group of several layers closed; the order was measured with it open.
            open_group(&mut s, true);
            let (selected, before) = (s.active().unwrap().selected_layers.clone(), states(&s));
            arrange(&mut s, command);
            assert_eq!(rows(&s), want, "{command} {select:?}");
            assert_eq!(s.active().unwrap().selected_layers, selected, "{command} {select:?}: the same layers stay selected");
            assert_eq!(states(&s), before + 1, "{command} {select:?}: one history state");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(rows(&s), STACK, "{command} {select:?}: undo");
        }
    }
}

#[test]
fn a_block_passes_a_closed_group_as_one_row() {
    for (select, command, want) in
        [(["A", "C"], "bringForward", "E D C A Grp{ G1 G2 } B Background"), (["D", "E"], "sendBackward", "Grp{ G1 G2 } E D C B A Background")]
    {
        let mut s = stack(&select);
        open_group(&mut s, false);
        arrange(&mut s, command);
        assert_eq!(rows(&s), want, "{command} {select:?}");
    }
}

#[test]
fn a_block_that_cannot_move_adds_no_history_state() {
    let mut s = stack(&["B", "E"]);
    let before = states(&s);
    assert!(s.execute("layer.arrange.bringForward", json!({})).is_err());
    choose(&mut s, &["A", "C"]);
    assert_eq!(arrange(&mut s, "sendToBack"), json!({"moved": false}));
    choose(&mut s, &["E"]);
    assert_eq!(arrange(&mut s, "bringToFront"), json!({"moved": false}));
    assert_eq!((rows(&s).as_str(), states(&s)), (STACK, before));
}

#[test]
fn send_backward_skips_a_block_already_at_the_bottom() {
    for select in [["A", "B"], ["B", "A"]] {
        let mut s = stack(&select);
        let selected = s.active().unwrap().selected_layers.clone();
        let before = states(&s);
        arrange(&mut s, "sendBackward");
        assert_eq!(states(&s), before, "no empty undo step for {select:?}");
        assert_eq!(rows(&s), STACK);
        assert_eq!(s.active().unwrap().selected_layers, selected);
        assert!(crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})));
    }
}

#[test]
fn a_named_layer_moves_alone() {
    let mut s = stack(&["A", "C"]);
    let b = id(&s, "B");
    run(&mut s, "layer.arrange.bringForward", json!({"layer": b.0}));
    assert_eq!(rows(&s), "E D Grp{ G1 G2 } B C A Background");
}

#[test]
fn the_background_and_artboards_keep_their_place() {
    let mut s = stack(&["Background", "B"]);
    arrange(&mut s, "bringToFront");
    assert_eq!(rows(&s), "B E D Grp{ G1 G2 } C A Background", "only the active layer moves");
    choose(&mut s, &["B", "Background"]);
    assert!(s.execute("layer.arrange.bringToFront", json!({})).is_err());

    let (boards, swapped) = ("Right{ R } Left{ L } Background", "Left{ L } Right{ R } Background");
    // A layer at the end of its artboard leaves it, as one in a group does (#27025).
    let (r_back, r_front) = ("Right{  } Left{ L } R Background", "R Right{  } Left{ L } Background");
    let (l_back, l_front) = ("Right{ R } Left{  } L Background", "L Right{ R } Left{  } Background");
    for (select, to_back, to_front) in
        [(["L", "R"], r_back, r_front), (["Left", "Right"], swapped, boards), (["L", "Right"], swapped, boards), (["Left", "L"], l_back, l_front)]
    {
        assert_only_the_active_layer_moves(two_artboards, &select, "sendToBack", to_back);
        assert_only_the_active_layer_moves(two_artboards, &select, "bringToFront", to_front);
    }
    assert_only_the_active_layer_moves(two_artboards, &["R", "Left"], "bringToFront", swapped);
}

/// Artboard Right with layer R above artboard Left with layer L.
fn two_artboards() -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    for (board, layer) in [("Left", "L"), ("Right", "R")] {
        run(&mut s, "layer.new.artboard", json!({"name": board, "rect": [0, 0, 8, 8]}));
        let board = id(&s, board);
        run(&mut s, "layer.new.layer", json!({"name": layer}));
        let layer = id(&s, layer);
        run(&mut s, "layer.moveTo", json!({"layer": layer.0, "target": board.0, "position": "into"}));
    }
    s
}

/// With `select` selected, the last of them active, and with that one selected alone, `command` gives the rows `want`.
fn assert_only_the_active_layer_moves(document: fn() -> Session, select: &[&str], command: &str, want: &str) {
    for selected in [select, &select[select.len() - 1..]] {
        let mut s = document();
        choose(&mut s, selected);
        let result = if rows(&s) == want { json!({"moved": false}) } else { Value::Null };
        assert_eq!((arrange(&mut s, command), rows(&s).as_str()), (result, want), "{command} {selected:?}");
    }
}

/// The stack with Grp as a frame.
fn framed_stack() -> Session {
    let mut s = stack(&["Grp"]);
    let group = id(&s, "Grp");
    s.edit("Frame", |doc, _| {
        let path = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0)])]);
        doc.layer_mut(group).unwrap().frame = Some(Box::new(Frame { path, transform: Default::default(), stroke: None }));
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_layer_in_a_frame_stays_in_it() {
    let mut s = framed_stack();
    choose(&mut s, &["G1", "C"]);
    arrange(&mut s, "bringToFront");
    assert_eq!(rows(&s), "C E D Grp{ G1 G2 } B A Background", "only the active layer moves");
    let frame_on_top = "Grp{ G1 G2 } E D C B A Background";
    for (select, want) in [(["C", "G1"], STACK), (["Grp", "G1"], STACK), (["G1", "Grp"], frame_on_top)] {
        assert_only_the_active_layer_moves(framed_stack, &select, "bringToFront", want);
    }
    // A frame inside a frame stays in it too.
    assert_only_the_active_layer_moves(nested_frames, &["C", "G1"], "bringToFront", STACK);
}

/// [`framed_stack`] with G1 a frame as well.
fn nested_frames() -> Session {
    let mut s = framed_stack();
    let (group, inner) = (id(&s, "Grp"), id(&s, "G1"));
    s.edit("Frame", |doc, _| {
        let frame = doc.layer(group).unwrap().frame.clone();
        doc.layer_mut(inner).unwrap().frame = frame;
        Ok(())
    })
    .unwrap();
    s
}

/// The stack with the layer named `clipped` clipped to the one below it, and `select` selected.
fn stack_with_clipped(clipped: &str, select: &[&str]) -> Session {
    let mut s = stack(select);
    let clipped = id(&s, clipped);
    s.edit("Clip", |doc, _| {
        doc.layer_mut(clipped).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn layers_moved_together_keep_their_clip_group() {
    let mut s = stack_with_clipped("C", &["B", "C"]);
    arrange(&mut s, "bringToFront");
    assert_eq!(rows(&s), "C* B E D Grp{ G1 G2 } A Background");
}

#[test]
fn a_base_that_stays_in_place_keeps_its_clipped_layers() {
    for (clipped, select, command, want) in [
        // The whole block is at its end already.
        ("C", ["B", "A"], "sendBackward", "E D Grp{ G1 G2 } C* B A Background"),
        // Only A is there already: B, clipped to it, stays clipped and D comes in between.
        ("B", ["D", "A"], "sendBackward", "E Grp{ G1 G2 } C B* D* A Background"),
        // Both move away from the layer that was clipped to B.
        ("C", ["B", "A"], "bringToFront", "B A E D Grp{ G1 G2 } C Background"),
    ] {
        let mut s = stack_with_clipped(clipped, &select);
        arrange(&mut s, command);
        assert_eq!(rows(&s), want, "{command} {select:?}, {clipped} clipped");
    }
}

#[test]
fn a_selected_layer_that_stays_in_place_keeps_its_selected_base() {
    // D and E are clipped to Grp. E is on top already; Grp comes to it, and D is left behind.
    let mut s = stack_with_clipped("E", &["Grp", "E"]);
    let d = id(&s, "D");
    s.edit("Clip", |doc, _| {
        doc.layer_mut(d).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    arrange(&mut s, "bringToFront");
    assert_eq!(rows(&s), "E* Grp{ G1 G2 } D C B A Background");
}

/// Adds the filter layer F right above C.
fn add_filter_above_c(s: &mut Session) {
    run(s, "layer.newFilterLayer.blur.blur", json!({}));
    rename_active(s, "F");
    let (filter, c) = (id(s, "F"), id(s, "C"));
    run(s, "layer.moveTo", json!({"layer": filter.0, "target": c.0, "position": "above"}));
}

#[test]
fn a_selected_filter_layer_stays_under_a_selected_clipped_layer() {
    for (select, want) in [
        // G1 leaves its group: the filter comes under it.
        (&["F", "G1"][..], "E D G1 F Grp{ G2 } C B A Background"),
        // C was below the filter: it stays below it.
        (&["F", "C", "G1"][..], "E D G1 F C Grp{ G2 } B A Background"),
    ] {
        let mut s = stack_with_clipped("G1", &["B"]);
        add_filter_above_c(&mut s);
        choose(&mut s, select);
        arrange(&mut s, "bringForward");
        assert_eq!(rows(&s), want, "{select:?}");
    }
}

/// Filter layer F below a group with, bottom to top, X and the layers clipped to it: B, the group D around A, and C.
fn filter_below_clipped_layers() -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    run(&mut s, "layer.newFilterLayer.blur.blur", json!({}));
    rename_active(&mut s, "F");
    for name in ["X", "B", "A", "C"] {
        run(&mut s, "layer.new.layer", json!({"name": name}));
    }
    choose(&mut s, &["A"]);
    run(&mut s, "layer.groupLayers", json!({}));
    rename_active(&mut s, "D");
    choose(&mut s, &["X", "B", "D", "C"]);
    run(&mut s, "layer.groupLayers", json!({}));
    rename_active(&mut s, "Grp");
    let clipped = ["B", "D", "C"].map(|name| id(&s, name));
    s.edit("Clip", |doc, _| {
        for id in clipped {
            doc.layer_mut(id).unwrap().clipped = true;
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_selected_filter_layer_stays_under_layers_of_two_groups() {
    let mut s = filter_below_clipped_layers();
    assert_eq!(rows(&s), "Grp{ C* D{ A } B* X } F Background");
    choose(&mut s, &["F", "B", "A", "C"]);
    arrange(&mut s, "bringForward");
    assert_eq!(rows(&s), "C A B F Grp{ D{  } X } Background");
    let group = id(&s, "D");
    assert!(s.active().unwrap().doc.layer(group).unwrap().clipped, "D stays clipped to X");
}

/// Above the Background, bottom to top: `names`, where F is a filter layer and `*` marks a clipped layer.
fn flat_stack(names: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    for name in names.split_whitespace() {
        if name == "F" {
            run(&mut s, "layer.newFilterLayer.blur.blur", json!({}));
        } else {
            run(&mut s, "layer.new.layer", json!({}));
        }
        rename_active(&mut s, name.trim_end_matches('*'));
        if name.ends_with('*') {
            s.edit("Clip", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().clipped = true;
                Ok(())
            })
            .unwrap();
        }
    }
    s
}

#[test]
fn a_released_layer_is_not_clipped_again() {
    for (stack, select, want) in [
        // The block lands below U's clip group, and the filter takes it back above that group.
        ("X U* F B V C*", &["C", "B", "F"][..], "V C B F U* X Background"),
        // A lands on the selected L, which is clipped, but to another base.
        ("F K L* V A*", &["F", "K", "L", "A"][..], "V A L* K F Background"),
    ] {
        let mut s = flat_stack(stack);
        choose(&mut s, select);
        arrange(&mut s, "sendBackward");
        assert_eq!(rows(&s), want, "{stack}: {select:?}");
    }
}

/// Above the Background, bottom to top: the layer B when `base`, the open group G clipped to the layer below it,
/// holding `inside` (bottom to top, F a filter layer), and the layer X.
fn clipped_open_group(base: bool, inside: &[&str]) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    if base {
        run(&mut s, "layer.new.layer", json!({"name": "B"}));
    }
    run(&mut s, "layer.new.group", json!({"name": "G"}));
    rename_active(&mut s, "G");
    let group = id(&s, "G");
    for &name in inside {
        if name == "F" {
            run(&mut s, "layer.newFilterLayer.blur.blur", json!({}));
        } else {
            run(&mut s, "layer.new.layer", json!({}));
        }
        rename_active(&mut s, name);
        let layer = id(&s, name);
        run(&mut s, "layer.moveTo", json!({"layer": layer.0, "target": group.0, "position": "into"}));
    }
    run(&mut s, "layer.new.layer", json!({}));
    rename_active(&mut s, "X");
    let x = id(&s, "X");
    run(&mut s, "layer.moveTo", json!({"layer": x.0, "target": group.0, "position": "above"}));
    run(&mut s, "layer.setExpanded", json!({"layer": group.0, "expanded": true}));
    s.edit("Clip", |doc, _| {
        doc.layer_mut(group).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    s
}

fn group_clipped(s: &Session) -> bool {
    s.active().unwrap().doc.layer(id(s, "G")).unwrap().clipped
}

/// Send Backward out of a group clipped to the layer below it: with a filter layer, alone or in the block, it lands
/// below the clip group's base, as a filter layer can't sit in a clip group and would be lifted above the group again.
/// With the Background as the base it can't move.
#[test]
fn a_filter_layer_leaving_a_clipped_group_passes_its_clip_group() {
    for (inside, select, want) in [
        // The filter layer alone.
        (&["F", "Y"][..], &["F"][..], "X G{ Y } B F Background"),
        // A block whose leading layer is not the filter layer.
        (&["Y", "F", "Z"][..], &["Y", "F"][..], "X G{ Z } B F Y Background"),
    ] {
        let mut s = clipped_open_group(true, inside);
        choose(&mut s, select);
        let (stack, before) = (rows(&s), states(&s));
        assert!(!crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})), "{select:?}");
        arrange(&mut s, "sendBackward");
        assert_eq!(rows(&s), want, "{select:?}");
        assert!(group_clipped(&s), "{select:?}: G stays clipped to B");
        assert_eq!(states(&s), before + 1, "{select:?}: one history state");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(rows(&s), stack, "{select:?}: undo");

        let mut s = clipped_open_group(false, inside);
        choose(&mut s, select);
        let (stack, before) = (rows(&s), states(&s));
        assert!(crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})), "{select:?} on the Background");
        assert!(s.execute("layer.arrange.sendBackward", json!({})).is_err(), "{select:?} on the Background");
        assert_eq!((rows(&s), states(&s)), (stack, before), "{select:?} on the Background: nothing moves, no history state");
    }

    // With a layer between them to pass, the block still comes together in the group.
    let mut s = clipped_open_group(false, &["Y", "Z", "F"]);
    choose(&mut s, &["Y", "F"]);
    assert!(!crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})));
    arrange(&mut s, "sendBackward");
    assert_eq!(rows(&s), "X G{ Z F Y } Background");
    assert!(s.execute("layer.arrange.sendBackward", json!({})).is_err());
}

#[test]
fn an_action_plays_the_step_when_the_block_can_move() {
    // The active layer is at the bottom, but C moves next to it.
    let mut s = stack(&["C", "A"]);
    let steps = vec![ActionStep::new("layer.arrange.sendBackward", json!({}))];
    s.actions_mut().list.push(Action::new("Arrange", steps)).unwrap();
    run(&mut s, "actions.play", json!({"action": 0}));
    assert_eq!(rows(&s), "E D Grp{ G1 G2 } B C A Background");

    choose(&mut s, &["B", "E"]);
    let steps = vec![ActionStep::new("layer.arrange.bringForward", json!({}))];
    s.actions_mut().list.push(Action::new("At the top", steps)).unwrap();
    let played = run(&mut s, "actions.play", json!({"action": 1}));
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(rows(&s), "E D Grp{ G1 G2 } B C A Background");
}

/// Send Backward takes a filter layer past a whole clip group in its own list: landing inside it, the filter would be
/// lifted back above it and could never get below.
#[test]
fn a_filter_layer_passes_a_clip_group_in_its_own_list() {
    for (layers, select, want) in [
        // The filter layer alone.
        ("A B C* F", &["F"][..], "C* B F A Background"),
        // Leading a block that is already together.
        ("A B C* F Z", &["F", "Z"][..], "C* B Z F A Background"),
        // A block that is already together and holds the filter layer above its leading layer.
        ("A B C* Z F", &["Z", "F"][..], "C* B F Z A Background"),
        // The same with layers still to gather: they come to the leading layer below the clip group.
        ("A B C* Z X F", &["Z", "F"][..], "X C* B F Z A Background"),
    ] {
        let mut s = flat_stack(layers);
        choose(&mut s, select);
        let (stack, before) = (rows(&s), states(&s));
        assert!(!crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})), "{layers}");
        arrange(&mut s, "sendBackward");
        assert_eq!(rows(&s), want, "{layers}");
        assert_eq!(states(&s), before + 1, "{layers}: one history state");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(rows(&s), stack, "{layers}: undo");
    }

    // There is no place below the Background.
    let mut s = flat_stack("C* F");
    choose(&mut s, &["F"]);
    let (stack, before) = (rows(&s), states(&s));
    assert!(crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})));
    assert!(s.execute("layer.arrange.sendBackward", json!({})).is_err());
    assert_eq!((rows(&s), states(&s)), (stack, before), "nothing moves, no history state");

    // Nor for a block, but one with layers still to gather comes together first, on the leading layer. W, clipped to
    // that one, stays below the filter layer and is no gap.
    for (layers, gathered) in [("C* Z X F", Some("X F Z C* Background")), ("C* Z W* X F", Some("X F W* Z C* Background")), ("C* Z W* F", None)] {
        let mut s = flat_stack(layers);
        choose(&mut s, &["Z", "F"]);
        if let Some(want) = gathered {
            let before = states(&s);
            assert!(!crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})), "{layers}");
            arrange(&mut s, "sendBackward");
            assert_eq!((rows(&s).as_str(), states(&s)), (want, before + 1), "{layers}");
        }
        let (stack, before) = (rows(&s), states(&s));
        assert!(crate::actions_cmds::noop_step(&s, "layer.arrange.sendBackward", &json!({})), "{layers}: together");
        assert!(s.execute("layer.arrange.sendBackward", json!({})).is_err(), "{layers}: together");
        assert_eq!((rows(&s), states(&s)), (stack, before), "{layers}: together");
    }

    // Into an open group with a clip group at its top, past that and out below.
    let mut s = flat_stack("A B C* F");
    choose(&mut s, &["B", "C"]);
    run(&mut s, "layer.groupLayers", json!({}));
    rename_active(&mut s, "G");
    let (filter, group) = (id(&s, "F"), id(&s, "G"));
    run(&mut s, "layer.moveTo", json!({"layer": filter.0, "target": group.0, "position": "above"}));
    run(&mut s, "layer.setExpanded", json!({"layer": group.0, "expanded": true}));
    choose(&mut s, &["F"]);
    assert_eq!(rows(&s), "F G{ C* B } A Background");
    for want in ["G{ F C* B } A Background", "G{ C* B F } A Background", "G{ C* B } F A Background"] {
        arrange(&mut s, "sendBackward");
        assert_eq!(rows(&s), want);
    }
}
