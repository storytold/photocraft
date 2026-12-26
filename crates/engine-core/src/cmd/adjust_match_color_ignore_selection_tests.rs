//! Match Color's "Ignore Selection when Applying Adjustment" (#25767): checked, a selection on the
//! target no longer limits which pixels change, while the statistics still follow "Use Selection in
//! Target"; recorded steps carry it as Photoshop's `selection` key (absent = checked).
use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
use photocraft_doc::{Color, ColorMode, Document, Layer, SampleType, Size};
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const CMD: &str = "image.adjustments.matchColor";

/// A 4×1 target, red on the left half and green on the right, beside a flat blue source; the
/// target is active. With `select_left`, the left pixel alone is selected.
fn session(select_left: bool) -> Session {
    let mut s = crate::session();
    s.add_document(Document::with_background("Source", Size::new(4, 1), ColorMode::Rgb, SampleType::U8, Color::rgb(0.1, 0.2, 0.9)), None);
    let mut target = Document::with_background("Target", Size::new(4, 1), ColorMode::Rgb, SampleType::U8, Color::rgb(0.13, 0.75, 0.19));
    let mut layer = Layer::raster("Paint", target.pixel_format());
    let fmt = target.pixel_format();
    let red = photocraft_raster::from_rgba(&fmt, [0.82, 0.19, 0.13, 1.0]);
    let green = photocraft_raster::from_rgba(&fmt, [0.13, 0.75, 0.19, 1.0]);
    layer.surface_mut().unwrap().write_region(target.bounds(), &[red.clone(), red, green.clone(), green].concat());
    target.layers.push(layer);
    s.add_document(target, None);
    assert_eq!(s.active().unwrap().active_layer, s.active().unwrap().doc.layers.last().map(|l| l.id), "the painted layer is the target");
    if select_left {
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
    }
    s
}

fn pixels(s: &Session) -> Vec<[u8; 3]> {
    let px = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
    px.iter().map(|p| [0, 1, 2].map(|i| (p[i] * 255.0).round() as u8)).collect()
}

/// `params` run as given (a source, if any, is in them).
fn run(select_left: bool, params: Value) -> (Vec<[u8; 3]>, Vec<[u8; 3]>) {
    let mut s = session(select_left);
    let before = pixels(&s);
    s.execute(CMD, params).unwrap();
    (before, pixels(&s))
}

fn matched(select_left: bool, mut params: Value) -> (Vec<[u8; 3]>, Vec<[u8; 3]>) {
    params["source"] = json!(0);
    run(select_left, params)
}

#[test]
fn checked_with_a_selection_changes_every_pixel_as_with_no_selection() {
    let (before, ignored) = matched(true, json!({"ignoreSelection": true}));
    let (_, unselected) = matched(false, json!({}));
    assert!(before.iter().zip(&ignored).all(|(a, b)| a != b), "every pixel changes: {before:?} → {ignored:?}");
    assert_eq!(ignored, unselected, "the same pixels as with no selection");
}

/// Below Color Intensity 100 the measured transfer and the plain multiply differ, so Ignore Selection
/// must pick the transfer of the no-selection case, with a source and with Source None.
#[test]
fn checked_with_a_selection_matches_no_selection_below_full_color_intensity() {
    for with_source in [true, false] {
        let go = |select_left: bool, ignore: bool| {
            let mut params = json!({"intensity": 50});
            if ignore {
                params["ignoreSelection"] = json!(true);
            }
            if with_source { matched(select_left, params).1 } else { run(select_left, params).1 }
        };
        let unselected = go(false, false);
        assert_eq!(go(true, true), unselected, "source {with_source}: the same pixels as with no selection");
        assert_ne!(go(true, false), unselected, "source {with_source}: the selection limits the change when not ignored");
    }
}

/// The target statistics still come from the selection when asked, which is not the no-selection transfer.
#[test]
fn checked_with_use_selection_in_target_keeps_the_selection_statistics_at_lower_intensity() {
    let (_, whole) = matched(true, json!({"ignoreSelection": true, "intensity": 50}));
    let (_, red_only) = matched(true, json!({"ignoreSelection": true, "useSelectionInTarget": true, "intensity": 50}));
    assert_ne!(red_only, whole);
}

#[test]
fn unchecked_changes_only_the_selected_pixels() {
    for params in [json!({}), json!({"ignoreSelection": false})] {
        let (before, after) = matched(true, params.clone());
        assert_ne!(after[0], before[0], "{params}: the selected pixel changes");
        assert_eq!(after[1..], before[1..], "{params}: the rest keeps its pixels");
    }
}

#[test]
fn checked_statistics_still_follow_use_selection_in_target() {
    let (before, whole) = matched(true, json!({"ignoreSelection": true}));
    let (_, red_only) = matched(true, json!({"ignoreSelection": true, "useSelectionInTarget": true}));
    assert!(before.iter().zip(&red_only).all(|(a, b)| a != b), "every pixel changes: {before:?} → {red_only:?}");
    assert_ne!(red_only, whole, "the target statistics come from the selected red pixel");
}

/// CodeRabbit on #26601: a targeted colour channel keeps going through the selection, as a targeted channel or layer
/// mask does, so Ignore Selection leaves the targeted channel's unselected values alone.
#[test]
fn ignoring_the_selection_keeps_it_for_a_targeted_colour_channel() {
    let (before, ignored) = matched(true, json!({"ignoreSelection": true, "target": {"color": 0}}));
    let (_, kept) = matched(true, json!({"target": {"color": 0}}));
    assert_ne!(ignored[0], before[0], "the selected pixel's red changes");
    assert_eq!(ignored[0][1..], before[0][1..], "the selected pixel's green and blue stay unchanged");
    assert_eq!(ignored[1..], before[1..], "the unselected pixels keep their red: {before:?} → {ignored:?}");
    assert_eq!(ignored, kept, "Ignore Selection changes nothing for a colour target");
}

#[test]
fn ignoring_with_no_selection_changes_nothing_else() {
    assert_eq!(matched(false, json!({"ignoreSelection": true})), matched(false, json!({})));
}

fn file(d: Descriptor) -> String {
    let item = AtnItem { event: AtnEvent::name("matchColor"), dictionary: b"Match Color".to_vec(), descriptor: Some(d), ..Default::default() };
    let file = AtnFile {
        name: UnicodeString::new_nul("S"),
        actions: vec![AtnAction { name: UnicodeString::new_nul("A"), items: vec![item], ..Default::default() }],
        ..Default::default()
    };
    photocraft_paint::tile::b64_encode(&atn::write(&file).unwrap())
}

fn recorded() -> Descriptor {
    Descriptor::new("null").with("Lght", D::Integer(100)).with("ClrR", D::Integer(100)).with("Fade", D::Integer(0)).with("noReference", D::Boolean(true))
}

/// The params a one-step file loads as, or `None` when the step stays a Photoshop step.
fn loaded(d: Descriptor) -> Option<Value> {
    let mut s = crate::session();
    let r = s.execute("actions.load", json!({"data": file(d)})).unwrap();
    if r["unsupported"] != json!([]) {
        return None;
    }
    let step = &s.actions().list.actions()[0].steps[0];
    assert_eq!(step.command, CMD);
    Some(step.params.clone())
}

/// The `selection` key a one-step action with `params` saves, `Err` when it saves no step.
fn saved_selection(params: Value) -> Result<Option<D>, ()> {
    let mut s = crate::session();
    let step = crate::actions_cmds::ActionStep::new(CMD, params);
    s.actions_mut().list.push(crate::actions_cmds::Action::new("M", vec![step])).unwrap();
    let saved = s.execute("actions.save", json!({"action": "M"})).unwrap();
    let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    let item = &back.actions[0].items[0];
    if item.event.id() != "matchColor" {
        return Err(());
    }
    Ok(item.descriptor.as_ref().unwrap().items.iter().find(|(k, _)| String::from_utf8_lossy(k.as_bytes()).trim_end() == "selection").map(|(_, v)| v.clone()))
}

#[test]
fn recorded_selection_key_maps_to_the_option_and_back() {
    let base = json!({"luminance": 100, "intensity": 100, "fade": 0});
    let mut checked = base.clone();
    checked["ignoreSelection"] = json!(true);
    assert_eq!(loaded(recorded()), Some(checked), "no `selection` key: the box was checked");
    assert_eq!(loaded(recorded().with("selection", D::Boolean(true))), Some(base.clone()), "`selection` true: unchecked");
    assert_eq!(loaded(recorded().with("selection", D::Boolean(false))), None, "an unmeasured value keeps the Photoshop step");

    let mut on = base.clone();
    on["ignoreSelection"] = json!(true);
    assert_eq!(saved_selection(on), Ok(None), "checked saves no `selection` key");
    assert_eq!(saved_selection(base.clone()), Ok(Some(D::Boolean(true))), "the default saves `selection` true");
    let mut off = base;
    off["ignoreSelection"] = json!(false);
    assert_eq!(saved_selection(off), Ok(Some(D::Boolean(true))));
}
