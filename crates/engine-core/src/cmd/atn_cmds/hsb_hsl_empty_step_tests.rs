//! HSB/HSL (`HsbP`) steps without settings leave the image unchanged (#30245). A step with only
//! one of `Inpt` / `Otpt`, the history state of such a step and the command's own default keep
//! today's behaviour. The history state of the step without settings does change (see its test).
use super::*;

fn file(descriptor: Descriptor) -> Vec<u8> {
    atn::write(&AtnFile {
        name: UnicodeString::new_nul("Set"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Step"),
            items: vec![AtnItem { event: AtnEvent::Code(*b"HsbP"), dictionary: b"HSB/HSL".to_vec(), descriptor: Some(descriptor), ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap()
}

fn load(s: &mut Session, bytes: &[u8]) {
    let loaded = s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(bytes)})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]));
}

/// A 4 x 4 document filled with a saturated orange, so a colour-model conversion shows.
fn orange() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "mode": "rgb", "depth": 8, "background": "backgroundColor", "backgroundColor": [0.8, 0.3, 0.1]}))
        .unwrap();
    s
}

fn pixel(s: &mut Session) -> Vec<f64> {
    let v = s.execute("document.pixel", json!({"x": 1, "y": 1})).unwrap();
    v.as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect()
}

fn steps(d: Descriptor) -> Value {
    let Mapped::Steps(steps) = (events::event_for(&AtnEvent::Code(*b"HsbP")).unwrap().from)(&d) else { panic!("kept") };
    assert_eq!(steps[0].0, "filter.other.hsbHsl");
    steps[0].1.clone()
}

fn play_file(d: Descriptor) -> (Vec<f64>, Vec<f64>, usize, usize) {
    let mut s = orange();
    let before = pixel(&mut s);
    let states = s.active().unwrap().history.past_len();
    load(&mut s, &file(d));
    let played = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    (before, pixel(&mut s), states, s.active().unwrap().history.past_len())
}

#[test]
fn a_step_without_settings_loads_as_rgb_to_rgb() {
    assert_eq!(steps(desc("null")), json!({"inputMode": "rgb", "rowOrder": "rgb"}));
}

#[test]
fn a_step_without_settings_changes_no_pixel() {
    let (before, after, _, _) = play_file(desc("null"));
    assert_eq!(before, after);
}

#[test]
fn a_step_without_settings_saved_and_loaded_again_changes_no_pixel() {
    let mut s = orange();
    load(&mut s, &file(desc("null")));
    let saved = s.execute("actions.save", json!({"action": "Step"})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let back = atn::parse(&bytes).unwrap().actions[0].items[0].descriptor.clone().unwrap();
    assert_eq!(back, desc("null").with("Inpt", enm("ClrS", "RGBC")).with("Otpt", enm("ClrS", "RGBC")));
    let (before, after, _, _) = play_file(back);
    assert_eq!(before, after);
}

/// Not measured (#30245): one key keeps today's reading, the other taking Photoshop's default.
#[test]
fn a_step_with_one_key_is_read_as_before() {
    assert_eq!(steps(desc("null").with("Inpt", enm("ClrS", "HSLC"))), json!({"inputMode": "hsl", "rowOrder": "hsb"}));
    assert_eq!(steps(desc("null").with("Otpt", enm("ClrS", "HSLC"))), json!({"inputMode": "rgb", "rowOrder": "hsl"}));
    assert_eq!(steps(desc("null").with("Otpt", enm("ClrS", "RGBC"))), json!({"inputMode": "rgb", "rowOrder": "rgb"}));
}

#[test]
fn a_step_with_both_keys_is_read_as_before() {
    let d = desc("null").with("Inpt", enm("ClrS", "RGBC")).with("Otpt", enm("ClrS", "HSBl"));
    assert_eq!(steps(d), json!({"inputMode": "rgb", "rowOrder": "hsb"}));
    let d = desc("null").with("Inpt", enm("ClrS", "HSBl")).with("Otpt", enm("ClrS", "HSLC"));
    assert_eq!(steps(d), json!({"inputMode": "hsb", "rowOrder": "hsl"}));
}

/// Not measured (#30245): the history state. A step with one key converts and adds one state, as
/// today (with single-history-state folding on, the default).
#[test]
fn playing_a_step_with_one_key_adds_one_history_state() {
    let (_, _, before, after) = play_file(desc("null").with("Inpt", enm("ClrS", "RGBC")));
    assert_eq!(after, before + 1);
}

/// Not measured (#30245): whether the step without settings adds a history state in Photoshop.
/// Today it adds one because it converts. As RGB to RGB the filter command still records a state
/// (`apply_edit` does not check whether the document changed); none is left because playback folds
/// the action into one state and that folding keeps no state for an unchanged document. That
/// folding is the `create_single_history_state` preference, on by default, so this test holds only
/// with the default: with it off, the step still adds an "HSB/HSL" state. This records that.
#[test]
fn playing_a_step_without_settings_adds_no_history_state() {
    let (_, _, before, after) = play_file(desc("null"));
    assert_eq!(after, before);
}

/// A step with one key still converts the image, as today.
#[test]
fn a_step_with_one_key_still_converts() {
    let (before, after, _, _) = play_file(desc("null").with("Inpt", enm("ClrS", "RGBC")));
    assert_ne!(before, after);
}

/// `filter.other.hsbHsl` without parameters keeps its default, RGB to HSB.
#[test]
fn the_command_without_parameters_keeps_its_default() {
    let mut s = orange();
    let before = pixel(&mut s);
    s.execute("filter.other.hsbHsl", json!({})).unwrap();
    assert_ne!(before, pixel(&mut s));
    let mut t = orange();
    t.execute("filter.other.hsbHsl", json!({"inputMode": "rgb", "rowOrder": "hsb"})).unwrap();
    assert_eq!(pixel(&mut s), pixel(&mut t));
}
