//! #26058: Image › Adjustments › Replace Color uses the reference application's layout. The three sample buttons,
//! Localized Color Clusters under them and the Color swatch to their right form the top block; Fuzziness follows;
//! Hue, Saturation and Lightness, with the Result swatch to their right, form the bottom block; OK, Cancel and
//! Preview stand in a column to the right of the rows. Neither swatch shows a hexadecimal text, and while the dialog
//! is open the toolbar and the options bar show the Eyedropper; after OK or Cancel the tool chosen before is back.
//!
//! The dialog is opened as its menu item opens it and read through its own drawn rows.

use craft::ui::dialog::DialogId;
use egui::Rect;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const REPLACE_COLOR: &str = "image.adjustments.replaceColor";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 16 × 16 red document, the Brush chosen, and Replace Color open over it as its menu item opens it.
fn dialog() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 16, "height": 16, "background": "#ff0000"})).expect("a document");
    app.run("tools.setColors", json!({"foreground": "#3366cc"})).expect("the foreground");
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, REPLACE_COLOR, json!({})).expect("the command opens its dialog");
    let id = app.framework.dialogs.stack().top().expect("the dialog is open");
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

/// Every node the dialog draws, as `role "label" = value @ rect`, for a failure message.
fn tree(h: &H) -> String {
    h.query_all(By::new().predicate(|_| true))
        .map(|n| {
            let node = n.accesskit_node();
            format!("{:?} {:?} = {:?} @ {:?}", node.role(), node.label().unwrap_or_default(), node.value().unwrap_or_default(), node.bounding_box())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rectangle of the one control named `label`, whatever its role.
fn named(h: &H, label: &str) -> Rect {
    let mut found = h.query_all(By::new().label(label));
    let Some(node) = found.next() else { panic!("nothing named {label:?}:\n{}", tree(h)) };
    node.rect()
}

/// The rectangle of the one control with `role` named `label`.
fn rect(h: &H, role: Role, label: &str) -> Rect {
    let mut found = h.query_all(By::new().role(role).label(label));
    let Some(node) = found.next() else { panic!("no {role:?} named {label:?}:\n{}", tree(h)) };
    node.rect()
}

fn spin(h: &H, label: &str) -> Rect {
    rect(h, Role::SpinButton, label)
}

fn button(h: &H, label: &str) -> Rect {
    rect(h, Role::Button, label)
}

/// Sample buttons, Localized Color Clusters and the Color swatch on top; Fuzziness; Hue, Saturation and Lightness
/// with the Result swatch to their right; OK, Cancel and Preview in a column to the right of every row.
#[test]
fn the_rows_stand_in_the_reference_order_and_grouping() {
    let (h, _) = dialog();
    let droppers: Vec<Rect> = ["Pick Color From Image", "Add to Sample", "Subtract from Sample"].into_iter().map(|label| named(&h, label)).collect();
    let localized = rect(&h, Role::CheckBox, "Localized Color Clusters");
    let color = rect(&h, Role::ColorWell, "Color");
    let fuzziness = spin(&h, "Fuzziness");
    let [hue, saturation, lightness] = ["Hue", "Saturation", "Lightness"].map(|label| spin(&h, label));
    let result = rect(&h, Role::ColorWell, "Result");
    let tree = tree(&h);

    for pair in droppers.windows(2) {
        assert!(pair[1].left() > pair[0].left() && (pair[1].center().y - pair[0].center().y).abs() < 4.0, "the sample buttons share a row:\n{tree}");
    }
    let sample_row = droppers.iter().fold(Rect::NOTHING, |all, r| all.union(*r));
    assert!(sample_row.bottom() <= localized.top(), "Localized Color Clusters stands under the sample buttons:\n{tree}");
    assert!(color.left() > sample_row.right() && color.left() > localized.left(), "the Color swatch stands to the right of the top block:\n{tree}");
    assert!(color.bottom() <= fuzziness.top() + 1.0, "the Color swatch is in the top block:\n{tree}");
    assert!(localized.bottom() <= fuzziness.top(), "Fuzziness follows the top block:\n{tree}");
    assert!(
        fuzziness.bottom() <= hue.top() && hue.bottom() <= saturation.top() && saturation.bottom() <= lightness.top(),
        "Hue, Saturation, Lightness follow:\n{tree}"
    );
    assert!(result.left() > hue.right().max(saturation.right()).max(lightness.right()), "the Result swatch stands to the right of the sliders:\n{tree}");
    assert!(result.bottom() > hue.top() && result.top() < lightness.bottom(), "the Result swatch stands beside the sliders:\n{tree}");

    let [ok, cancel] = ["OK", "Cancel"].map(|label| button(&h, label));
    let preview = rect(&h, Role::CheckBox, "Preview");
    let rows = [localized, color, fuzziness, hue, saturation, lightness, result].into_iter().fold(sample_row, Rect::union);
    for (name, r) in [("OK", ok), ("Cancel", cancel), ("Preview", preview)] {
        assert!(r.left() >= rows.right(), "{name} stands in a column to the right of the rows:\n{tree}");
    }
    assert!(ok.bottom() <= cancel.top() && cancel.bottom() <= preview.top(), "OK, Cancel, then Preview from the top:\n{tree}");
}

/// #6281: the Selection / Image thumbnail stands between Fuzziness and the Hue row, its two views side by side under
/// it, Selection first.
#[test]
fn the_thumbnail_stands_between_the_selection_settings_and_the_replacement() {
    let (h, _) = dialog();
    let tree = tree(&h);
    let fuzziness = spin(&h, "Fuzziness");
    let hue = spin(&h, "Hue");
    let thumbnail = named(&h, "Thumbnail");
    let [selection, image] = ["Selection", "Image"].map(|label| rect(&h, Role::RadioButton, label));
    assert!(fuzziness.bottom() <= thumbnail.top() && thumbnail.bottom() <= selection.top(), "the thumbnail follows Fuzziness:\n{tree}");
    assert!(selection.bottom() <= hue.top(), "the views stand above Hue:\n{tree}");
    assert!(selection.right() <= image.left() && (selection.center().y - image.center().y).abs() < 4.0, "Selection, then Image, in a row:\n{tree}");
}

/// The swatches show colours only: no hexadecimal text stands next to Color or Result. (A swatch's accessible value
/// still names its colour for screen readers; that is not drawn text.)
#[test]
fn no_hex_text_is_shown() {
    let (h, _) = dialog();
    let hex = |text: &str| {
        let digits = text.trim().trim_start_matches('#');
        digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit())
    };
    let shown: Vec<String> = h
        .query_all(By::new().role(Role::Label))
        .flat_map(|n| {
            let node = n.accesskit_node();
            [node.label().unwrap_or_default().to_string(), node.value().unwrap_or_default().to_string()]
        })
        .filter(|text| hex(text))
        .collect();
    assert!(shown.is_empty(), "hex texts shown: {shown:?}\n{}", tree(&h));
}

/// While the dialog is open the toolbar and the options bar show the Eyedropper; the chosen Brush stays selected and
/// shows again after Cancel, and after OK.
#[test]
fn the_eyedropper_shows_while_open_and_the_brush_after() {
    for answer in ["Cancel", "OK"] {
        let (mut h, id) = dialog();
        assert_eq!(crate::dialogs::canvas_input::shown_tool(h.state()), Tool::Eyedropper, "the Eyedropper shows while the dialog is open");
        let ctx = h.ctx.clone();
        let done = if answer == "OK" { crate::dialogs::confirm(h.state_mut(), &ctx, id) } else { crate::dialogs::cancel(h.state_mut(), &ctx, id) };
        done.unwrap_or_else(|e| panic!("{answer}: {e}"));
        h.run_steps(3);
        assert!(h.state().framework.dialogs.stack().top().is_none(), "{answer} closes the dialog");
        assert_eq!(crate::dialogs::canvas_input::shown_tool(h.state()), Tool::Brush, "after {answer} the Brush shows again");
        assert_eq!(crate::tool_memory::selected(h.state()), Tool::Brush, "the Brush stays the selected tool");
    }
}

/// Tab moves the keyboard focus through the controls in reading order: the sample buttons, Localized Color Clusters,
/// Color, Fuzziness, then Hue, Saturation, Lightness and Result.
#[test]
fn tab_reaches_every_control_in_reading_order() {
    let (mut h, _) = dialog();
    let want = [
        "Pick Color From Image",
        "Add to Sample",
        "Subtract from Sample",
        "Localized Color Clusters",
        "Color",
        "Fuzziness",
        "Hue",
        "Saturation",
        "Lightness",
        "Result",
    ];
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..60 {
        h.key_press(egui::Key::Tab);
        h.run_steps(1);
        if let Some(label) = h.query_all(By::new().predicate(|n| n.is_focused())).find_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
            && want.contains(&label.as_str())
            && seen.last() != Some(&label)
            && !seen.contains(&label)
        {
            seen.push(label);
        }
    }
    // The dialog opens with the focus on a field, and Tab wraps: the order counts from the first control.
    if let Some(first) = seen.iter().position(|label| label == want[0]) {
        seen.rotate_left(first);
    }
    assert_eq!(seen, want, "the focus order:\n{}", tree(&h));
}
