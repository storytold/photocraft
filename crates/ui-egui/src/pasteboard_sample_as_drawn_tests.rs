//! #27102: a sample around the page takes the colour drawn there, on a dot of the canvas pattern, in the page's shadow
//! and on its border line, with the Color Picker open and with the Eyedropper tool, for a press and for a drag.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::color_picker_ui;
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

fn prefer(app: &mut PhotocraftApp, preferences: Value) {
    app.run("prefs.set", json!({"values": preferences})).unwrap();
    testing::shown(app);
}

/// A white page in a theme with a canvas pattern, with no border line, shadow or dots drawn yet.
fn app(with: With) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.session.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    testing::window(&mut app, egui::vec2(1200.0, 800.0));
    prefer(
        &mut app,
        json!({"interface.appearanceMode": "dark", "interface.darkTheme": "studio", "interface.canvasBorder": "none", "interface.showCanvasDots": false}),
    );
    if with == With::Picker {
        let reply = testing::control(&mut app, "ui.dialog.open", json!({"kind": "colorPicker", "target": "foreground"}));
        assert_eq!(reply["ok"], true, "{reply}");
    }
    testing::frame(&mut app);
    testing::clear_of_dialogs(&mut app, PLAIN);
    app
}

fn color(app: &PhotocraftApp, with: With) -> String {
    if with == With::Tool {
        let [r, g, b, _] = app.session.tools.foreground.map(|v| (v * 255.0).round() as u8);
        return format!("#{r:02x}{g:02x}{b:02x}");
    }
    let picker = app.framework.dialogs.stack().top().expect("the Color Picker is open");
    let [r, g, b] = color_picker_ui::testing::current(app, picker).expect("its colour").color.to_rgb_array().map(|v| (v * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The colour a click at `at` takes, after a click on the white page: none of the places tried is white, so a
/// click that takes nothing shows.
fn sample(app: &mut PhotocraftApp, with: With, at: [f64; 2]) -> String {
    testing::click(app, [16.0, 32.0], Modifiers::NONE);
    assert_eq!(color(app, with), "#ffffff", "{with:?}: the white page");
    testing::click(app, at, Modifiers::NONE);
    let taken = color(app, with);
    assert_ne!(taken, "#ffffff", "{with:?}: the click at {at:?} takes a colour");
    taken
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

fn samples_take_what_is_drawn(with: With) {
    let mut app = app(with);
    let on_dot = dot(&app);
    let fill = sample(&mut app, with, PLAIN);
    for at in [SHADOW, LINE, on_dot] {
        assert_eq!(sample(&mut app, with, at), fill, "{with:?}: nothing is drawn over the fill at {at:?}");
    }

    prefer(&mut app, json!({"interface.canvasBorder": "line"}));
    let line = sample(&mut app, with, LINE);
    assert_ne!(line, fill, "{with:?}: the line has a colour of its own");
    testing::press(&mut app, [16.0, 32.0], Modifiers::NONE);
    assert_eq!(color(&app, with), "#ffffff", "{with:?}: the drag starts on the white page");
    testing::move_to(&mut app, LINE, Modifiers::NONE);
    assert_eq!(color(&app, with), line, "{with:?}: the drag samples as the click does");
    testing::release(&mut app, LINE, Modifiers::NONE);

    prefer(&mut app, json!({"interface.canvasBorder": "dropShadow"}));
    let shadow = sample(&mut app, with, SHADOW);
    assert!(light(&shadow) < light(&fill), "{with:?}: {shadow} in the shadow, {fill} on the plain area");

    prefer(&mut app, json!({"interface.canvasBorder": "none", "interface.showCanvasDots": true}));
    assert_ne!(sample(&mut app, with, on_dot), fill, "{with:?}: the dot with the pattern on");
    prefer(&mut app, json!({"interface.canvasColor": "custom", "interface.canvasCustomColor": "#526474"}));
    assert_eq!(sample(&mut app, with, on_dot), "#526474", "{with:?}: a custom colour has no dots");
}

#[test]
fn the_color_picker_takes_the_colour_drawn_around_the_page() {
    samples_take_what_is_drawn(With::Picker);
}

#[test]
fn the_eyedropper_takes_the_colour_drawn_around_the_page() {
    samples_take_what_is_drawn(With::Tool);
}
