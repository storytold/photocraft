use super::*;
use crate::color_cmds::ColorExt;
use photocraft_color::SampleType;

#[path = "calculations_new_channel_view_tests.rs"]
mod calculations_new_channel_view_tests;
#[path = "new_spot_order_tests.rs"]
mod new_spot_order_tests;

fn session_depth(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": depth})).unwrap();
    s
}

pub(super) fn session() -> Session {
    session_depth(8)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn chan(s: &Session, i: usize, x: i32, y: i32) -> f32 {
    doc(s).channels[i].surface.sample_channel(x, y, 0)
}

fn sel_at(s: &Session, x: i32, y: i32) -> f32 {
    doc(s).selection.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0))
}

fn px(s: &Session, x: i32, y: i32) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
}

fn rect(s: &mut Session, x: i32, y: i32, w: u32, h: u32, mode: &str) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h, "mode": mode})).unwrap();
}

#[test]
fn specs_are_documented_and_registered() {
    crate::install().unwrap();
    for sp in specs() {
        assert!(crate::commands::find(sp.id).is_some(), "{} not registered", sp.id);
        assert!(sp.params.starts_with('{'), "{}", sp.id);
    }
}

#[test]
fn save_selection_new_and_operations() {
    for depth in [8, 16, 32] {
        let mut s = session_depth(depth);
        assert!(s.execute("select.saveSelection", json!({})).is_err(), "needs a selection");
        rect(&mut s, 0, 0, 10, 20, "replace");
        let r = s.execute("select.saveSelection", json!({})).unwrap();
        assert_eq!(r["channel"], 0);
        assert_eq!(r["name"], "Alpha 1");
        let d = doc(&s);
        assert_eq!(d.channels[0].surface.format(), channel_format(d));
        assert_eq!(d.channels[0].surface.format().sample, SampleType::ALL[[8, 16, 32].iter().position(|v| *v == depth).unwrap()]);
        assert_eq!(chan(&s, 0, 5, 5), 1.0);
        assert_eq!(chan(&s, 0, 15, 5), 0.0);

        // add / subtract / intersect / replace into the existing channel
        rect(&mut s, 5, 0, 10, 20, "replace");
        s.execute("select.saveSelection", json!({"channel": 0, "operation": "add"})).unwrap();
        assert_eq!((chan(&s, 0, 2, 5), chan(&s, 0, 12, 5), chan(&s, 0, 20, 5)), (1.0, 1.0, 0.0));
        rect(&mut s, 0, 0, 3, 20, "replace");
        s.execute("select.saveSelection", json!({"channel": 0, "operation": "subtract"})).unwrap();
        assert_eq!((chan(&s, 0, 1, 5), chan(&s, 0, 5, 5)), (0.0, 1.0));
        rect(&mut s, 10, 0, 30, 20, "replace");
        s.execute("select.saveSelection", json!({"channel": "Alpha 1", "operation": "intersect"})).unwrap();
        assert_eq!((chan(&s, 0, 5, 5), chan(&s, 0, 12, 5)), (0.0, 1.0));
        s.execute("select.saveSelection", json!({"channel": 0, "operation": "replace", "name": "Mine"})).unwrap();
        assert_eq!((chan(&s, 0, 5, 5), chan(&s, 0, 30, 5)), (0.0, 1.0));
        assert_eq!(doc(&s).channels[0].name, "Mine");
        assert!(s.execute("select.saveSelection", json!({"operation": "bogus"})).is_err());
        assert!(s.execute("select.saveSelection", json!({"channel": 7, "operation": "add"})).is_err());
    }
}

#[test]
fn load_selection_operations_and_invert() {
    let mut s = session();
    rect(&mut s, 0, 0, 20, 20, "replace");
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("select.loadSelection", json!({"channel": 0})).unwrap();
    assert_eq!((sel_at(&s, 5, 5), sel_at(&s, 25, 5)), (1.0, 0.0));
    s.execute("select.loadSelection", json!({"channel": 0, "invert": true})).unwrap();
    assert_eq!((sel_at(&s, 5, 5), sel_at(&s, 25, 5)), (0.0, 1.0));
    rect(&mut s, 10, 0, 20, 20, "replace");
    s.execute("select.loadSelection", json!({"channel": 0, "operation": "add"})).unwrap();
    assert_eq!((sel_at(&s, 5, 5), sel_at(&s, 25, 5), sel_at(&s, 35, 5)), (1.0, 1.0, 0.0));
    rect(&mut s, 10, 0, 20, 20, "replace");
    s.execute("select.loadSelection", json!({"channel": 0, "operation": "subtract"})).unwrap();
    assert_eq!((sel_at(&s, 15, 5), sel_at(&s, 25, 5)), (0.0, 1.0));
    rect(&mut s, 10, 0, 20, 20, "replace");
    s.execute("select.loadSelection", json!({"channel": "Alpha 1", "operation": "intersect"})).unwrap();
    assert_eq!((sel_at(&s, 15, 5), sel_at(&s, 25, 5)), (1.0, 0.0));
    assert!(s.execute("select.loadSelection", json!({})).is_err());
    assert!(s.execute("select.loadSelection", json!({"channel": 0, "operation": "xor"})).is_err());
    // undo restores the previous selection
    s.undo();
    assert_eq!(sel_at(&s, 25, 5), 1.0);
}

/// Paints the 40 × 20 background with neutral greys, `grey(x)` in column `x` (`edit.fill` is
/// engine-paint's, not in this crate's session).
fn paint_greys(s: &mut Session, grey: impl Fn(usize) -> f32) {
    let d = s.active_mut().unwrap();
    let id = d.active_layer.unwrap();
    let surf = std::sync::Arc::make_mut(d.doc_mut()).layer_mut(id).unwrap().surface_mut().unwrap();
    let n = surf.format().channels();
    let mut px = vec![1.0; 40 * 20 * n];
    for (i, p) in px.chunks_exact_mut(n).enumerate() {
        p[..3].fill(grey(i % 40));
    }
    surf.write_region(Rect::new(0, 0, 40, 20), &px);
}

#[test]
fn intersecting_the_composite_luminosity_with_itself_narrows_it_toward_the_whites() {
    // Luminosity masks: ⌘-click the composite, then ⌘⇧⌥-click it again and again. Each step multiplies the
    // selection by the luminosity, so it narrows to brighter tones while white stays fully selected; Select All
    // minus the lights minus the darks leaves the midtones. Min / max combining left the first unchanged and the
    // second empty.
    for depth in [8, 16] {
        let mut s = session_depth(depth);
        // Neutral greys from black (x 0) to white (x 39).
        paint_greys(&mut s, |x| x as f32 / 39.0);
        let load = |s: &mut Session, operation: &str, invert: bool| {
            s.execute("select.loadSelection", json!({"channel": "composite", "operation": operation, "invert": invert})).unwrap();
            (0..40).map(|x| sel_at(s, x, 5)).collect::<Vec<f32>>()
        };
        let lights = load(&mut s, "new", false);
        let lights2 = load(&mut s, "intersect", false);
        let lights3 = load(&mut s, "intersect", false);
        let step = 1.0 / 255.0 + 1e-6;
        for x in 1..39 {
            assert!(lights2[x] < lights[x] && lights3[x] <= lights2[x], "depth {depth}, x {x}: each step selects every grey less");
            assert!((lights2[x] - lights[x] * lights[x]).abs() <= step, "depth {depth}, x {x}: the step multiplies by the luminosity");
        }
        assert!(lights3[20] < lights2[20], "depth {depth}: a middle grey keeps narrowing");
        assert!([&lights, &lights2, &lights3].iter().all(|l| l[39] == 1.0 && l[0] == 0.0), "depth {depth}: white stays selected, black never is");
        s.execute("select.all", json!({})).unwrap();
        let darks = load(&mut s, "subtract", false);
        assert!(darks[0] == 1.0 && darks[39] == 0.0 && darks[20] > 0.4, "depth {depth}: Select All minus the lights is the darks");
        let mids = load(&mut s, "subtract", true);
        assert!(mids[0] == 0.0 && mids[39] == 0.0, "depth {depth}: the midtones hold neither black nor white");
        assert!(mids[20] > 0.2 && mids[20] > mids[5] && mids[20] > mids[34], "depth {depth}: they peak at the middle grey");
    }
}

#[test]
fn the_composite_loads_its_luminosity_in_the_working_gray() {
    // ⌘-click on the composite converts it into Color Settings › Gray, as Photoshop does: a dot gain gray selects a
    // middle grey clearly less than Gray Gamma 2.2 (about half), so the 50 % ants move with the setting. Inverting
    // inverts that gray, not each colour plane before the conversion.
    let load = |gray: &str, invert: bool| {
        let mut s = session();
        s.execute("edit.colorSettings", json!({"workingGray": gray})).unwrap();
        paint_greys(&mut s, |_| 128.0 / 255.0);
        s.execute("select.loadSelection", json!({"channel": "composite", "invert": invert})).unwrap();
        sel_at(&s, 5, 5)
    };
    let (gamma, dot_gain) = (load("gray-gamma-2.2", false), load("dot-gain-20-compat", false));
    assert!((gamma - 0.5).abs() < 0.03, "Gray Gamma 2.2: a middle grey is about half selected ({gamma})");
    assert!(dot_gain < gamma - 0.05, "a dot gain gray selects it less ({dot_gain} vs {gamma})");
    let inverted = load("dot-gain-20-compat", true);
    assert!((inverted - (1.0 - dot_gain)).abs() <= 1.0 / 255.0 + 1e-6, "inverted: {inverted} vs 1 - {dot_gain}");
}

#[test]
fn channel_management_and_view_state() {
    let mut s = session();
    let r = s.execute("channel.new", json!({"fill": "white", "name": "W"})).unwrap();
    assert_eq!(r["channel"], 0);
    assert_eq!(chan(&s, 0, 3, 3), 1.0);
    // A new channel is targeted and shown alone.
    let st = s.active().unwrap();
    assert_eq!(st.channel_view.target, ChannelTarget::Alpha(0));
    assert!(st.channel_view.alpha_shown(0) && st.channel_view.visible_colors(3) == 0);
    s.execute("channel.new", json!({})).unwrap();
    assert_eq!(doc(&s).channels[1].name, "Alpha 1");
    s.execute("channel.duplicate", json!({"channel": 0})).unwrap();
    assert_eq!(doc(&s).channels[2].name, "W copy");
    s.execute("channel.duplicate", json!({"channel": "red", "invert": true})).unwrap();
    assert_eq!(doc(&s).channels[3].name, "Red copy");
    assert_eq!(chan(&s, 3, 1, 1), 0.0, "white image, inverted");
    s.execute("channel.rename", json!({"channel": 1, "name": "Renamed"})).unwrap();
    assert!(s.execute("channel.rename", json!({"channel": 1, "name": " "})).is_err());
    s.execute("channel.move", json!({"channel": "Renamed", "to": 0})).unwrap();
    let names: Vec<_> = doc(&s).channels.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Renamed", "W", "W copy", "Red copy"]);
    s.execute("channel.target", json!({"channel": 1})).unwrap();
    s.execute("channel.delete", json!({"channel": 0})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0), "target follows its channel");
    s.execute("channel.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
    assert_eq!(doc(&s).channels.len(), 2);
    // Visibility toggles (eye) for colour, composite, alpha.
    s.execute("channel.setVisible", json!({"channel": "blue", "visible": false})).unwrap();
    assert!(!s.active().unwrap().channel_view.color_visible(2));
    s.execute("channel.setVisible", json!({"channel": "composite"})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.visible_colors(3), 3);
    s.execute("channel.setVisible", json!({"channel": 1})).unwrap();
    assert!(s.active().unwrap().channel_view.alpha_shown(1));
    assert!(!s.active().unwrap().channel_view.is_plain(doc(&s)));
    // Viewing state doesn't dirty or add history.
    let hist = s.active().unwrap().history.entries().len();
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), hist);
    let j = s.execute("channel.list", json!({})).unwrap();
    assert_eq!(j["target"]["kind"], "color");
    assert_eq!(j["alpha"].as_array().unwrap().len(), 2);
    // Undo of the delete brings the channel back; the view stays valid.
    s.undo();
    assert_eq!(doc(&s).channels.len(), 3);
}

#[test]
fn invalidated_channel_target_restores_a_visible_composite_only_when_needed() {
    let mut s = session();
    s.execute("channel.new", json!({"name":"Temporary"})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
    assert_eq!(s.active().unwrap().channel_view.visible_colors(3), 0);
    assert!(s.undo(), "undo removes the targeted alpha channel");
    let view = &s.active().unwrap().channel_view;
    assert!(doc(&s).channels.is_empty());
    assert_eq!(view.target, ChannelTarget::Composite);
    assert_eq!(view.visible_colors(3), 3, "invalidated solo view must not leave an empty canvas");

    // Deliberately hiding every eye does not silently restore them when the target is valid.
    let st = s.active_mut().unwrap();
    for channel in 0..3 {
        st.channel_view.set_color_visible(channel, false);
    }
    fix_view(st);
    assert_eq!(st.channel_view.visible_colors(3), 0);

    // A different visible channel remains the user's view when a stale target is repaired.
    s.execute("channel.new", json!({"name":"Keep"})).unwrap();
    let st = s.active_mut().unwrap();
    st.channel_view.target = ChannelTarget::Alpha(9);
    st.channel_view.set_alpha_visible(0, true);
    fix_view(st);
    assert_eq!(st.channel_view.target, ChannelTarget::Composite);
    assert_eq!(st.channel_view.visible_colors(3), 0);
    assert!(st.channel_view.alpha_shown(0));
}

#[test]
fn deleting_an_earlier_channel_keeps_the_last_channel_targeted() {
    for depth in [8, 16, 32] {
        let mut s = session_depth(depth);
        s.execute("channel.new", json!({"name": "Remove", "fill": "black"})).unwrap();
        s.execute("channel.new", json!({"name": "Keep", "fill": "white"})).unwrap();
        let layer_before = px(&s, 5, 5);
        s.execute("channel.delete", json!({"channel": "Remove"})).unwrap();
        assert_eq!(doc(&s).channels[0].name, "Keep");
        let view = &s.active().unwrap().channel_view;
        assert_eq!(view.target, ChannelTarget::Alpha(0), "the surviving target follows its new index");
        assert!(view.alpha_shown(0));
        assert_eq!(view.visible_colors(3), 0, "keep the channel-only view");

        s.execute("image.adjustments.invert", json!({})).unwrap();
        assert_eq!(chan(&s, 0, 5, 5), 0.0, "implicit pixel edits still target Keep");
        assert_eq!(px(&s, 5, 5), layer_before, "the layer must not be edited instead");
        assert!(s.undo());
        assert_eq!(chan(&s, 0, 5, 5), 1.0);
        assert_eq!(px(&s, 5, 5), layer_before);
        assert!(s.redo());
        assert_eq!(chan(&s, 0, 5, 5), 0.0);
        assert_eq!(px(&s, 5, 5), layer_before);
    }
}

#[test]
fn deleting_a_channel_remaps_all_surviving_eyes_and_targets() {
    for target_index in 0..3 {
        let mut s = session();
        for name in ["First", "Middle", "Last"] {
            s.execute("channel.new", json!({"name": name})).unwrap();
        }
        s.execute("channel.target", json!({"channel": target_index})).unwrap();
        for (channel, visible) in [false, false, true].into_iter().enumerate() {
            s.execute("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
        }
        s.execute("channel.delete", json!({"channel": "Middle"})).unwrap();
        let view = &s.active().unwrap().channel_view;
        let expected = match target_index {
            0 => ChannelTarget::Alpha(0),
            1 => ChannelTarget::Composite,
            _ => ChannelTarget::Alpha(1),
        };
        assert_eq!(view.target, expected, "old target {target_index}");
        assert!(!view.alpha_shown(0));
        assert!(view.alpha_shown(1), "Last keeps its eye when Middle is removed");
    }
}

#[test]
fn targeting_the_composite_hides_the_alpha_overlay() {
    for (cmd, params) in [("channel.target", json!({"channel": "composite"})), ("channel.target.composite", json!({}))] {
        let mut s = session();
        s.execute("channel.new", json!({})).unwrap();
        assert!(s.active().unwrap().channel_view.alpha_shown(0));
        s.execute(cmd, params).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.channel_view.visible_colors(3), 3, "{cmd}");
        assert!(!st.channel_view.alpha_shown(0), "{cmd}: the alpha eye turns off");
        assert!(st.channel_view.is_plain(&st.doc), "{cmd}: no overlay left on the image (#4538)");
    }
}

#[test]
fn every_colour_channel_can_hide_while_alpha_stays() {
    let mut s = session();
    s.execute("channel.new", json!({"fill": "white", "name": "Alpha"})).unwrap();
    // A new channel is shown alone. Bring RGB back (the overlay), then turn the RGB eye off.
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    assert!(s.active().unwrap().channel_view.alpha_shown(0));
    assert_eq!(s.active().unwrap().channel_view.visible_colors(3), 3);
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.channel_view.visible_colors(3), 0, "the RGB eye can turn R, G and B off together");
    assert!(st.channel_view.alpha_shown(0), "Alpha stays on");
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    for name in ["red", "green", "blue"] {
        s.execute("channel.setVisible", json!({"channel": name, "visible": false})).unwrap();
    }
    let st = s.active().unwrap();
    assert_eq!(st.channel_view.visible_colors(3), 0, "R, G and B can each be turned off");
    assert!(st.channel_view.alpha_shown(0));
}

#[test]
fn shortcut_slots_target_channels() {
    let mut s = session();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("channel.target.slot3", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Color(0));
    s.execute("channel.target.slot6", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
    assert!(!s.is_enabled("channel.target.slot7"));
    // The reason names the shortcut in the platform's notation (⌘7 on the Mac, Ctrl+7 elsewhere).
    let err = s.execute("channel.target.slot7", json!({})).unwrap_err().to_string();
    assert!(err.contains(if cfg!(target_os = "macos") { "no channel for ⌘7" } else { "no channel for Ctrl+7" }), "{err}");
    s.execute("channel.target.composite", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
    // Grayscale: ⌘3 is the first alpha channel.
    let mut g = crate::session();
    g.execute("file.new", json!({"width": 4, "height": 4, "mode": "gray"})).unwrap();
    g.execute("channel.new", json!({})).unwrap();
    g.execute("channel.target.slot3", json!({})).unwrap();
    assert_eq!(g.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
}

/// Layer Mask Display Options: `channel.options` on `"mask"` sets the rubylith's colour and
/// opacity for every mask. They're a preference (kept across restarts, as in Photoshop), not an
/// undo step, and come back in the result.
#[test]
fn layer_mask_display_options() {
    let mut s = session();
    let o = || crate::prefs::LayerMaskOverlay::default();
    assert_eq!(s.prefs().layer_mask_overlay, o());
    assert_eq!((o().rgb(), o().alpha()), ([1.0, 0.0, 0.0], 0.5));
    let hist = s.active().unwrap().history.entries().len();
    let r = s.execute("channel.options", json!({"channel": "mask", "color": "#00ff00", "opacity": 30})).unwrap();
    assert_eq!(r["layerMaskOverlay"], json!({"color": "#00ff00", "opacity": 30.0}));
    assert_eq!(s.execute("prefs.get", json!({"path": "layerMaskOverlay"})).unwrap(), json!({"color": "#00ff00", "opacity": 30.0}));
    assert_eq!(s.active().unwrap().history.entries().len(), hist, "not an undo step");
    // Just one of them leaves the other; no fields reads them back; out of range clamps.
    s.execute("channel.options", json!({"channel": "mask", "opacity": 250})).unwrap();
    let r = s.execute("channel.options", json!({"channel": "layerMask"})).unwrap();
    assert_eq!(r["layerMaskOverlay"], json!({"color": "#00ff00", "opacity": 100.0}));
    // A layer mask has no name, Color Indicates or solidity here.
    for bad in [json!({"name": "x"}), json!({"indicates": "selected"}), json!({"indicates": "spot"}), json!({"solidity": 20})] {
        let mut p = bad.clone();
        p["channel"] = json!("mask");
        assert!(s.execute("channel.options", p).is_err(), "{bad}");
    }
    assert_eq!(s.prefs().layer_mask_overlay.opacity, 100.0, "a refused call changes nothing");
    // prefs.set validates them like other preferences; prefs.reset restores red at 50 %.
    assert!(s.execute("prefs.set", json!({"path": "layerMaskOverlay.color", "value": "green"})).is_err());
    assert!(s.execute("prefs.set", json!({"path": "layerMaskOverlay.opacity", "value": 101})).is_err());
    s.execute("prefs.reset", json!({"path": "layerMaskOverlay"})).unwrap();
    assert_eq!(s.prefs().layer_mask_overlay, o());
    // A hand-edited settings file can't break the view.
    let odd = crate::prefs::LayerMaskOverlay { color: "nope".into(), opacity: f32::NAN };
    assert_eq!((odd.rgb(), odd.alpha()), ([1.0, 0.0, 0.0], 0.5));
}

#[test]
fn quick_mask_switch_to_selected_areas_colors_and_selects_whole_canvas() {
    let overlay = |s: &Session| {
        let d = doc(s);
        let mask = d.quick_mask.as_ref().unwrap();
        mask.surface.read_region(d.bounds()).into_iter().map(|value| mask.overlay_coverage(value)).collect::<Vec<_>>()
    };

    for depth in [8, 16, 32] {
        let mut s = session_depth(depth);
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert!(overlay(&s).into_iter().all(|coverage| coverage == 0.0), "depth {depth}: untouched Masked Areas has no overlay");
        s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
        assert!(overlay(&s).into_iter().all(|coverage| coverage == 1.0), "depth {depth}: switching colors the whole canvas");

        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        let d = doc(&s);
        let selection = d.selection.as_ref().expect("the whole canvas should be selected");
        assert_eq!(selection.content_bounds(), d.bounds(), "depth {depth}");
        assert!(selection.read_region(d.bounds()).into_iter().all(|coverage| coverage == 1.0), "depth {depth}: full selection coverage");
    }
}

#[test]
fn quick_mask_round_trip_keeps_select_all() {
    // #2743 case 2: a full selection comes back full, in either mode.
    for depth in [8, 16] {
        for indicates in ["masked", "selected"] {
            let mut s = session_depth(depth);
            s.execute("channel.options", json!({"channel": "quickMask", "indicates": indicates})).unwrap();
            s.execute("select.all", json!({})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            assert!(doc(&s).selection.is_some(), "depth {depth} {indicates}: Select All survives");
            assert_eq!((sel_at(&s, 0, 0), sel_at(&s, 39, 19)), (1.0, 1.0), "depth {depth} {indicates}");
            // Switching the mode in between doesn't change what is selected.
            s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            let other = if indicates == "masked" { "selected" } else { "masked" };
            s.execute("channel.options", json!({"channel": "quickMask", "indicates": other})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            assert_eq!((sel_at(&s, 0, 0), sel_at(&s, 39, 19)), (1.0, 1.0), "depth {depth} {indicates}→{other}");
        }
    }
    // A no-selection entry followed by Select All entry: the second one isn't "no selection".
    let mut s = session();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    assert_eq!(sel_at(&s, 20, 10), 1.0);
}

#[test]
fn quick_mask_odd_states_dont_panic() {
    let mut s = crate::session();
    assert!(s.execute("select.editInQuickMaskMode", json!({})).is_err(), "no document");
    let _ = s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"}));
    let mut s = session();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    s.undo();
    s.undo();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
}

#[test]
fn channels_from_selections_preserve_soft_edges_and_clip_to_the_canvas() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 769, "height": 281, "depth": depth})).unwrap();
        let area = doc(&s).bounds();
        for default in [0.0, 0.25] {
            let mut selection = Surface::with_default(PixelFormat::GRAY8, &[default]);
            selection.fill_rect(Rect::new(498, 251, 521, 288), &[0.6]);
            selection.fill_rect(Rect::new(743, 112, 782, 142), &[1.0]);
            selection.fill_rect(Rect::new(1290, -300, 1300, -285), &[0.8]);
            let expected = planes::plane_surface(&sel::mask_from_surface(Some(&selection), area), area, channel_format(doc(&s)));
            s.edit("Selection", |doc, _| {
                doc.selection = Some(selection);
                Ok(())
            })
            .unwrap();
            // New Spot Channel is not available in 32-bit documents (#32128).
            let spot = depth != 32;
            for (command, params) in [("channel.newSpot", json!({})), ("channel.new", json!({"fill":"selection"}))].into_iter().skip(usize::from(!spot)) {
                let selected = doc(&s).selection.clone().unwrap();
                s.execute(command, params).unwrap();
                let channel = &doc(&s).channels.last().unwrap().surface;
                assert!(channel == &expected, "all stored samples, depth {depth}, default {default}, {command}");
                assert_eq!(doc(&s).selection.is_some(), command == "channel.new", "a spot channel takes the place of the selection");
                if depth == 8 && default == 0.0 {
                    // #15980: a tile inside the canvas is shared with the selection, not converted through a plane the
                    // size of the canvas, which took a second on a large document.
                    let tile = |s: &Surface| s.tiles().find(|(c, _)| c.rect().contains(500, 252)).map(|(_, t)| t.clone()).unwrap();
                    assert!(std::sync::Arc::ptr_eq(&tile(channel), &tile(&selected)), "{command}");
                    // Mutating the new channel must not change the selection it was made from, which Undo brings back below.
                    let patch = Rect::new(500, 252, 501, 253);
                    s.edit("Edit channel", |doc, _| {
                        doc.channels[0].surface.fill_rect(patch, &[0.0]);
                        Ok(())
                    })
                    .unwrap();
                    let made_from = if command == "channel.new" { doc(&s).selection.as_ref().unwrap() } else { &selected };
                    assert!(made_from.pixel(500, 252)[0] > 0.0, "{command}");
                    assert_eq!(doc(&s).channels[0].surface.pixel(500, 252), [0.0]);
                    assert!(s.undo());
                }
                assert!(s.undo());
                assert!(doc(&s).channels.is_empty());
                assert!(doc(&s).selection.as_ref() == Some(&selected), "the selection is as it was, depth {depth}, default {default}, {command}");
            }
            if spot {
                s.execute("channel.newSpot", json!({"fromSelection": false})).unwrap();
                assert_eq!(doc(&s).channels[0].surface.tile_count(), 0);
                assert!(s.undo());
            }
        }
    }
}

#[test]
fn switching_a_channel_to_spot_color_keeps_the_gray_it_shows() {
    let mut s = session();
    rect(&mut s, 0, 0, 10, 10, "replace");
    s.execute("channel.new", json!({"fill": "selection"})).unwrap();
    let (white, black) = (chan(&s, 0, 5, 5), chan(&s, 0, 20, 15));
    assert!(white > black, "the selected part shows white");
    // The ink prints where the stored density is high, which is where the channel shows black.
    s.execute("channel.options", json!({"channel": 0, "indicates": "spot"})).unwrap();
    assert!(chan(&s, 0, 20, 15) > chan(&s, 0, 5, 5), "the ink is on the black pixels");
    s.execute("channel.options", json!({"channel": 0, "indicates": "masked"})).unwrap();
    assert_eq!((chan(&s, 0, 5, 5), chan(&s, 0, 20, 15)), (white, black), "back to a plain channel shows the same gray");
    // Changing the ink of a channel that already is spot leaves the plane alone.
    s.execute("channel.options", json!({"channel": 0, "indicates": "spot"})).unwrap();
    let plane = (chan(&s, 0, 5, 5), chan(&s, 0, 20, 15));
    s.execute("channel.options", json!({"channel": 0, "indicates": "spot", "solidity": 30})).unwrap();
    assert_eq!(plane, (chan(&s, 0, 5, 5), chan(&s, 0, 20, 15)));
}

#[test]
fn channel_options_and_spot_channels() {
    let mut s = session();
    rect(&mut s, 0, 0, 10, 10, "replace");
    s.execute("channel.new", json!({"fill": "selection"})).unwrap();
    s.execute("channel.options", json!({"channel": 0, "name": "Opt", "color": "#00ff00", "opacity": 25, "indicates": "selected"})).unwrap();
    let c = &doc(&s).channels[0];
    assert_eq!((c.name.as_str(), c.color, c.indicates), ("Opt", Color::rgb(0.0, 1.0, 0.0), ColorIndicates::SelectedAreas));
    assert!((c.opacity - 0.25).abs() < 1e-6);
    assert_eq!(c.overlay_coverage(1.0), 1.0);
    s.execute("channel.options", json!({"channel": 0, "indicates": "spot", "solidity": 40})).unwrap();
    assert_eq!(doc(&s).channels[0].spot.map(|x| x.1), Some(0.4));
    let r = s.execute("channel.newSpot", json!({"color": "#ff00ff", "solidity": 100})).unwrap();
    let i = r["channel"].as_u64().unwrap() as usize;
    assert_eq!(doc(&s).channels[i].name, "Spot Color 1");
    assert_eq!(chan(&s, i, 5, 5), 1.0, "from the selection");
    // Merge spot: flattens and prints the ink (solid magenta) into the image.
    s.execute("channel.mergeSpot", json!({"channel": i})).unwrap();
    let d = doc(&s);
    assert_eq!(d.layers.len(), 1);
    assert_eq!(d.channels.len(), 1);
    let p = px(&s, 5, 5);
    assert!((p[0] - 1.0).abs() < 0.01 && p[1] < 0.01 && (p[2] - 1.0).abs() < 0.01, "{p:?}");
    assert_eq!(px(&s, 20, 15)[..3], [1.0, 1.0, 1.0]);
}

#[test]
fn apply_image_of_a_cmyk_composite_onto_rgb_keeps_black() {
    // #5787: Black alone (no C, M or Y) applied from a CMYK document onto RGB stays black, and
    // the CMYK white stays white (the merged image goes through RGB, so a few levels of drift).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": "cmyk", "background": "white"})).unwrap();
    {
        let d = s.active_mut().unwrap();
        let id = d.active_layer.unwrap();
        let surf = std::sync::Arc::make_mut(d.doc_mut()).layer_mut(id).unwrap().surface_mut().unwrap();
        let n = surf.format().channels();
        let mut k = vec![0.0; 20 * 20 * n];
        k.chunks_exact_mut(n).for_each(|p| p[3] = 1.0);
        surf.write_region(Rect::new(0, 0, 20, 20), &k);
    }
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.execute("image.applyImage", json!({"source": {"document": 0}, "blending": "normal"})).unwrap();
    let (black, white) = (px(&s, 5, 5), px(&s, 30, 5));
    assert!(black[..3].iter().all(|&v| v < 0.05), "{black:?}");
    assert!(white[..3].iter().all(|&v| v > 0.95), "{white:?}");
}

#[test]
fn apply_image_of_a_cmyk_composite_onto_an_alpha_channel_takes_its_luminosity() {
    // #5787: a CMYK composite reaches a channel as its luminosity, as Calculations reads it, so
    // Black alone stays dark and white stays white.
    for depth in [8, 16] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 20, "mode": "cmyk", "depth": depth, "background": "white"})).unwrap();
        {
            let d = s.active_mut().unwrap();
            let id = d.active_layer.unwrap();
            let surf = std::sync::Arc::make_mut(d.doc_mut()).layer_mut(id).unwrap().surface_mut().unwrap();
            let n = surf.format().channels();
            let mut k = vec![1.0; 20 * 20 * n];
            k.chunks_exact_mut(n).for_each(|p| p[..3].fill(0.0));
            surf.write_region(Rect::new(0, 0, 20, 20), &k);
        }
        let a = s.execute("channel.new", json!({})).unwrap()["channel"].as_u64().unwrap() as usize;
        s.execute("image.applyImage", json!({"blending": "normal", "target": {"channel": a}})).unwrap();
        let b = s.execute("image.calculations", json!({"source1": {}, "source2": {}, "blending": "normal"})).unwrap()["channel"].as_u64().unwrap() as usize;
        let (black, white) = (chan(&s, a, 5, 5), chan(&s, a, 30, 5));
        assert!(black < 0.25 && (white - 1.0).abs() < 1e-3, "depth {depth}: black {black}, white {white}");
        assert!((black - chan(&s, b, 5, 5)).abs() < 1e-3, "depth {depth}: as Calculations reads it");
        // A targeted layer mask is a grayscale target too: it takes the same luminosity.
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        s.execute("image.applyImage", json!({"blending": "normal"})).unwrap();
        let d = s.active().unwrap();
        let m = &d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
        let (mb, mw) = (m.sample_channel(5, 5, 0), m.sample_channel(30, 5, 0));
        assert!((mb - black).abs() < 1e-3 && (mw - 1.0).abs() < 1e-3, "depth {depth}: mask black {mb}, white {mw}");
    }
}

#[test]
fn calculations_results() {
    let mut s = session();
    rect(&mut s, 0, 0, 20, 20, "replace");
    s.execute("select.saveSelection", json!({})).unwrap();
    rect(&mut s, 10, 0, 20, 20, "replace");
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    // Multiply = intersection of the two masks.
    let r = s.execute("image.calculations", json!({"source1": {"channel": 0}, "source2": {"channel": 1}, "blending": "multiply", "name": "X"})).unwrap();
    let i = r["channel"].as_u64().unwrap() as usize;
    assert_eq!(doc(&s).channels[i].name, "X");
    assert_eq!((chan(&s, i, 5, 5), chan(&s, i, 15, 5), chan(&s, i, 25, 5)), (0.0, 1.0, 0.0));
    // Screen = union, at 50% opacity; source 1 inverted.
    s.execute(
        "image.calculations",
        json!({"source1": {"channel": 0, "invert": true}, "source2": {"channel": 1}, "blending": "difference", "result": "selection"}),
    )
    .unwrap();
    // |s2 - (1 - s1)|: x=5: |0-0|=0, x=15: |1-0|=1, x=35: |0-1|=1
    assert_eq!((sel_at(&s, 5, 5), sel_at(&s, 15, 5), sel_at(&s, 35, 5)), (0.0, 1.0, 1.0));
    let r = s
        .execute(
            "image.calculations",
            json!({"source1": {"channel": "composite"}, "source2": {"channel": 1}, "blending": "normal", "opacity": 50, "result": "newDocument"}),
        )
        .unwrap();
    assert_eq!(r["document"], 1);
    let d = doc(&s);
    // A Multichannel document whose one channel stores the result as ink (#14515).
    assert_eq!(d.mode, ColorMode::Multichannel);
    let v = 1.0 - d.channels[0].surface.pixel(5, 5)[0];
    assert!((v - 0.5).abs() < 0.01, "{v}");
    s.set_active(0);
    assert!(s.execute("image.calculations", json!({"source1": {"channel": 0}, "source2": {"channel": 1}, "result": "x"})).is_err());
}

#[test]
fn duplicate_to_other_document() {
    let mut s = session();
    rect(&mut s, 0, 0, 5, 5, "replace");
    s.execute("select.saveSelection", json!({"name": "S"})).unwrap();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": 16})).unwrap();
    s.set_active(0);
    s.execute("channel.duplicate", json!({"channel": "S", "document": 1, "name": "S2"})).unwrap();
    let d1 = &s.documents()[1].doc;
    assert_eq!(d1.channels[0].name, "S2");
    assert_eq!(d1.channels[0].surface.format().sample, SampleType::U16);
    assert_eq!(d1.channels[0].surface.sample_channel(2, 2, 0), 1.0);
    let r = s.execute("channel.duplicate", json!({"channel": 0, "document": "new"})).unwrap();
    assert_eq!(s.documents()[r["document"].as_u64().unwrap() as usize].doc.mode, ColorMode::Grayscale);
}

#[test]
fn image_size_and_rotate_carry_channels_and_quick_mask() {
    let mut s = session();
    rect(&mut s, 0, 0, 10, 20, "replace");
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("image.imageRotation.180", json!({})).unwrap();
    s.execute("image.mode.bits16", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!(d.channels[0].surface.format().sample, SampleType::U16);
    assert_eq!(d.quick_mask.as_ref().unwrap().surface.format().sample, SampleType::U16);
}

#[test]
fn apply_image_rejects_an_unknown_key_and_preserves_both_source_forms() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.edit("Paint source", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let red = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 20, 20), &red);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "black"})).unwrap();

    let cmd = "image.applyImage";
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let err = s.execute(cmd, json!({"sourceDocument": 0, "blending": "normal", "opactiy": 0})).unwrap_err();
    assert!(err.to_string().contains("unknown parameter `opactiy`"));
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);

    let nested = json!({
        "source": {"document": 0, "layer": "merged", "channel": "composite", "invert": false},
        "mask": {"document": 0, "layer": "merged", "channel": "green", "invert": false},
        "blending": "normal"
    });
    let flat = json!({
        "sourceDocument": 0, "sourceLayer": "merged", "sourceChannel": "composite", "sourceInvert": false,
        "maskDocument": 0, "maskLayer": "merged", "maskChannel": "green", "maskInvert": false,
        "blending": "normal"
    });
    s.execute(cmd, nested).unwrap();
    let masked = px(&s, 10, 10);
    let revealed = px(&s, 30, 10);
    assert_eq!(&masked[..3], &[0.0, 0.0, 0.0]);
    assert_eq!(&revealed[..3], &[1.0, 1.0, 1.0]);
    s.undo();
    s.execute(cmd, flat).unwrap();
    assert_eq!((px(&s, 10, 10), px(&s, 30, 10)), (masked, revealed));
}

#[test]
fn apply_image_and_calculations_fail_gracefully_never_panic() {
    // Rule 9: adversarial params must return Err, not panic (guards the empty-source `src[0]` /
    // `.remove(0)` paths in apply_image/calculations).
    let mut s = session();
    for p in [
        json!({}),
        json!({"source": {"channel": 999}}),
        json!({"source": {"channel": "nope"}}),
        json!({"source": {"document": 999}}),
        json!({"blending": "bogus", "opacity": -50}),
    ] {
        // Must return a Result (Ok or Err) without panicking.
        let _ = s.execute("image.applyImage", p.clone());
        let _ = s.execute("image.calculations", p);
    }
    // A well-formed self-apply still works.
    assert!(s.execute("image.applyImage", json!({"source": {"channel": "composite"}})).is_ok());
}

#[test]
fn channel_target_layer_mask_and_vector_mask() {
    let mut s = session();
    // Initially the layer has no mask: targeting mask or vectorMask fails.
    let err_mask = s.execute("channel.target", json!({"channel": "mask"})).unwrap_err().to_string();
    assert!(err_mask.contains("no layer mask"), "{err_mask}");
    let err_vec = s.execute("channel.target", json!({"channel": "vectorMask"})).unwrap_err().to_string();
    assert!(err_vec.contains("no vector mask"), "{err_vec}");

    // Add a layer mask.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    // Target the mask explicitly via channel.target.
    let j = s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(j["target"]["kind"], "layerMask");
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask);
    assert!(s.tools.mask_targeted);

    // Commands that follow target (invert, paint) edit the mask without explicit target.
    s.execute("image.adjustments.invert", json!({})).unwrap();
    let l_id = s.active().unwrap().active_layer.unwrap();
    let mask_sf = &s.active().unwrap().doc.layer(l_id).unwrap().mask.as_ref().unwrap().surface;
    assert_eq!(mask_sf.pixel(10, 10)[0], 0.0, "inverted mask is black");

    // Target composite again.
    let j2 = s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(j2["target"]["kind"], "composite");
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
    assert!(!s.tools.mask_targeted);

    // Issue #2458 repro: new adjustment layer then channel.target {"channel": "mask"}
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let j_adj = s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(j_adj["target"]["kind"], "layerMask");
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask);

    // Vector mask targeting.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    let j_vec = s.execute("channel.target", json!({"channel": "vectorMask"})).unwrap();
    assert_eq!(j_vec["target"]["kind"], "vectorMask");
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::VectorMask);
}

#[test]
fn rejecting_a_mask_eye_preserves_gray_mask_view_and_revision() {
    let mut s = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("view.layerMask", json!({"mode":"gray"})).unwrap();
    let st = s.active().unwrap();
    let before = st.doc.clone();
    let view = st.channel_view.clone();
    let revision = st.revision;
    let steps = st.history.past_len();
    assert!(s.execute("channel.setVisible", json!({"channel":"mask","visible":false})).is_err());
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
    assert_eq!(st.channel_view, view);
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn nonexistent_quick_mask_eye_preserves_view_and_revision() {
    for gray_mask in [false, true] {
        let mut s = session();
        if gray_mask {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("view.layerMask", json!({"mode":"gray"})).unwrap();
        }
        assert!(s.active().unwrap().doc.quick_mask.is_none());
        let st = s.active().unwrap();
        let before = st.doc.clone();
        let view = st.channel_view.clone();
        let revision = st.revision;
        let steps = st.history.past_len();
        assert!(s.execute("channel.setVisible", json!({"channel":"quickMask","visible":true})).is_err());
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
        assert_eq!(st.channel_view, view);
        assert_eq!(st.revision, revision);
        assert_eq!(st.history.past_len(), steps);
    }
}

#[test]
fn channel_eye_recovery_ignores_an_undisplayed_layer_mask() {
    let mut s = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel":"red"})).unwrap();
    assert!(s.active().unwrap().channel_view.shown_layer_mask(&s.active().unwrap().doc).is_none());
    let before = s.active().unwrap().doc.clone();
    s.execute("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.channel_view.visible_colors(3), 3, "an undisplayed mask cannot keep an otherwise empty view alive");
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
}

#[test]
fn clear_with_an_alpha_channel_or_quick_mask_targeted_fills_it_not_the_layer() {
    let mut s = session_depth(16);
    let layer = px(&s, 5, 5);
    s.tools.background = [0.0, 0.0, 0.0, 1.0];
    // A white Alpha 1, targeted.
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    rect(&mut s, 2, 2, 10, 10, "replace");
    s.execute("edit.clear", json!({})).unwrap();
    // The selected part of the channel takes the background colour; the layer stays.
    assert_eq!(chan(&s, 0, 5, 5), 0.0);
    assert_eq!(chan(&s, 0, 15, 5), 1.0, "outside the selection");
    assert_eq!(px(&s, 5, 5), layer, "the layer is untouched");
    s.undo();
    assert_eq!(chan(&s, 0, 5, 5), 1.0, "one undoable step");
    // In Quick Mask mode Delete fills the mask (black = masked), not the layer.
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.clear", json!({})).unwrap();
    let q = doc(&s).quick_mask.as_ref().unwrap().surface.sample_channel(5, 5, 0);
    assert_eq!(q, 0.0);
    assert_eq!(px(&s, 5, 5), layer, "the layer is untouched in Quick Mask mode");
}

#[test]
fn multichannel_composite_does_not_turn_clear_or_transform_into_first_ink_edits() {
    let mut s = session();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let view = &s.active().unwrap().channel_view;
    assert!(view.all_inks, "the composite selects all Multichannel inks");
    assert_eq!(targeted_channel(&s), None, "ordinary Clear keeps composite/layer semantics");

    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    assert!(!s.active().unwrap().channel_view.all_inks, "selecting one ink exits composite targeting");
    assert_eq!(targeted_channel(&s), Some(json!({"target": {"channel": 1}})));
}

#[test]
fn clear_on_the_multichannel_composite_does_not_clear_the_first_ink_channel() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    s.edit("seed layer", |doc, active| {
        let bounds = doc.bounds();
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let color = photocraft_raster::from_rgba(&surface.format(), [0.8, 0.3, 0.6, 1.0]);
        surface.fill_rect(bounds, &color);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let before_inks: Vec<_> = (0..doc(&s).channels.len()).map(|i| chan(&s, i, 2, 2)).collect();
    let replacement = if before_inks[0] < 0.5 { 0.0 } else { 1.0 };
    s.tools.background = [replacement, replacement, replacement, 1.0];

    assert!(!s.is_enabled("edit.clear"), "the composite keeps the empty Background's Clear refusal");
    let error = s.execute("edit.clear", json!({})).unwrap_err().to_string();
    assert!(error.contains("channel"), "the refusal explains the Multichannel layer restriction: {error}");

    let after_inks: Vec<_> = (0..doc(&s).channels.len()).map(|i| chan(&s, i, 2, 2)).collect();
    assert_eq!(after_inks, before_inks, "Clear retains every ink plane");

    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    // One ink has its own colour pair (#28469).
    s.tools.background = [replacement, replacement, replacement, 1.0];
    s.execute("edit.clear", json!({})).unwrap();
    // The channel stores ink: black clears to full ink (#28466).
    assert_eq!(chan(&s, 0, 2, 2), 1.0 - replacement, "Clear still changes an individually targeted ink");
}

#[test]
fn command_backslash_targets_the_layer_mask_and_command_2_the_composite() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.is_enabled("channel.target.layerMask"), "no mask yet");
    assert!(s.execute("channel.target.layerMask", json!({})).is_err());
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    assert_eq!(crate::commands::find("channel.target.layerMask").and_then(|c| c.shortcut), Some("Cmd+\\"));
    s.execute("channel.target.layerMask", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask);
    s.execute("channel.target.composite", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
}

#[test]
fn thumbnail_selection_shape_without_pixel_cache_uses_its_transparency() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":100,"height":80,"depth":depth,"background":"transparent"})).unwrap();
        let id = s.execute("shape.create", json!({"kind":"rect","rect":[20,10,40,30],"fill":"#cc3333"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("Drop render cache", |doc, _| {
            let l = doc.layer_mut(photocraft_doc::LayerId(id)).unwrap();
            if let LayerContent::Shape(shape) = &mut l.content {
                shape.cache = None;
            }
            l.visible = false;
            l.opacity = 0.25;
            Ok(())
        })
        .unwrap();
        s.execute("select.loadSelection", json!({"channel":"transparency","layer":id})).unwrap();
        assert!(sel_at(&s, 30, 20) > 0.99);
        assert!(sel_at(&s, 0, 0) < 0.01, "shape transparency must not select the whole canvas at depth {depth}");
        let b = s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        assert_eq!((b.x0, b.y0, b.width(), b.height()), (20, 10, 40, 30));
    }
}

/// #5335: a single targeted channel is the only Curves popup entry, named as in the Channels panel.
#[test]
fn isolated_curve_channel_matches_the_channels_panel() {
    let mut s = session();
    assert!(isolated_curve_channel(s.active().unwrap()).is_none(), "composite lists every colour channel");
    s.execute("channel.target", json!({"channel": {"color": 1}})).unwrap();
    let green = isolated_curve_channel(s.active().unwrap()).expect("green");
    assert_eq!((green.name.as_str(), green.key, green.tint), ("Green", "green", true));
    assert!(green.translate && green.gray.is_none(), "built-in colour labels follow the language");

    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let mask = isolated_curve_channel(s.active().unwrap()).expect("mask");
    assert_eq!(mask.key, "");
    assert!(!mask.tint);
    assert_eq!(mask.name, format!("{} Mask", doc(&s).layer(s.active().unwrap().active_layer.unwrap()).unwrap().name));

    s.execute("channel.new", json!({"name": "Green", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let alpha = isolated_curve_channel(s.active().unwrap()).expect("alpha");
    assert_eq!((alpha.name.as_str(), alpha.key, alpha.tint), ("Green", "", false));
    assert!(!alpha.translate, "a custom channel name stays exactly as entered");
    assert_eq!(alpha.gray, Some(GraySurface::Alpha(0)));

    let mut qm = session();
    qm.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let row = isolated_curve_channel(qm.active().unwrap()).expect("quick mask");
    assert_eq!((row.name.as_str(), row.tint), ("Quick Mask", false));
    assert_eq!(row.gray, Some(GraySurface::QuickMask));
}

/// #5335: selecting the mask in the Layers panel gives the same isolated Curves channel as
/// selecting it in the Channels panel; the Quick Mask keeps priority.
#[test]
fn layers_panel_mask_target_isolates_the_curve_channel() {
    let mut s = session();
    assert!(isolated_curve_channel_for(s.active().unwrap(), true).is_none(), "a layer without a mask is not targeted");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let by_panel = isolated_curve_channel(s.active().unwrap()).expect("mask targeted from the Channels panel");
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let by_layers = isolated_curve_channel_for(s.active().unwrap(), true).expect("mask targeted from the Layers panel");
    assert_eq!(by_panel, by_layers, "both ways of selecting the mask give the same dropdown");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let row = isolated_curve_channel_for(s.active().unwrap(), true).expect("quick mask wins");
    assert_eq!((row.name.as_str(), row.gray), ("Quick Mask", Some(GraySurface::QuickMask)));
}

/// #6068: a channel can't move on a layer without pixels, or on a position-locked layer; the
/// document stays as it was.
#[test]
fn move_with_a_colour_channel_targeted_refuses_layers_it_cannot_move() {
    let mut s = session();
    // The Background is position-locked.
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let err = s.execute("layer.translate", json!({"dx": 3, "dy": 0})).unwrap_err().to_string();
    assert!(err.contains("position-locked"), "{err}");
    assert_eq!(*s.active().unwrap().doc, *before);
    // A fill layer has no pixels of its own.
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute("layer.translate", json!({"dx": 3, "dy": 0})).is_err());
    assert_eq!(*s.active().unwrap().doc, *before);
}

#[test]
fn move_channel_preserves_native_samples_and_undo_across_modes_and_depths() {
    use photocraft_color::Color;
    use photocraft_doc::Size;

    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut s = crate::session();
            s.add_document(Document::with_background("move", Size::new(8, 4), mode, depth, Color::WHITE), None);
            s.execute("layer.new.layer", json!({})).unwrap();
            s.edit("fixture", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let n = surf.format().channels();
                for y in 0..4 {
                    for x in 0..8 {
                        let mut pixel: Vec<_> = (0..n).map(|c| (x + 1 + y * 8 + c as i32) as f32 / 40.0).collect();
                        if depth == SampleType::F32 {
                            pixel[1] = if x % 2 == 0 { -0.25 } else { 1.75 };
                        }
                        pixel[n - 1] = 0.75;
                        surf.write_pixel(x, y, &pixel);
                    }
                }
                Ok(())
            })
            .unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            let surface = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
            let original = surface(&s);
            let fmt = original.format();
            let bpp = fmt.bytes_per_pixel();
            let bytes = depth.bytes();
            let k = 1;
            let before = original.try_to_interleaved(Rect::new(0, 0, 8, 4)).unwrap();
            s.tools.background = [0.2, 0.4, 0.6, 1.0];
            s.execute("channel.target", json!({"channel":{"color":k}})).unwrap();
            s.execute("layer.translate", json!({"dx":1,"dy":0})).unwrap();
            let after = surface(&s).try_to_interleaved(Rect::new(0, 0, 8, 4)).unwrap();
            for (a, b) in after.chunks_exact(bpp).zip(before.chunks_exact(bpp)) {
                for c in 0..fmt.channels() {
                    if c != k {
                        assert_eq!(&a[c * bytes..(c + 1) * bytes], &b[c * bytes..(c + 1) * bytes], "{mode:?}/{depth:?}/{c}");
                    }
                }
            }
            for x in 1..8 {
                let src = ((x - 1) * bpp) + k * bytes;
                let dst = x * bpp + k * bytes;
                assert_eq!(&after[dst..dst + bytes], &before[src..src + bytes], "{mode:?}/{depth:?}/x={x}");
            }
            s.undo();
            assert_eq!(surface(&s).try_to_interleaved(Rect::new(0, 0, 8, 4)).unwrap(), before);
            s.redo();
            assert_eq!(surface(&s).try_to_interleaved(Rect::new(0, 0, 8, 4)).unwrap(), after);
        }
    }
}

#[test]
fn move_channel_crosses_tiles_and_handles_extreme_offsets() {
    use photocraft_color::Color;
    use photocraft_doc::Size;

    let mut s = crate::session();
    s.add_document(Document::with_background("move", Size::new(260, 2), ColorMode::Rgb, SampleType::F32, Color::WHITE), None);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("fixture", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in 0..260 {
            surf.write_pixel(x, 0, &[x as f32 / 100.0 - 0.5, 0.3, 0.7, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let original = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
    s.execute("channel.target", json!({"channel":"red"})).unwrap();
    s.execute("layer.translate", json!({"dx":9})).unwrap();
    let shifted = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    for x in [127, 128, 129, 255] {
        assert_eq!(shifted.sample_channel(x, 0, 0).to_bits(), original.sample_channel(x - 9, 0, 0).to_bits());
        assert_eq!(shifted.sample_channel(x, 0, 1).to_bits(), original.sample_channel(x, 0, 1).to_bits());
    }
    s.undo();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute("layer.translate", json!({"dx":i32::MIN})).is_err());
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "unrepresentable moves are refused rather than silently dropping samples");
}

/// An opened RGB or CMYK document shows its spot channels (they print over the composite) and
/// hides its alpha channels; a Multichannel document's inks are its composite, so their eyes stay off.
#[test]
fn opened_documents_show_their_spot_channels() {
    use photocraft_color::{Color, ColorMode, PixelFormat};
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Multichannel] {
        let mut d = Document::new("spots", photocraft_doc::Size::new(4, 4), mode, SampleType::U8);
        let fmt = PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false);
        d.channels.push(AlphaChannel::new("Alpha 1", photocraft_raster::Surface::new(fmt)));
        d.channels.push(AlphaChannel { spot: Some((Color::rgb(0.0, 0.6, 0.65), 0.0)), ..AlphaChannel::new("teal", photocraft_raster::Surface::new(fmt)) });
        let mut s = crate::session();
        s.open_document(d, None);
        let v = &s.active().unwrap().channel_view;
        let spot_on = mode != ColorMode::Multichannel;
        assert_eq!((v.alpha_shown(0), v.alpha_shown(1)), (false, spot_on), "{mode:?}");
        assert_eq!(v.visible_colors(color_count(&s.active().unwrap().doc)), color_count(&s.active().unwrap().doc), "{mode:?}: the composite stays on");
    }
}

/// Merge Channels is offered from three grayscale documents of one size, the fewest a mode
/// (RGB or Lab) merges; two never merge (#11451).
#[test]
fn merge_channels_waits_for_three_grayscale_documents() {
    let mut s = crate::session();
    for _ in 0..2 {
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
    }
    s.execute("file.new", json!({"width": 9, "height": 8, "mode": "grayscale"})).unwrap();
    s.set_active(0);
    let why = s.disabled_reason("channel.merge").expect("two of one size are not enough");
    assert!(why.contains("three"), "{why}");
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
    assert!(s.is_enabled("channel.merge"));
    s.execute("channel.merge", json!({"mode": "lab"})).unwrap();
    assert_eq!(s.documents().len(), 2, "the three of one size merged; the other is left");
}

/// The selection's bounds as (x, y, width, height), `None` without one.
fn selection_bounds(s: &Session) -> Option<(i32, i32, u32, u32)> {
    doc(s).selection.as_ref().map(|m| m.content_bounds()).map(|b| (b.x0, b.y0, b.width(), b.height()))
}

/// #17050: a group has no pixels of its own. Loading its transparency changes neither the selection nor the history,
/// and the result says nothing was loaded and why, however the group is named; it isn't an error, so an Action step
/// plays on. A layer inside it and the group's layer mask load as before.
#[test]
fn a_groups_transparency_loads_no_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 500})).unwrap();
    let rect = s.execute("shape.create", json!({"kind": "rect", "rect": [300, 200, 200, 80], "fill": "#000000", "name": "Rect"})).unwrap()["layer"]
        .as_u64()
        .map(photocraft_doc::LayerId)
        .unwrap();
    s.execute("layer.select", json!({"layer": rect.0, "mode": "replace"})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": group.0, "name": "Group"})).unwrap();
    // A selection to keep: subtract and intersect would change it.
    s.execute("select.rect", json!({"x": 20, "y": 30, "width": 40, "height": 50})).unwrap();
    let (kept, steps) = (selection_bounds(&s), s.active().unwrap().history.past_len());
    for (how, layer) in [("by id", Some(json!(group.0))), ("by name", Some(json!("Group"))), ("as the active layer", None)] {
        for operation in ["replace", "add", "subtract", "intersect"] {
            let mut p = json!({"channel": "transparency", "operation": operation});
            if let Some(layer) = &layer {
                p["layer"] = layer.clone();
            }
            let result = s.execute("select.loadSelection", p).unwrap_or_else(|e| panic!("{how}, {operation}: no error: {e}"));
            assert_eq!(result["loaded"], json!(false), "{how}, {operation}: nothing was loaded: {result}");
            assert!(result["reason"].as_str().is_some_and(|r| !r.is_empty()), "{how}, {operation}: the result says why: {result}");
            assert_eq!(result["selected"], json!(kept.is_some()), "{how}, {operation}: the result reports the selection as it is");
            assert_eq!(selection_bounds(&s), kept, "{how}, {operation}: the selection is left as it was");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{how}, {operation}: no history step");
        }
    }
    // Neighbours: the layer inside the group loads its pixels, and the group's own layer mask loads.
    s.execute("select.loadSelection", json!({"channel": "transparency", "layer": rect.0})).unwrap();
    assert_eq!(selection_bounds(&s), Some((300, 200, 200, 80)));
    s.execute("select.rect", json!({"x": 100, "y": 50, "width": 60, "height": 40})).unwrap();
    s.execute("layer.select", json!({"layer": group.0, "mode": "replace"})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    if selection_bounds(&s).is_some() {
        s.execute("select.deselect", json!({})).unwrap();
    }
    s.execute("select.loadSelection", json!({"channel": "mask", "layer": group.0})).unwrap();
    assert_eq!(selection_bounds(&s), Some((100, 50, 60, 40)), "the group's layer mask loads");
    // From a document of another size too: a group has nothing to load, whatever the canvas. A layer there is refused.
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let result = s.execute("select.loadSelection", json!({"document": 0, "channel": "transparency", "layer": group.0})).unwrap();
    assert_eq!(result["loaded"], json!(false), "another document's group: {result}");
    assert_eq!((selection_bounds(&s), s.active().unwrap().history.past_len()), (None, steps), "another document's group changes nothing");
    assert!(s.execute("select.loadSelection", json!({"document": 0, "channel": "transparency", "layer": rect.0})).is_err());
}

/// A floating selection drops before most commands, which moves the selection and adds a Move step. Loading a group's
/// transparency changes nothing, so the piece floats on; loading a layer's still drops it first.
#[test]
fn a_groups_transparency_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.groupLayers", json!({"name": "Group"})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.edit("Paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let state = |s: &Session| {
        let st = s.active().unwrap();
        (selection_bounds(s), st.history.past_len(), crate::float_cmds::floating(st).map(|f| f.offset))
    };
    let before = state(&s);
    assert_eq!(before.2, Some((5, 0)));
    let result = s.execute("select.loadSelection", json!({"channel": "transparency", "layer": group.0})).unwrap();
    assert_eq!(result["loaded"], json!(false), "{result}");
    assert_eq!(state(&s), before, "the selection, the history and the floating piece are left as they were");

    s.execute("select.loadSelection", json!({"channel": "transparency", "layer": "Paint"})).unwrap();
    assert!(state(&s).2.is_none(), "a layer's transparency loads, so the piece drops first");
    assert_eq!(selection_bounds(&s), Some((15, 10, 20, 20)), "it loads the pixels where the piece dropped");
}

#[test]
fn loading_a_layers_transparency_reads_only_its_tiles_with_the_same_result() {
    // A layer's own transparency is read from its tiles alone (`transparency_band`); the
    // selection must match the full-canvas path (`planes` + `combine_scaled`) for the same source.
    let cmd = "select.loadSelection";
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 300, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(10, 10, 50, 30), &[1.0, 0.0, 0.0, 0.5]);
        surf.fill_rect(photocraft_geom::Rect::new(300, 100, 420, 250), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let modes = [("new", SelectionMode::Replace), ("add", SelectionMode::Add), ("subtract", SelectionMode::Subtract), ("intersect", SelectionMode::Intersect)];
    for (op, mode) in modes {
        if op != "new" {
            rect(&mut s, 20, 15, 400, 200, "new");
        }
        let p = json!({"channel": "transparency", "layer": id.0, "operation": op});
        let (old, area) = (doc(&s).selection.clone(), doc(&s).bounds());
        let src = super::refs::resolve_source(&s, &p, cmd, true).unwrap();
        assert!(src.transparency_band(&|| false).is_some(), "{op}: a layer's own transparency takes the band path");
        let plane = src.planes(cmd).unwrap().into_iter().next().unwrap();
        let expected = sel::combine_scaled(old.as_ref(), &plane, area, mode);
        s.execute(cmd, p).unwrap();
        for y in (0..300).step_by(7) {
            for x in (0..600).step_by(7) {
                let want = expected.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0));
                let got = sel_at(&s, x, y);
                assert!((want - got).abs() < 1e-4, "{op}: ({x}, {y}): {got} vs {want}");
            }
        }
    }
}

#[test]
fn adding_to_a_selection_past_the_canvas_edge_matches_the_full_canvas_path() {
    // The band path keeps the old selection outside the band; the full-canvas path keeps only
    // the canvas. A selection a transform moved past the edge must come out the same either way.
    let cmd = "select.loadSelection";
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 300, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(300, 100, 420, 250), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    for (op, mode) in [("add", SelectionMode::Add), ("subtract", SelectionMode::Subtract)] {
        s.edit("off-canvas selection", |doc, _| {
            let mut m = Surface::new(PixelFormat::GRAY8);
            m.fill_rect(Rect::new(-700, -400, 350, 150), &[1.0]);
            doc.selection = Some(m);
            Ok(())
        })
        .unwrap();
        let p = json!({"channel": "transparency", "layer": id.0, "operation": op});
        let (old, area) = (doc(&s).selection.clone(), doc(&s).bounds());
        let src = super::refs::resolve_source(&s, &p, cmd, true).unwrap();
        let plane = src.planes(cmd).unwrap().into_iter().next().unwrap();
        let expected = sel::combine_scaled(old.as_ref(), &plane, area, mode);
        s.execute(cmd, p).unwrap();
        let got = doc(&s).selection.clone();
        let bounds = |m: &Option<Surface>| m.as_ref().map_or(Rect::EMPTY, Surface::content_bounds);
        assert_eq!(bounds(&got), bounds(&expected), "{op}: the same extent as the full-canvas path");
        for (x, y) in [(10, 10), (340, 140), (360, 120), (400, 200)] {
            let at = |m: &Option<Surface>| m.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0));
            assert!((at(&got) - at(&expected)).abs() < 1e-4, "{op}: ({x}, {y})");
        }
    }
}

#[test]
fn selecting_a_layer_without_the_implicit_mask_restores_the_composite() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    let lower = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel":"composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
    let st = s.active().unwrap();
    assert!(st.channel_view.fallback_layer_mask(&st.doc, st.active_layer).is_some());
    let upper = st.active_layer;
    s.execute("layer.renameLayer", json!({"layer":lower.0,"name":"Renamed"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, upper);
    assert_eq!(st.channel_view.visible_colors(3), 0, "an explicit-layer command must leave the implicit mask visible");
    s.execute("layer.select", json!({"layer":lower.0})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, Some(lower));
    assert_eq!(st.channel_view.visible_colors(3), 3);
    s.execute("layer.select", json!({"layer":upper.unwrap().0})).unwrap();
    s.execute("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.visible_colors(3), 0);
    s.execute("layer.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.visible_colors(3), 3, "the only mask was deleted");
}
