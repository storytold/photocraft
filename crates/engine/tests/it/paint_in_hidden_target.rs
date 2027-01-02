//! Tests that run paint commands, moved from the engine-core `hidden_target` tests, and the edits a hidden layer refuses (#10476, #27088).

use serde_json::json;

use photocraft_engine::hidden_target::HIDDEN;

use photocraft_engine::Session;

fn session() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, id)
}

fn pixel(s: &mut Session) -> serde_json::Value {
    s.execute("document.pixel", json!({"x": 10, "y": 10})).unwrap()
}

#[test]
fn painting_or_moving_a_hidden_layer_is_refused() {
    let (mut s, id) = session();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for (cmd, p) in [
        ("paint.stroke", json!({"points": [[10, 10], [20, 20]], "color": "#ff0000"})),
        ("paint.bucket", json!({"x": 10, "y": 10})),
        ("paint.gradient", json!({"from": [0, 0], "to": [60, 60]})),
        ("layer.translate", json!({"dx": 5, "dy": 0})),
    ] {
        let e = s.execute(cmd, p).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{cmd}: {e}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "nothing changed");
    // Shown again, it paints.
    s.execute("layer.setProps", json!({"layer": id, "visible": true})).unwrap();
    s.execute("paint.stroke", json!({"points": [[10, 10], [12, 12]], "color": "#ff0000", "size": 9})).unwrap();
    assert_ne!(pixel(&mut s), json!([1.0, 1.0, 1.0, 1.0]));
}

/// #27131: past the end of its clip a video layer has no frame that could keep a stroke.
#[test]
fn painting_a_video_layer_past_the_end_of_its_clip_is_refused() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    s.execute("timeline.create", json!({"duration": 3})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    // A new blank video layer lasts at least five seconds (#30667).
    s.edit("Shorten Clip", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().frames.truncate(3);
        Ok(())
    })
    .unwrap();
    s.execute("timeline.setProps", json!({"duration": 5})).unwrap();
    let paints = [
        ("paint.stroke", json!({"points": [[10, 10], [12, 12]], "color": "#ff0000", "size": 9})),
        ("paint.bucket", json!({"x": 10, "y": 10, "color": "#00ff00"})),
        ("paint.gradient", json!({"from": [0, 0], "to": [60, 60]})),
        ("edit.fill", json!({"color": "#0000ff"})),
    ];
    s.execute("timeline.setFrame", json!({"frame": 3})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for (cmd, p) in &paints {
        let e = s.execute(cmd, p.clone()).unwrap_err().to_string();
        assert!(e.contains(photocraft_engine::video_cmds::PAST_CLIP_END), "{cmd}: {e}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "no history step");
    s.execute("timeline.setFrame", json!({"frame": 2})).unwrap();
    for (cmd, p) in &paints {
        s.execute(cmd, p.clone()).unwrap_or_else(|e| panic!("{cmd} on the clip's last frame: {e}"));
    }
    assert_ne!(pixel(&mut s), json!([1.0, 1.0, 1.0, 1.0]));
}

#[test]
fn a_layer_in_a_hidden_group_is_hidden() {
    let (mut s, id) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let g = s.active().unwrap().active_layer.unwrap().0;
    assert_ne!(g, id, "the new group is active");
    s.execute("layer.setProps", json!({"layer": g, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": id})).unwrap();
    assert!(s.execute("paint.stroke", json!({"points": [[10, 10]]})).unwrap_err().to_string().contains(HIDDEN));
}

/// #33248, #33523: Burn and Dodge look at the layer's own eye only. Their Alt strokes, the Sponge and a layer mask keep
/// the refusal.
#[test]
fn dodge_and_burn_work_on_a_pixel_layer_in_a_hidden_group() {
    for cmd in ["paint.dodge", "paint.burn"] {
        tones_a_pixel_layer_in_a_hidden_group(cmd);
    }
}

fn tones_a_pixel_layer_in_a_hidden_group(cmd: &str) {
    let (mut s, id) = session();
    s.execute("edit.fill", json!({"color": "#808080"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let g = s.active().unwrap().active_layer.unwrap().0;
    let before = pixel(&mut s);
    s.execute("layer.setProps", json!({"layer": g, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": id})).unwrap();
    let click = |target: &str| json!({"points": [[10, 10]], "size": 9, "target": target});
    let mut alt_stroke = click("pixels");
    alt_stroke["altSwap"] = json!(true);
    for (refused, params) in [("paint.sponge", click("pixels")), (cmd, click("mask")), (cmd, alt_stroke)] {
        let e = s.execute(refused, params.clone()).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{refused} {params}: {e}");
    }
    // Colour channels were not measured: an explicit target and the Channels panel's selection stay refused.
    let steps = s.active().unwrap().history.past_len();
    for target in [json!({"colors": [0]}), json!({"colors": [0, 1]}), json!({"color": 2})] {
        let params = json!({"points": [[10, 10]], "size": 9, "target": target});
        let e = s.execute(cmd, params).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{cmd} {target}: {e}");
    }
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let e = s.execute(cmd, json!({"points": [[10, 10]], "size": 9})).unwrap_err().to_string();
    assert!(e.contains(HIDDEN), "{cmd}, red channel targeted: {e}");
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{cmd}: the refused strokes changed nothing");
    s.execute(cmd, click("pixels")).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{cmd}");
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert!(s.execute(cmd, click("pixels")).unwrap_err().to_string().contains(HIDDEN), "{cmd}: its own eye off");
    for layer in [id, g] {
        s.execute("layer.setProps", json!({"layer": layer, "visible": true})).unwrap();
    }
    let after = pixel(&mut s);
    let (from, to) = (before[0].as_f64().unwrap(), after[0].as_f64().unwrap());
    assert!(if cmd == "paint.dodge" { to > from } else { to < from }, "{cmd} shows with the group: {before} -> {after}");
}

#[test]
fn alpha_channels_of_a_hidden_layer_still_paint() {
    let (mut s, id) = session();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("paint.stroke", json!({"points": [[10, 10], [20, 20]], "target": {"channel": 0}})).unwrap();
}

#[test]
fn named_destinations_cannot_bypass_hidden_layer_protection() {
    let (mut s, hidden) = session();
    s.execute("layer.setProps", json!({"layer":hidden,"name":"hidden","visible":false})).unwrap();
    s.execute("layer.new.layer", json!({"name":"visible"})).unwrap();
    for (command, mut params) in [
        ("paint.stroke", json!({"points":[[8,8]]})),
        ("paint.pencil", json!({"points":[[8,8]]})),
        ("paint.bucket", json!({"x":8,"y":8})),
        ("paint.gradient", json!({"from":[0,0],"to":[16,16]})),
    ] {
        params["layer"] = json!("hidden");
        params["target"] = json!({"colors":[0,2]});
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let err = s.execute(command, params).unwrap_err().to_string();
        assert!(err.contains(HIDDEN), "{command}: {err}");
        assert_eq!(s.active().unwrap().doc.layer(photocraft_doc::LayerId(hidden)), before.layer(photocraft_doc::LayerId(hidden)));
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

/// #10476, #27088: the filters, Fill and its keys, Stroke, Cut and Clear are refused and greyed on a
/// hidden layer, with a selection or without one, and leave the clipboard alone. Copy goes through: it
/// copies the hidden layer's pixels.
#[test]
fn filters_and_selection_edits_on_a_hidden_layer_are_refused() {
    let (mut s, id) = session();
    s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    for select in ["select.all", "select.deselect"] {
        s.execute(select, json!({})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        for (cmd, p) in [
            ("filter.blur.gaussianBlur", json!({"radius": 2})),
            ("filter.other.minimum", json!({"radius": 1})),
            ("edit.cut", json!({})),
            ("edit.clear", json!({})),
            ("edit.stroke", json!({"width": 3, "color": "#ff0000", "location": "inside"})),
            ("edit.fill", json!({"color": [1.0, 0.0, 0.0]})),
            ("edit.fillForeground", json!({})),
            ("edit.fillBackground", json!({})),
            ("edit.fillForegroundPreserve", json!({})),
            ("edit.fillBackgroundPreserve", json!({})),
            ("edit.fillHistory", json!({})),
        ] {
            let e = s.execute(cmd, p).unwrap_err().to_string();
            assert!(e.contains(HIDDEN), "{cmd} after {select}: {e}");
            assert!(!s.is_enabled(cmd), "{cmd} is greyed after {select}");
        }
        assert_eq!(s.active().unwrap().history.entries().len(), steps, "nothing changed");
        assert!(s.clipboard.is_none(), "a refused Cut copies nothing");
    }
    assert!(s.is_enabled("filter.convertForSmartFilters"), "converting only wraps the layer");
    s.execute("select.all", json!({})).unwrap();
    // Copy copies the hidden layer's pixels, and Paste makes a visible layer of them.
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(pixel(&mut s), json!([0.0, 1.0, 0.0, 1.0]), "the pasted layer shows the hidden green");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": true})).unwrap();
    assert_eq!(pixel(&mut s), json!([0.0, 1.0, 0.0, 1.0]));
    assert!(s.is_enabled("filter.blur.gaussianBlur"), "shown again, it filters");
}

/// Review on #10495: a channel target lifts the refusal only for the commands that act on it.
/// A render filter paints the layer whatever the target says, and Cut never reads one — a
/// target in its params must not wave the refusal through.
#[test]
fn a_channel_target_a_command_ignores_does_not_lift_the_refusal() {
    let (mut s, id) = session();
    s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for (cmd, p) in [
        // The render filters take the layer, never the channel.
        ("filter.render.tree", json!({"target": {"channel": 0}, "baseTreeType": 7})),
        ("filter.render.flame", json!({"target": {"channel": 0}})),
        // Stroke strokes the layer while a channel is targeted.
        ("edit.stroke", json!({"target": {"channel": 0}})),
        // Cut reads no channel target: it always clears the layer's pixels.
        ("edit.cut", json!({"target": "quickMask"})),
    ] {
        let e = s.execute(cmd, p).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{cmd}: {e}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "the hidden layer is untouched");
    // The commands that do act on the channel still go through.
    s.execute("paint.stroke", json!({"points": [[10, 10], [20, 20]], "target": {"channel": 0}})).unwrap();
    s.execute("edit.fill", json!({"color": [1.0, 0.0, 0.0], "target": {"channel": 0}})).unwrap();
}

/// #10476 review: the exemption follows the target and the layer each command really uses.
/// Lens Correction, Adaptive Wide Angle and Vanishing Point never take a channel, Liquify and Camera Raw
/// do; Cut cuts the layer's pixels whatever is targeted; and Clear does read a `"layer"` param, so a
/// hidden layer named there is refused even from a visible active layer.
#[test]
fn the_exemption_follows_the_target_and_layer_each_command_really_uses() {
    let (mut s, hidden) = session();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": hidden})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    // Cut copies the channel it is given but clears the layer's own pixels.
    let e = s.execute("edit.cut", json!({"target": {"channel": 0}})).unwrap_err().to_string();
    assert!(e.contains(HIDDEN), "edit.cut: {e}");
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "the hidden layer is untouched");
    for (cmd, refused) in [
        ("filter.lensCorrection", Some(HIDDEN)),
        ("filter.adaptiveWideAngle", Some(HIDDEN)),
        ("filter.vanishingPoint", Some(HIDDEN)),
        ("filter.liquify", None),
        ("filter.cameraRaw", None),
    ] {
        assert_eq!(photocraft_engine::hidden_target::refusal(&s, cmd, &json!({"target": {"channel": 0}})), refused, "{cmd}");
    }
    // Clear does act on the targeted channel, so it goes through.
    s.execute("edit.clear", json!({})).unwrap();
    // Clear takes a `"layer"` param, so the hidden layer named there is refused even while a
    // visible layer is active and the composite is targeted.
    let shown = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("layer.select", json!({"layer": shown})).unwrap();
    let e = s.execute("edit.clear", json!({"layer": hidden})).unwrap_err().to_string();
    assert!(e.contains(HIDDEN), "a hidden layer named in the params: {e}");
    s.execute("edit.clear", json!({"layer": shown})).unwrap();
}

/// #10476 review: in Quick Mask mode Copy is let through, and what it copies has to be the
/// Quick Mask — a hidden layer's pixels must not reach the clipboard through it.
#[test]
fn copy_in_quick_mask_mode_copies_the_mask_and_not_the_hidden_layer() {
    let (mut s, id) = session();
    s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 32})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    let clip = s.clipboard.as_ref().expect("something was copied");
    assert_eq!(clip.surface.format().mode, photocraft_color::ColorMode::Grayscale, "the Quick Mask copies as grayscale, not the layer's pixels");
}

/// #10476 review: the refusal is about the one layer, not the document. With a hidden layer
/// and a visible one side by side and a selection active, every gated command is refused on
/// the hidden one and goes through on the visible one, in the same session. (Copy is not
/// gated: it copies a hidden layer too.)
#[test]
fn a_visible_layer_still_takes_every_command_the_hidden_one_refuses() {
    let (mut s, hidden) = session();
    let shown = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": shown, "mode": "replace"})).unwrap();
    s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let cmds = [
        ("filter.blur.gaussianBlur", json!({"radius": 2})),
        ("edit.cut", json!({})),
        ("edit.clear", json!({})),
        ("edit.fill", json!({"color": [1.0, 0.0, 0.0]})),
    ];
    // On the hidden layer: refused, every one of them.
    s.execute("layer.select", json!({"layer": hidden, "mode": "replace"})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for (cmd, p) in &cmds {
        let e = s.execute(cmd, p.clone()).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "hidden {cmd}: {e}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "the hidden layer is untouched");
    // On the visible one, in the same document: each goes through. Pixels and selection are
    // restored before each, since Cut takes both away.
    s.execute("layer.select", json!({"layer": shown, "mode": "replace"})).unwrap();
    for (cmd, p) in &cmds {
        s.execute("select.all", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
        s.execute(cmd, p.clone()).unwrap_or_else(|e| panic!("visible {cmd}: {e}"));
    }
    assert!(s.is_enabled("filter.blur.gaussianBlur"), "and the filter is not greyed out for it");
}

/// autocraft-bot on #10495: the Filter Gallery's catalogue query reads no pixels, so a hidden
/// layer doesn't refuse it, as the Bitmap-mode check already lets it through; running the gallery
/// is still refused.
#[test]
fn the_filter_gallery_catalogue_still_answers_on_a_hidden_layer() {
    let (mut s, id) = session();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    let list = s.execute("filter.filterGallery", json!({"list": true}));
    assert!(list.is_ok(), "the catalogue query answers on a hidden layer: {list:?}");
    let run = s.execute("filter.filterGallery", json!({})).unwrap_err().to_string();
    assert!(run.contains(HIDDEN), "running the gallery is still refused: {run}");
}

/// #27088: a hidden layer's targeted mask is refused too, as measured in the reference application.
#[test]
fn a_targeted_mask_of_a_hidden_layer_is_refused() {
    let (mut s, id) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for cmd in ["edit.fill", "edit.stroke", "edit.cut", "edit.clear", "filter.blur.gaussianBlur"] {
        let e = s.execute(cmd, json!({"target": "mask"})).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{cmd}: {e}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
}

/// #27088: only the layer's own eye refuses these edits. The reference application runs them on a layer
/// that is hidden by its group alone, though it refuses to paint there.
#[test]
fn a_layer_hidden_only_by_its_group_still_takes_the_edits() {
    let (mut s, id) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": id})).unwrap();
    for (cmd, p) in [
        ("edit.fill", json!({"color": [0.0, 1.0, 0.0]})),
        ("edit.stroke", json!({"width": 2, "location": "inside"})),
        ("filter.blur.gaussianBlur", json!({"radius": 2})),
        ("edit.clear", json!({})),
        ("edit.fillForeground", json!({})),
        ("edit.cut", json!({})),
    ] {
        s.execute("select.all", json!({})).unwrap();
        assert!(s.is_enabled(cmd), "{cmd} is live");
        s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
}

/// CodeRabbit on #29146: a hidden type layer names the hidden layer, not its kind, in the refusal and
/// in the menu's reason; showing the layer is what makes the filter available again.
#[test]
fn a_hidden_type_layer_is_refused_as_hidden() {
    let (mut s, _) = session();
    s.execute("type.create", json!({"text": "Hi", "x": 10, "y": 40})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    for cmd in ["filter.blur.blurMore", "edit.fill", "edit.stroke", "edit.cut"] {
        let e = s.execute(cmd, json!({})).unwrap_err().to_string();
        assert!(e.contains(HIDDEN), "{cmd}: {e}");
        assert_eq!(s.disabled_reason(cmd).as_deref(), Some(HIDDEN), "{cmd}");
    }
    // A colour channel target too; a malformed one keeps its own error. Running and asking agree.
    for (target, hidden) in [(json!({"color": 0}), true), (json!({"color": 99}), false), (json!({"color": 0, "colors": [1]}), false)] {
        let p = json!({"target": target});
        let e = s.execute("filter.blur.blurMore", p.clone()).unwrap_err().to_string();
        let why = s.disabled_reason_with("filter.blur.blurMore", &p).unwrap();
        assert_eq!((e.contains(HIDDEN), why == HIDDEN), (hidden, hidden), "{p}: {e} / {why}");
    }
}

/// CodeRabbit on #29146: a render filter told to draw on a new layer leaves the hidden layer alone, so it runs.
#[test]
fn a_render_filter_on_a_new_layer_runs_over_a_hidden_one() {
    let (mut s, id) = session();
    s.execute("edit.fill", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    let frame = |new: bool| json!({"frame": 13, "newLayer": new});
    assert!(s.execute("filter.render.pictureFrame", frame(false)).unwrap_err().to_string().contains(HIDDEN));
    let made = s.execute("filter.render.pictureFrame", frame(true)).unwrap();
    assert_ne!(made["layer"].as_u64(), Some(id), "drawn on a new layer");
    s.execute("layer.setProps", json!({"layer": made["layer"], "visible": false})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": true})).unwrap();
    assert_eq!(pixel(&mut s), json!([0.0, 1.0, 0.0, 1.0]), "the hidden layer kept its pixels");
}

/// Review on #29146: automation tells the refusal of a greyed edit from a real failure.
#[test]
fn a_refused_edit_reaches_automation_as_a_disabled_command() {
    let (mut s, id) = session();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    for cmd in ["edit.fill", "edit.cut", "filter.blur.gaussianBlur"] {
        let mut reply = json!({});
        s.execute(cmd, json!({})).unwrap_err().insert_automation_fields(&mut reply);
        assert_eq!(reply, json!({"errorCode": "command_disabled", "reason": HIDDEN}), "{cmd}");
    }
}

/// Review on #29146: a render filter draws on a new layer when the target has no pixels, so a hidden type layer
/// doesn't stop it.
#[test]
fn a_render_filter_runs_over_a_hidden_layer_without_pixels() {
    let (mut s, _) = session();
    let text = s.execute("type.create", json!({"text": "Hi", "x": 10, "y": 40})).unwrap()["layer"].as_u64();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert!(s.is_enabled("filter.render.pictureFrame"));
    let made = s.execute("filter.render.pictureFrame", json!({"frame": 13})).unwrap();
    assert_eq!(made["newLayer"], json!(true));
    assert_ne!(made["layer"].as_u64(), text);
}
