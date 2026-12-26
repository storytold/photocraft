//! #29324: Stroke Path's Simulate Pressure fades the effect of the toning, focus, Smudge and Mixer brushes to both ends of
//! the path, and thins the Pattern Stamp's stroke.

use photocraft_engine::paint::brush::Control;
use photocraft_raster::from_rgba;
use serde_json::json;

use super::{brush_for_tool, fresh_brush, sync_tool_brush};
use crate::PhotocraftApp;
use crate::state::Tool;

const FADING: [(&str, Tool); 7] = [
    ("dodge", Tool::Dodge),
    ("burn", Tool::Burn),
    ("sponge", Tool::Sponge),
    ("blur", Tool::Blur),
    ("sharpen", Tool::Sharpen),
    ("smudge", Tool::Smudge),
    ("mixerBrush", Tool::MixerBrush),
];

/// A 400 x 60 document with a straight path from x 50 to x 350 over soft orange stripes, or over nothing.
fn app(stripes: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 60, "background": "transparent"})).unwrap();
    if stripes {
        app.session
            .edit("setup", |doc, active| {
                let bounds = doc.bounds();
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = surf.format();
                let mut data = Vec::new();
                for _ in bounds.y0..bounds.y1 {
                    for x in bounds.x0..bounds.x1 {
                        data.extend(from_rgba(&fmt, [[0.7, 0.5, 0.4, 1.0], [0.5, 0.4, 0.3, 1.0]][(x / 3 % 2) as usize]));
                    }
                }
                surf.write_region(bounds, &data);
                Ok(())
            })
            .unwrap();
    }
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[50, 30], [350, 30]]}]}})).unwrap();
    app
}

/// The colours of the whole layer after Stroke Path with `tool`, a 20 px hard tip and a blue foreground.
fn stroked(name: &str, tool: Tool, pressure: bool) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    let mut app = app(tool != Tool::PatternStamp);
    let pixels = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        (0..60).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect::<Vec<_>>()
    };
    let before = pixels(&app);
    app.ui.tool = tool;
    sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 1.0}})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    crate::canvas_tool_menu::pen_dialogs::stroke(&mut app, json!({"name": "work", "tool": name, "simulatePressure": pressure})).unwrap();
    (before, pixels(&app))
}

/// How much the 20 columns from `x` changed, and how many of their rows did.
fn change((before, after): &(Vec<[f32; 4]>, Vec<[f32; 4]>), x: usize) -> (f32, usize) {
    let row = |y: usize| -> f32 { (x..x + 20).map(|x| before[y * 400 + x].iter().zip(after[y * 400 + x]).map(|(b, a)| (b - a).abs()).sum::<f32>()).sum() };
    let rows: Vec<f32> = (0..60).map(row).collect();
    (rows.iter().sum(), rows.iter().filter(|r| **r > 0.0).count())
}

#[test]
fn the_effect_fades_to_both_ends_at_the_full_size_of_the_tip() {
    for (name, tool) in FADING {
        let (off, on) = (stroked(name, tool, false), stroked(name, tool, true));
        let middle = change(&on, 190);
        // Without pressure these strokes end about 25 px early (#29314), so the ends are compared with the middle.
        for x in [60, 320] {
            let end = change(&on, x);
            assert!(end.0 > 0.0 && end.0 < middle.0 * 0.8, "{name} at {x}: {end:?}, in the middle {middle:?}");
            assert!(end.1 + 2 >= middle.1, "{name} at {x} is as wide: {end:?}, in the middle {middle:?}");
        }
        assert!(middle.0 > change(&off, 190).0 * 0.5, "{name}: the middle has nearly the full effect");
    }
}

#[test]
fn the_pattern_stamp_gets_thinner_and_keeps_its_strength() {
    let (off, on) = (stroked("patternStamp", Tool::PatternStamp, false), stroked("patternStamp", Tool::PatternStamp, true));
    let [start, middle, end] = [70, 190, 310].map(|x| change(&on, x).1);
    assert!(start < middle * 3 / 4 && end < middle * 3 / 4, "{start}, {middle}, {end} rows");
    assert_eq!(middle, change(&off, 190).1);
    for x in [70, 190, 310] {
        assert_eq!(on.1[30 * 400 + x], off.1[30 * 400 + x], "the pattern at {x}");
    }
}

/// The first use of a tool takes the brush of the one before, but not its links to pen pressure.
#[test]
fn a_first_use_has_the_tools_own_links_whatever_was_used_before() {
    let links = |b: &photocraft_engine::BrushSettings| {
        let size = b.shape_dynamics.enabled && b.shape_dynamics.size.control == Control::PenPressure;
        let strength = b.transfer.enabled && b.transfer.flow.control == Control::PenPressure;
        (size, strength)
    };
    for before in [Tool::Brush, Tool::Eraser, Tool::Pencil, Tool::Healing, Tool::CloneStamp, Tool::MixerBrush, Tool::Dodge, Tool::PatternStamp] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.tool = before;
        sync_tool_brush(&mut app);
        for (_, tool) in FADING.into_iter().chain([("", Tool::PatternStamp)]).filter(|(_, tool)| *tool != before) {
            let want = if tool == Tool::PatternStamp { (true, false) } else { (false, true) };
            let (first, _) = brush_for_tool(&app, tool).unwrap();
            assert_eq!(links(&first), want, "{tool:?} after {before:?}");
            assert_eq!(links(&fresh_brush(tool, &first)), want, "Reset Tool: {tool:?}");
        }
        let (first, _) = brush_for_tool(&app, Tool::SpotHealing).unwrap();
        let (size, strength) = links(&first);
        assert!(!strength, "Spot Healing after {before:?} takes no link of Flow");
        assert!(!size || !matches!(before, Tool::Brush | Tool::Healing | Tool::PatternStamp), "nor the size of {before:?}");
    }
}

#[test]
fn a_changed_brush_leaves_the_start_link_of_its_tool_behind() {
    let after = |before: Tool, change: serde_json::Value, tool: Tool| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.tool = before;
        sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({ "brush": change })).unwrap();
        brush_for_tool(&app, tool).unwrap().0
    };
    let healing = after(Tool::Dodge, json!({"transfer": {"opacity": {"jitter": 0.5}}}), Tool::SpotHealing);
    assert_eq!((healing.transfer.opacity.jitter, healing.transfer.flow.control), (0.5, Control::Off), "the jitter goes along");
    assert!(healing.transfer.enabled);
    let healing = after(Tool::Dodge, json!({"transfer": {"flow": {"jitter": 0.4}}}), Tool::SpotHealing);
    assert_eq!((healing.transfer.flow.jitter, healing.transfer.flow.control), (0.4, Control::Off), "also that of Flow");
    let healing = after(Tool::PatternStamp, json!({"shapeDynamics": {"angle": {"jitter": 0.3}}}), Tool::SpotHealing);
    assert_eq!((healing.shape_dynamics.angle.jitter, healing.shape_dynamics.size.control), (0.3, Control::Off), "and of the angle");
    // A curve that did nothing in the other brush would take all effect away here.
    let nothing = json!({"control": "off", "curve": [[0, 0], [1, 0]]});
    let blur = after(Tool::Brush, json!({"transfer": {"enabled": true, "flow": nothing}}), Tool::Blur);
    assert_eq!((blur.transfer.flow.control, blur.transfer.flow.curve), (Control::PenPressure, fresh_brush(Tool::Blur, &blur).transfer.flow.curve));
    let stamp = after(Tool::CloneStamp, json!({"shapeDynamics": {"enabled": true, "size": nothing}}), Tool::PatternStamp);
    let size = &stamp.shape_dynamics.size;
    assert_eq!((size.control, &size.curve), (Control::PenPressure, &fresh_brush(Tool::PatternStamp, &stamp).shape_dynamics.size.curve));
    // Nor may a full minimum diameter of the other brush keep the link from narrowing the tip.
    let stamp = after(Tool::CloneStamp, json!({"shapeDynamics": {"enabled": true, "size": {"control": "off", "minimum": 1.0}}}), Tool::PatternStamp);
    assert_eq!((stamp.shape_dynamics.size.control, stamp.shape_dynamics.size.minimum), (Control::PenPressure, 0.0));
    let mixer = after(Tool::Brush, json!({"pressureSize": true}), Tool::MixerBrush);
    assert!(!mixer.pressure_size, "the Mixer Brush starts at its full size");
}

#[test]
fn a_brush_the_user_set_up_keeps_its_settings() {
    let mut app = app(true);
    app.ui.tool = Tool::Dodge;
    sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"transfer": {"enabled": false}}})).unwrap();
    app.ui.tool = Tool::Brush;
    sync_tool_brush(&mut app);
    assert!(!brush_for_tool(&app, Tool::Dodge).unwrap().0.transfer.enabled);
}
