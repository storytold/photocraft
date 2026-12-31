//! #28043: Image > Auto Tone runs Find Dark & Light Colors when its `algorithm` asks for it, and only then.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const AUTO: &str = "image.autoTone";

/// 17 colour strips over 17 gray ones, one of them brown: the document the issue measured.
fn strips(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 340, "height": 120, "mode": mode, "background": "transparent"})).unwrap();
    s.edit("strips", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for i in 0..17 {
            let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
            let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
            for (y, c) in [(0, top), (60, bottom)] {
                let mut px = c.map(|v| v as f32 / 255.0).to_vec();
                px.resize(surf.format().channels() - 1, 0.0);
                px.push(1.0);
                surf.fill_rect(Rect::new(i * 20, y, i * 20 + 20, y + 60), &px);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn at(s: &Session, half: i32, strip: i32) -> [i32; 3] {
    let px = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(strip * 20 + 10, half * 60 + 30);
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

fn pixels(s: &Session) -> Vec<f32> {
    s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(0, 0, 340, 120))
}

fn assert_strips(s: &Session, wanted: &[(i32, i32, [i32; 3])], within: i32) {
    for (half, strip, want) in wanted {
        let got = at(s, *half, *strip);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= within), "half {half}, strip {strip}: {got:?}, want {want:?}");
    }
}

#[test]
fn the_algorithm_is_chosen_through_auto_tone_and_gives_the_measured_colours() {
    let mut s = strips("rgb");
    let before = pixels(&s);
    s.execute(AUTO, json!({"algorithm": "darkLight"})).unwrap();
    let measured = [
        (0, 0, [0, 0, 0]),
        (0, 4, [64, 48, 32]),
        (0, 8, [128, 95, 63]),
        (0, 12, [191, 143, 95]),
        (0, 16, [255, 191, 127]),
        (1, 0, [27, 48, 79]),
        (1, 4, [80, 95, 119]),
        (1, 8, [186, 143, 138]),
        (1, 12, [186, 191, 198]),
        (1, 16, [239, 238, 237]),
    ];
    assert_strips(&s, &measured, 2);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Auto Tone"));
    assert!(s.undo());
    assert_eq!(pixels(&s), before);
}

#[test]
fn without_the_algorithm_auto_tone_stretches_each_channel_as_before() {
    let mut results = Vec::new();
    for p in [json!({}), json!({"algorithm": null}), json!({"algorithm": "perChannel"})] {
        let mut s = strips("rgb");
        s.execute(AUTO, p).unwrap();
        assert_strips(&s, &[(0, 0, [0, 0, 0]), (0, 8, [128, 102, 68]), (0, 16, [255, 204, 136]), (1, 0, [27, 51, 85]), (1, 16, [239, 255, 255])], 1);
        results.push(pixels(&s));
    }
    assert!(results.windows(2).all(|w| w[0] == w[1]), "naming the default changes nothing");
}

#[test]
fn a_cmyk_document_refuses_the_algorithm_and_keeps_its_pixels() {
    let mut s = strips("cmyk");
    let (before, states) = (pixels(&s), s.active().unwrap().history.past_len());
    let error = s.execute(AUTO, json!({"algorithm": "darkLight"})).unwrap_err().to_string();
    assert!(error.contains("Find Dark & Light Colors") && error.contains("CMYK"), "{error}");
    assert_eq!(pixels(&s), before);
    assert_eq!(s.active().unwrap().history.past_len(), states, "no history state");
    s.execute(AUTO, json!({})).expect("the default still runs there");
}

#[test]
fn an_unknown_algorithm_is_an_error_and_changes_nothing() {
    let mut s = strips("rgb");
    let before = pixels(&s);
    for bad in [json!("bogus"), json!(""), json!(3), json!(["darkLight"])] {
        let result = s.execute(AUTO, json!({"algorithm": bad}));
        assert!(matches!(&result, Err(EngineError::BadParams { cmd, .. }) if cmd == AUTO), "{bad}: {result:?}");
    }
    assert_eq!(pixels(&s), before);
}

/// It compares whole colours, so a targeted channel or mask refuses it instead of stretching that plane by itself.
#[test]
fn a_targeted_channel_refuses_the_algorithm() {
    for target in [json!({"channel": "red"}), json!({"channel": 0})] {
        let mut s = strips("rgb");
        s.execute("channel.new", json!({"fill": "black"})).unwrap();
        s.execute("channel.target", target.clone()).unwrap();
        let before = pixels(&s);
        let error = s.execute(AUTO, json!({"algorithm": "darkLight"})).unwrap_err().to_string();
        assert!(error.contains("composite"), "{target}: {error}");
        assert_eq!(pixels(&s), before, "{target}");
    }
}

/// The refusals come before a floating selection drops: the moved piece still floats, with no History step.
#[test]
fn a_refused_algorithm_leaves_a_moved_floating_selection_floating() {
    for (mode, algorithm) in [("rgb", "bogus"), ("cmyk", "darkLight")] {
        let mut s = strips(mode);
        s.execute("select.rect", json!({"x": 20, "y": 10, "width": 40, "height": 20})).unwrap();
        s.execute("select.float", json!({"dx": 3})).unwrap();
        let float = |s: &Session| crate::float_cmds::floating(s.active().unwrap()).map(|f| (f.layer, f.offset));
        let (before, piece, states) = (pixels(&s), float(&s), s.active().unwrap().history.past_len());
        assert!(piece.is_some(), "the moved piece floats");
        s.execute(AUTO, json!({"algorithm": algorithm})).unwrap_err();
        assert_eq!(float(&s), piece, "{mode}, {algorithm}: the same pending move");
        assert_eq!(s.active().unwrap().history.past_len(), states, "{mode}, {algorithm}: no History state");
        assert_eq!(pixels(&s), before, "{mode}, {algorithm}");
    }
}

#[test]
fn one_colour_and_empty_layers_are_left_alone_without_an_error() {
    for colour in [None, Some([0.4, 0.2, 0.9, 1.0]), Some([0.0, 0.0, 0.0, 1.0]), Some([1.0, 1.0, 1.0, 1.0])] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 340, "height": 120, "background": "transparent"})).unwrap();
        s.edit("colour", |doc, _| {
            if let Some(c) = colour {
                doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 340, 120), &c);
            }
            Ok(())
        })
        .unwrap();
        let before = pixels(&s);
        s.execute(AUTO, json!({"algorithm": "darkLight"})).unwrap();
        assert_eq!(pixels(&s), before, "{colour:?}");
    }
}

#[test]
fn a_selection_is_measured_and_changed_alone() {
    let mut s = strips("rgb");
    // The gray half without its brown strip: both ends are gray, so the stretch keeps gray gray.
    s.execute("select.rect", json!({"x": 0, "y": 60, "width": 160, "height": 60})).unwrap();
    s.execute(AUTO, json!({"algorithm": "darkLight"})).unwrap();
    assert_strips(&s, &[(1, 0, [0, 0, 0]), (1, 7, [255, 255, 255]), (0, 0, [60, 50, 30]), (1, 16, [150, 150, 150])], 0);
}

/// The action file has no key for the algorithm, so such a step must not turn into a plain Auto Tone there.
#[test]
fn an_action_file_refuses_the_step_instead_of_writing_another_algorithm() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = crate::session();
    let steps = |p: Value| vec![ActionStep::new(AUTO, p)];
    s.actions_mut().list.push(Action::new("Plain", steps(json!({})))).unwrap();
    s.actions_mut().list.push(Action::new("Named", steps(json!({"algorithm": "perChannel"})))).unwrap();
    s.actions_mut().list.push(Action::new("Dark", steps(json!({"algorithm": "darkLight"})))).unwrap();
    s.execute("actions.save", json!({"action": "Plain"})).unwrap();
    s.execute("actions.save", json!({"action": "Named"})).unwrap();
    let error = s.execute("actions.save", json!({"action": "Dark"})).unwrap_err().to_string();
    assert!(error.contains("Auto Tone") || error.contains(AUTO), "{error}");
}
