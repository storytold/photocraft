//! A click in the History panel (`history.selectState`) keeps the targeted channel and the eyes while the state it
//! reaches has the channel, and otherwise targets the composite with every colour channel shown (#28048). Repeated Undo
//! differs: it targets what was the target before each step.

use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::Session;
use crate::channel_cmds::{ChannelTarget, channels_json};

const COLORS: [&str; 3] = ["Red", "Green", "Blue"];
const INKS: [&str; 3] = ["Cyan", "Magenta", "Yellow"];

type Step = (&'static str, Value);

fn run(s: &mut Session, steps: &[Step]) {
    for (command, params) in steps {
        s.execute(command, params.clone()).unwrap();
    }
}

/// A new document after `steps`.
fn after(steps: &[Step]) -> Session {
    let mut s = crate::session();
    run(&mut s, &[("file.new", json!({"width": 40, "height": 20}))]);
    run(&mut s, steps);
    s
}

fn plain(command: &'static str) -> Step {
    (command, json!({}))
}

fn target(channel: &str) -> Step {
    ("channel.target", json!({"channel": channel}))
}

fn new_channel(name: &str) -> Step {
    ("channel.new", json!({"name": name}))
}

/// A step that touches no channel.
fn marquee() -> Step {
    ("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10}))
}

/// The target and the channels with their eye on. A Multichannel document has no colour channels.
fn shown(s: &Session) -> (ChannelTarget, Vec<String>) {
    let st = s.active().unwrap();
    let panel = channels_json(st);
    let colors = if st.doc.mode == ColorMode::Multichannel { &Value::Null } else { &panel["colors"] };
    let rows = [colors, &panel["alpha"]].into_iter().filter_map(Value::as_array).flatten();
    (st.channel_view.target, rows.filter(|row| row["visible"] == true).filter_map(|row| row["name"].as_str().map(str::to_owned)).collect())
}

fn names(channels: &[&str]) -> Vec<String> {
    channels.iter().map(|name| (*name).to_owned()).collect()
}

/// Goes `by` states back or forward in one jump, which is one change of the document.
fn jump(s: &mut Session, by: isize) {
    let st = s.active().unwrap();
    let (state, revision) = (st.history.past_len().checked_add_signed(by).unwrap(), st.revision);
    run(s, &[("history.selectState", json!({"state": state}))]);
    assert_eq!(s.active().unwrap().revision, revision + 1);
}

fn whole_canvas_redrawn(s: &Session) -> bool {
    let st = s.active().unwrap();
    st.last_damage.is_none_or(|damage| damage == st.doc.bounds())
}

/// The targeted channel was made since the state reached. What that state targeted doesn't come back.
#[test]
fn a_jump_to_before_the_targeted_channel_targets_the_composite() {
    let masked = vec![plain("layer.newAdjustmentLayer.levels"), target("mask"), ("view.layerMask", json!({"mode": "gray"}))];
    let cases = [
        (vec![target("red")], vec![new_channel("A"), marquee(), new_channel("B")]),
        (vec![target("green")], vec![multichannel(), marquee()]),
        (masked[..2].to_vec(), vec![new_channel("A"), marquee()]),
        (masked, vec![new_channel("A"), marquee()]),
    ];
    for (before, steps) in cases {
        let mut s = after(&before);
        run(&mut s, &steps);
        jump(&mut s, -isize::try_from(steps.len()).unwrap());
        assert_eq!(shown(&s), (ChannelTarget::Composite, names(&COLORS)), "{before:?}");
        let st = s.active().unwrap();
        assert_eq!((st.channel_view.layer_mask, st.channel_view.adjustment_icon), (None, st.active_layer), "{before:?}: no mask");
        assert!(!s.tools.mask_targeted, "{before:?}");
    }
}

#[test]
fn a_jump_keeps_a_target_the_state_reached_has() {
    let mut s = after(&[target("red"), new_channel("A"), target("green"), marquee(), plain("select.deselect")]);
    jump(&mut s, -3);
    assert_eq!(shown(&s), (ChannelTarget::Color(1), names(&["Green"])));
    // The mask of an adjustment layer, not the layer's own icon.
    let mut s = after(&[plain("layer.newAdjustmentLayer.levels"), target("mask"), marquee()]);
    jump(&mut s, -1);
    assert_eq!((shown(&s).0, s.active().unwrap().channel_view.adjustment_icon), (ChannelTarget::LayerMask, None));
}

/// "C" is the target and its eye is on, and that of "B" can be: they stay with their channels, which are at other places in
/// the state reached.
#[test]
fn a_jump_follows_the_channels_to_their_places() {
    let delete_a = || ("channel.delete", json!({"channel": "A"}));
    let to_top = |channel: &str| ("channel.move", json!({"channel": channel, "to": 0}));
    // Another name and, as the areas it marks switch, other pixels in one step.
    let options = ("channel.options", json!({"channel": "C", "name": "D", "indicates": "selected"}));
    let changes = [vec![delete_a(), marquee()], vec![to_top("C"), marquee(), to_top("B")], vec![options, delete_a()]];
    for (steps, eyes) in changes.iter().flat_map(|steps| [(steps, vec!["B", "C"]), (steps, vec!["C"])]) {
        let eye_of_b = ("channel.setVisible", json!({"channel": "B", "visible": eyes.contains(&"B")}));
        let mut s = after(&[new_channel("A"), new_channel("B"), new_channel("C"), eye_of_b]);
        let before = shown(&s);
        assert_eq!(before, (ChannelTarget::Alpha(2), names(&eyes)));
        run(&mut s, steps);
        let end = shown(&s);
        let by = isize::try_from(steps.len()).unwrap();
        jump(&mut s, -by);
        assert_eq!(shown(&s), before, "back over {steps:?}");
        jump(&mut s, by);
        assert_eq!(shown(&s), end, "forward over {steps:?}");
    }
}

/// The copy has the name and the pixels of the channel it was made from.
#[test]
fn a_jump_tells_a_channel_from_its_copy() {
    let copy = ("channel.duplicate", json!({"channel": 0, "name": "A"}));
    let delete = |place: usize| ("channel.delete", json!({"channel": place}));
    for (deleted, reached) in [(0, (ChannelTarget::Composite, names(&COLORS))), (1, (ChannelTarget::Alpha(0), names(&["A"])))] {
        let mut s = after(&[new_channel("A"), copy.clone(), delete(deleted), ("channel.target", json!({"channel": 0}))]);
        jump(&mut s, -2);
        assert_eq!(shown(&s), reached, "back to before the copy, after deleting {deleted}");
    }
}

/// File › Revert reads the channels from the file again. Under the names they were saved with they are the same ones, although
/// a copy with another order was saved over the file and they have other names and places since.
#[test]
fn a_jump_over_revert_keeps_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("channels.psd").to_string_lossy().into_owned();
    let write = |s: &Session| {
        let copy = photocraft_io::export(&s.active().unwrap().doc, &path, &Default::default()).unwrap();
        std::fs::write(&path, copy.bytes).unwrap();
    };
    let rename = |place: usize, name: &str| ("channel.rename", json!({"channel": place, "name": name}));
    let to_top = |place: usize| ("channel.move", json!({"channel": place, "to": 0}));
    // Targets the channel at `place`, jumps `by` states and looks for it at `expected`.
    let follow = |s: &mut Session, place: usize, by: isize, expected: usize| {
        run(s, &[("channel.target", json!({"channel": place}))]);
        jump(s, by);
        let view = &s.active().unwrap().channel_view;
        let eyes = (0..view.alpha_visible.len()).map(|i| i == expected).collect::<Vec<_>>();
        assert_eq!((view.target, &view.alpha_visible), (ChannelTarget::Alpha(expected), &eyes), "from {place} by {by}");
    };
    for opened in [true, false] {
        let mut s = after(&["A", "B", "A"].map(new_channel));
        if opened {
            let doc = (*s.active().unwrap().doc).clone();
            s.add_document(doc, Some(path.clone()));
        } else {
            s.saved_to(path.clone());
        }
        run(&mut s, &[to_top(1)]);
        write(&s);
        run(&mut s, &[rename(0, "A"), rename(1, "B"), to_top(2), plain("file.revert")]);
        for (reverted, before) in [(0, 1), (1, 2), (2, 0)] {
            follow(&mut s, reverted, -1, before);
            follow(&mut s, before, 1, reverted);
        }
        // Another program put a channel into the file. The next Revert knows it.
        write(&after(&["New", "A"].map(new_channel)));
        run(&mut s, &[plain("file.revert"), plain("file.revert")]);
        follow(&mut s, 0, -1, 0);
    }
}

fn multichannel() -> Step {
    plain("image.mode.multichannel")
}

fn quick_mask() -> Step {
    plain("select.editInQuickMaskMode")
}

/// Whether every ink of a Multichannel document is the target.
fn every_ink(s: &Session) -> bool {
    s.active().unwrap().channel_view.all_inks
}

/// The inks come in place of the colour channels, before the alpha channels.
#[test]
fn a_jump_over_the_multichannel_conversion_shows_the_colours_or_every_ink() {
    let steps = [multichannel(), marquee()];
    let mut s = after(&steps);
    jump(&mut s, -2);
    assert_eq!(shown(&s), (ChannelTarget::Composite, names(&COLORS)));
    jump(&mut s, 2);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&INKS)), true));
    // An alpha channel stays the target. If it was shown alone, it still is.
    let mut s = after(&[new_channel("A")]);
    run(&mut s, &steps);
    jump(&mut s, -2);
    assert_eq!(shown(&s), (ChannelTarget::Alpha(0), names(&["Red", "Green", "Blue", "A"])));
    jump(&mut s, 2);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(3), names(&["Cyan", "Magenta", "Yellow", "A"])), false));
    run(&mut s, &[target("A")]);
    for (by, place) in [(-2, 0), (2, 3)] {
        jump(&mut s, by);
        assert_eq!(shown(&s), (ChannelTarget::Alpha(place), names(&["A"])));
    }
}

/// A Multichannel document has no composite: every ink is the target instead (#19850), or its only one (#28413). In a
/// document with a single channel the composite can be, too, and stays so.
#[test]
fn a_jump_in_multichannel_targets_every_ink_as_the_composite() {
    let hide_cyan = ("channel.setVisible", json!({"channel": "Cyan", "visible": false}));
    let delete = |ink: &str| ("channel.delete", json!({"channel": ink}));
    let one_ink = || vec![plain("image.mode.grayscale"), multichannel()];
    for (steps, eyes) in [
        (vec![multichannel(), hide_cyan, marquee()], &INKS[1..]),
        (vec![multichannel(), delete("Cyan")], &INKS),
        ([one_ink(), vec![marquee()]].concat(), &["Black"]),
        // The target is not in the state reached.
        (vec![multichannel(), new_channel("A")], &INKS),
        (vec![multichannel(), target("Yellow"), quick_mask()], &INKS),
    ] {
        let mut s = after(&steps);
        jump(&mut s, -1);
        assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(eyes)), eyes.len() > 1), "{steps:?}");
    }
    // The state reached has one ink, which was not the target.
    let mut s = after(&[multichannel(), delete("Cyan"), delete("Magenta")]);
    jump(&mut s, -2);
    run(&mut s, &[target("Cyan")]);
    jump(&mut s, 2);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Yellow"])), false));
    // The only channel stands in for the composite (#28411).
    let mut s = after(&[one_ink(), vec![target("composite"), marquee()]].concat());
    jump(&mut s, -1);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Black"])), false));
    // From before the conversion, the ink.
    jump(&mut s, -1);
    jump(&mut s, 1);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Black"])), false));
    // An ink that comes back is shown with the composite.
    let replaced = vec![("channel.newSpot", json!({"name": "Spot"})), delete("Black"), target("composite")];
    let mut s = after(&[one_ink(), replaced].concat());
    jump(&mut s, -2);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Black"])), false));
}

/// Leaving Quick Mask in a Multichannel document targets again what was the target before it (#19853).
#[test]
fn a_jump_to_a_state_in_quick_mask_keeps_the_inks_that_leaving_it_targets() {
    let delete_magenta = ("channel.delete", json!({"channel": "Magenta"}));
    let inks = ((ChannelTarget::Alpha(0), names(&INKS)), true);
    for (steps, left) in [
        // RGB shows the Quick Mask alone and has the alpha channel in the place of Cyan.
        (vec![multichannel(), new_channel("A"), target("Cyan"), quick_mask(), plain("image.mode.rgb")], ((ChannelTarget::Alpha(0), vec![]), false)),
        (vec![multichannel(), quick_mask(), plain("image.mode.rgb")], inks.clone()),
        (vec![multichannel(), target("Yellow"), quick_mask(), delete_magenta.clone()], ((ChannelTarget::Alpha(2), names(&["Yellow"])), false)),
        (vec![multichannel(), quick_mask(), delete_magenta], inks.clone()),
        (vec![multichannel(), quick_mask(), quick_mask()], inks.clone()),
    ] {
        for jumps in [&[-1][..], &[-1, 1, -1]] {
            let mut s = after(&steps);
            jumps.iter().for_each(|by| jump(&mut s, *by));
            assert_eq!((shown(&s).0, every_ink(&s)), (ChannelTarget::Composite, false), "{steps:?}: the Quick Mask is the target");
            run(&mut s, &[quick_mask()]);
            assert_eq!((shown(&s), every_ink(&s)), left, "{steps:?}, jumps {jumps:?}");
        }
    }
    // Quick Mask entered from the composite of RGB, and the state reached has it in Multichannel.
    let mut s = after(&[quick_mask(), quick_mask(), multichannel(), quick_mask()]);
    [-4, 1, 3].into_iter().for_each(|by| jump(&mut s, by));
    run(&mut s, &[quick_mask()]);
    assert_eq!((shown(&s), every_ink(&s)), inks);
    // The only ink stays the target. If the jump makes the Quick Mask the target, leaving it targets the ink.
    for (jumps, target) in [(&[-1][..], ChannelTarget::Alpha(0)), (&[-3, 2], ChannelTarget::Composite)] {
        let mut s = after(&[plain("image.mode.grayscale"), multichannel(), quick_mask(), quick_mask()]);
        jumps.iter().for_each(|by| jump(&mut s, *by));
        assert_eq!(shown(&s).0, target);
        run(&mut s, &[quick_mask()]);
        assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Black"])), false), "jumps {jumps:?}");
    }
    // Picking the composite of a single ink picks the ink (#28411), which leaving Quick Mask targets.
    let mut s = after(&[plain("image.mode.grayscale"), multichannel(), target("composite"), quick_mask(), quick_mask()]);
    jump(&mut s, -1);
    run(&mut s, &[quick_mask()]);
    assert_eq!((shown(&s), every_ink(&s)), ((ChannelTarget::Alpha(0), names(&["Black"])), false));
}

/// The colour channels of another mode are other channels. An alpha channel shown without any stays so (#29067).
#[test]
fn a_jump_to_another_colour_mode_shows_its_colour_channels() {
    let mut s = after(&[plain("image.mode.cmyk"), target("cyan")]);
    jump(&mut s, -1);
    assert_eq!(shown(&s), (ChannelTarget::Composite, names(&COLORS)));
    let mut s = after(&[new_channel("A"), plain("image.mode.cmyk"), target("A")]);
    jump(&mut s, -1);
    assert_eq!(shown(&s), (ChannelTarget::Alpha(0), names(&["A"])));
}

/// Quick Mask is the target while it is on. States with it on the way to one without it change nothing.
#[test]
fn a_jump_out_of_quick_mask_targets_the_composite() {
    let mut s = after(&[quick_mask()]);
    run(&mut s, &[("channel.setVisible", json!({"channel": "red", "visible": false}))]);
    jump(&mut s, -1);
    assert_eq!(shown(&s), (ChannelTarget::Composite, names(&COLORS)));
    let mut s = after(&[quick_mask(), quick_mask()]);
    run(&mut s, &[("channel.setVisible", json!({"channel": "red", "visible": false}))]);
    jump(&mut s, -2);
    assert_eq!(shown(&s), (ChannelTarget::Composite, names(&["Green", "Blue"])));
}

fn active_layer(s: &Session) -> u64 {
    s.active().unwrap().active_layer.unwrap().0
}

/// The mask that is the target is not there in the state reached, or it is but another layer with a mask is active.
#[test]
fn a_jump_away_from_the_targeted_mask_targets_the_composite() {
    for (add, channel, mask) in
        [("layer.layerMask.revealAll", "mask", ChannelTarget::LayerMask), ("layer.vectorMask.revealAll", "vectorMask", ChannelTarget::VectorMask)]
    {
        let masked = [plain("layer.new.layer"), plain(add)];
        let mut s = after(&masked);
        let first = active_layer(&s);
        run(&mut s, &masked);
        run(&mut s, &[marquee(), target(channel), marquee()]);
        jump(&mut s, -1);
        assert_eq!((shown(&s).0, s.tools.mask_targeted), (mask, channel == "mask"));
        jump(&mut s, -2);
        assert_eq!((shown(&s).0, s.tools.mask_targeted), (ChannelTarget::Composite, false), "{channel}: the tools paint on the target");
        run(&mut s, &[plain(add), marquee(), ("layer.select", json!({"layer": first})), target(channel)]);
        jump(&mut s, -1);
        assert_eq!((active_layer(&s) == first, shown(&s).0), (false, ChannelTarget::Composite), "{channel}");
    }
}

/// Both states hold an empty "Alpha 1", but it is not the same channel: the colours show again.
#[test]
fn a_jump_that_only_changes_the_eyes_redraws_the_canvas() {
    let mut s = after(&[plain("channel.new"), plain("channel.delete"), plain("channel.new")]);
    jump(&mut s, -2);
    assert_eq!(shown(&s), (ChannelTarget::Composite, names(&COLORS)));
    assert!(whole_canvas_redrawn(&s));
}

/// The states before and after a Color Sampler share one document, but the jump ends the view of a layer mask.
#[test]
fn a_jump_over_a_color_sampler_that_ends_a_mask_view_redraws_the_canvas() {
    let mut s = after(&[]);
    let background = s.active().unwrap().active_layer.unwrap().0;
    run(&mut s, &[plain("layer.duplicate"), plain("layer.layerMask.revealAll")]);
    let masked = s.active().unwrap().active_layer.unwrap().0;
    run(&mut s, &[("layer.select", json!({"layer": background}))]);
    s.edit_color_samplers("New Color Sampler", vec![[1.0, 1.0]], None).unwrap();
    run(&mut s, &[("layer.select", json!({"layer": masked})), ("view.layerMask", json!({"mode": "gray"}))]);
    assert!(s.active().unwrap().channel_view.layer_mask.is_some());
    jump(&mut s, -1);
    assert!(s.active().unwrap().channel_view.layer_mask.is_none(), "the layer without the mask is active again");
    assert!(whole_canvas_redrawn(&s));
}

/// With every eye off, the picture is the mask of the active layer. Another layer's mask is not the one that was shown.
#[test]
fn a_jump_to_another_active_layer_shows_the_colours_after_its_mask_was_the_picture() {
    let masked = [plain("layer.new.layer"), plain("layer.layerMask.revealAll")];
    let mut s = after(&masked);
    let first = active_layer(&s);
    run(&mut s, &masked);
    run(&mut s, &[marquee(), ("layer.select", json!({"layer": first})), marquee()]);
    run(&mut s, &["red", "green", "blue"].map(|color| ("channel.setVisible", json!({"channel": color, "visible": false}))));
    jump(&mut s, -1);
    assert_eq!((active_layer(&s) == first, shown(&s).1), (true, vec![]), "the mask stays the picture");
    jump(&mut s, -1);
    assert_eq!((active_layer(&s) == first, shown(&s)), (false, (ChannelTarget::Composite, names(&COLORS))));
    assert!(whole_canvas_redrawn(&s));
}
