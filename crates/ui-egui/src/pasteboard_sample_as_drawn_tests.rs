//! #27102: a sample around the page takes the colour drawn there, on a dot of the canvas pattern, in the page's shadow
//! and on its border line, with the Color Picker open and with the Eyedropper tool, for a press and for a drag.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A point of the plain area left of the page, clear of the page's shadow.
const PLAIN: [f64; 2] = [-40.0, 32.0];
/// Just under the page, in its shadow.
const SHADOW: [f64; 2] = [32.0, 65.5];
/// The pixel beside the page, where its border line is drawn.
const LINE: [f64; 2] = [-0.5, 32.0];
/// The canvas pattern: a dot every 22 points, whose brightest pixel is 10.5 points into its tile.
const DOT: [f32; 2] = [22.0, 10.5];

/// What takes the sample.
#[derive(Clone, Copy, Debug, PartialEq)]
enum With {
    Picker,
    Tool,
}

fn app(with: With, preferences: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.session.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app.run("prefs.set", json!({"values": preferences})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    testing::window(&mut app, egui::vec2(1200.0, 800.0));
    if with == With::Picker {
        let reply = testing::control(&mut app, "ui.dialog.open", json!({"kind": "colorPicker", "target": "foreground"}));
        assert_eq!(reply["ok"], true, "{reply}");
    }
    testing::frame(&mut app);
    testing::clear_of_dialogs(&mut app, PLAIN);
    app
}

fn color(app: &mut PhotocraftApp, with: With) -> String {
    if with == With::Tool {
        let [r, g, b, _] = app.session.tools.foreground.map(|v| (v * 255.0).round() as u8);
        return format!("#{r:02x}{g:02x}{b:02x}");
    }
    let report = testing::control(app, "ui.inspect", json!({}));
    let picker = report["result"]["dialogs"].as_array().unwrap().last().expect("the Color Picker is open").clone();
    picker["fields"]["color"].as_str().unwrap().to_owned()
}

/// The colour a click at `at` takes, which a drag that ends there takes too.
fn sample(app: &mut PhotocraftApp, with: With, at: [f64; 2]) -> String {
    testing::click(app, at, Modifiers::NONE);
    let clicked = color(app, with);
    testing::press(app, [16.0, 32.0], Modifiers::NONE);
    assert_eq!(color(app, with), "#ffffff", "{with:?}: the drag starts on the white page");
    testing::move_to(app, at, Modifiers::NONE);
    assert_eq!(color(app, with), clicked, "{with:?}: the drag samples as the click does");
    testing::release(app, at, Modifiers::NONE);
    clicked
}

fn light(color: &str) -> u32 {
    (0..3).map(|i| u32::from_str_radix(&color[1 + 2 * i..3 + 2 * i], 16).unwrap()).sum()
}

/// The document point of the dot of the canvas pattern nearest to `PLAIN`.
fn dot(app: &PhotocraftApp) -> [f64; 2] {
    let near = testing::to_screen(app, PLAIN);
    let on = |v: f32| ((v - DOT[1]) / DOT[0]).round() * DOT[0] + DOT[1];
    let at = testing::view(app).unwrap().to_doc(egui::pos2(on(near.x), on(near.y)));
    [at.x, at.y]
}

#[test]
fn a_sample_in_the_pages_shadow_is_darker_than_the_plain_area() {
    for with in [With::Picker, With::Tool] {
        let mut app = app(with, json!({"interface.canvasBorder": "dropShadow", "interface.showCanvasDots": false}));
        let (shadow, plain) = (sample(&mut app, with, SHADOW), sample(&mut app, with, PLAIN));
        assert!(light(&shadow) < light(&plain), "{with:?}: {shadow} in the shadow, {plain} on the plain area");
    }
}

#[test]
fn a_sample_on_the_border_line_takes_the_line() {
    for with in [With::Picker, With::Tool] {
        let mut app = app(with, json!({"interface.canvasBorder": "line", "interface.showCanvasDots": false}));
        let (line, plain) = (sample(&mut app, with, LINE), sample(&mut app, with, PLAIN));
        assert_ne!(line, plain, "{with:?}: the line has a colour of its own");
    }
}

#[test]
fn a_sample_on_a_dot_of_the_canvas_pattern_takes_the_dot() {
    for with in [With::Picker, With::Tool] {
        let taken = [true, false].map(|dots| {
            // A theme with a pattern.
            let theme = json!({"interface.appearanceMode": "dark", "interface.darkTheme": "studio", "interface.canvasBorder": "none", "interface.showCanvasDots": dots});
            let mut app = app(with, theme);
            let at = dot(&app);
            sample(&mut app, with, at)
        });
        assert_ne!(taken[0], taken[1], "{with:?}: the dot with the pattern on, the fill with it off");
    }
}

#[test]
fn with_no_border_or_with_a_custom_canvas_colour_the_fill_is_taken() {
    for with in [With::Picker, With::Tool] {
        let mut plain = app(with, json!({"interface.canvasBorder": "none", "interface.showCanvasDots": false}));
        let fill = sample(&mut plain, with, PLAIN);
        for at in [SHADOW, LINE] {
            assert_eq!(sample(&mut plain, with, at), fill, "{with:?}: nothing is drawn over the fill at {at:?}");
        }
        let mut custom = app(with, json!({"interface.canvasColor": "custom", "interface.canvasCustomColor": "#526474"}));
        let on_dot = dot(&custom);
        for at in [PLAIN, on_dot] {
            assert_eq!(sample(&mut custom, with, at), "#526474", "{with:?}: a custom colour has no dots");
        }
    }
}
