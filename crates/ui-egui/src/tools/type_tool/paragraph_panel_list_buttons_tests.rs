//! The Paragraph panel's Bulleted list and Numbered list buttons (#26175), clicked in the panel: what they show pressed
//! for one layer, several layers and an edit's selection, and what a click does to the targeted paragraphs, as measured
//! in the reference application.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::text::{ListMarker, ListStyle};
use serde_json::json;

use super::vertical_align_buttons_tests::{lit, new_app};
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

const BULLETED: &str = "Bulleted list";
const NUMBERED: &str = "Numbered list";

/// A three-paragraph type layer, on top of the layers made before it.
fn layer(app: &mut PhotocraftApp) -> LayerId {
    let made = app.run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn select(app: &mut PhotocraftApp, layers: &[LayerId]) {
    for (index, layer) in layers.iter().enumerate() {
        let mode = if index == 0 { "replace" } else { "add" };
        app.run("layer.select", json!({"layer": layer.0, "mode": mode})).unwrap();
    }
}

/// `list` ("bullet", "numbered", "none") on the paragraphs of `layer` that `range` touches (all without one).
fn set_list(app: &mut PhotocraftApp, layer: LayerId, range: Option<[usize; 2]>, list: &str) {
    let mut p = json!({"layer": layer.0, "list": list});
    if let Some(range) = range {
        p["range"] = json!(range);
    }
    app.run("type.setStyle", p).unwrap();
}

/// The kind of list of each paragraph of `layer`: 'b' bulleted, 'n' numbered, '-' none. One paragraph run may cover
/// several paragraphs: each paragraph takes the run it starts in.
fn lists(app: &PhotocraftApp, layer: LayerId) -> String {
    let t = super::text_layer(&app.session.active().unwrap().doc, layer).expect("a type layer");
    let runs = t.paragraph_runs();
    photocraft_text::layout::split_paragraphs(&t.text)
        .into_iter()
        .map(|p| {
            let mut end = 0;
            // The empty paragraph after a trailing line break takes the last run, which may have no bytes.
            let run = runs
                .iter()
                .find(|r| {
                    end += r.len;
                    p.start < end
                })
                .or(runs.last());
            match run.and_then(|r| r.style.list.as_ref()).map(|l: &ListStyle| &l.marker) {
                Some(ListMarker::Bullet { .. }) => 'b',
                Some(ListMarker::Numbered { .. }) => 'n',
                None => '-',
            }
        })
        .collect()
}

fn panel(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 600.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    h
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn pressed(h: &Harness<'static, Box<PhotocraftApp>>) -> [bool; 2] {
    [lit(h, BULLETED), lit(h, NUMBERED)]
}

fn undo_steps(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn the_buttons_set_switch_and_end_the_list_of_every_paragraph_in_one_step_each() {
    let mut app = new_app(Tool::Move);
    let id = layer(&mut app);
    let mut h = panel(app);
    assert_eq!(pressed(&h), [false, false]);

    let before = undo_steps(&h);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bbb");
    assert_eq!(pressed(&h), [true, false]);
    assert_eq!(undo_steps(&h), before + 1, "one history step per click");

    // The two are exclusive: Numbered replaces the bullets.
    click(&mut h, NUMBERED);
    assert_eq!(lists(h.state(), id), "nnn");
    assert_eq!(pressed(&h), [false, true]);

    // The pressed button ends the list.
    click(&mut h, NUMBERED);
    assert_eq!(lists(h.state(), id), "---");
    assert_eq!(pressed(&h), [false, false]);
    assert_eq!(undo_steps(&h), before + 3);
}

#[test]
fn a_layer_with_some_listed_paragraphs_shows_nothing_pressed_and_a_click_lists_them_all() {
    let mut app = new_app(Tool::Move);
    let id = layer(&mut app);
    // The first paragraph is listed: a first-paragraph rule would show Bulleted pressed.
    set_list(&mut app, id, Some([0, 1]), "bullet");
    assert_eq!(lists(&app, id), "b--");
    let mut h = panel(app);
    assert_eq!(pressed(&h), [false, false]);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bbb");
}

#[test]
fn several_layers_show_the_bottom_layer_and_the_pressed_button_ends_every_list() {
    let mut app = new_app(Tool::Move);
    let bottom = layer(&mut app);
    let top = layer(&mut app);
    set_list(&mut app, bottom, None, "bullet");
    select(&mut app, &[top, bottom]);
    let mut h = panel(app);
    assert_eq!(pressed(&h), [true, false], "the bulleted bottom layer shows");
    click(&mut h, BULLETED);
    assert_eq!([lists(h.state(), bottom), lists(h.state(), top)], ["---", "---"]);

    // The other way round, a listed top layer over an unlisted bottom layer, shows nothing pressed.
    let app = h.state_mut();
    set_list(app, top, None, "numbered");
    select(app, &[bottom, top]);
    h.run_steps(2);
    assert_eq!(pressed(&h), [false, false]);
    click(&mut h, NUMBERED);
    assert_eq!([lists(h.state(), bottom), lists(h.state(), top)], ["nnn", "nnn"]);
}

#[test]
fn while_editing_the_buttons_follow_and_change_only_the_paragraphs_the_selection_touches() {
    let mut app = new_app(Tool::Type);
    let id = layer(&mut app);
    set_list(&mut app, id, Some([0, 1]), "bullet");
    let edit = |caret, anchor| crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "list-buttons".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    };
    // A caret in the listed first paragraph.
    app.ui.text_edit = Some(edit(1, 1));
    let mut h = panel(app);
    assert_eq!(pressed(&h), [true, false]);

    // From the listed first paragraph into the unlisted second one.
    h.state_mut().ui.text_edit = Some(edit(5, 1));
    h.run_steps(2);
    assert_eq!(pressed(&h), [false, false]);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bb-", "the third paragraph is not in the selection");
}

#[test]
fn a_bare_caret_changes_only_its_own_paragraph() {
    let mut app = new_app(Tool::Type);
    let id = layer(&mut app);
    set_list(&mut app, id, None, "bullet");
    // A caret in the second paragraph, "Two".
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 5,
        anchor: 5,
        session: "list-caret".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let mut h = panel(app);
    assert_eq!(pressed(&h), [true, false]);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "b-b");
    assert_eq!(pressed(&h), [false, false]);
    click(&mut h, NUMBERED);
    assert_eq!(lists(h.state(), id), "bnb");
    // Reset Paragraph keeps to the caret's paragraph too (#31471).
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.resetParagraph", json!({})).unwrap();
    assert_eq!(lists(h.state(), id), "b-b");
    // And to a selection's: from the first into the second, which is listed again first.
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bbb");
    h.state_mut().ui.text_edit.as_mut().unwrap().anchor = 1;
    crate::menus::invoke(h.state_mut(), &ctx, "type.resetParagraph", json!({})).unwrap();
    assert_eq!(lists(h.state(), id), "--b");
}

#[test]
fn a_layer_ending_in_a_line_break_toggles_its_list_on_and_off() {
    let mut app = new_app(Tool::Move);
    let made = app
        .run(
            "type.create",
            json!({"text": "One
Two
", "x": 300, "y": 80}),
        )
        .unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    let mut h = panel(app);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bbb", "the empty last paragraph is listed too");
    assert_eq!(pressed(&h), [true, false]);
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "---");
}

#[test]
fn selecting_the_whole_text_counts_the_empty_last_paragraph() {
    let mut app = new_app(Tool::Type);
    let made = app.run("type.create", json!({"text": "One\n", "x": 300, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    set_list(&mut app, id, Some([0, 1]), "bullet");
    assert_eq!(lists(&app, id), "b-", "only the first paragraph is listed");
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 4,
        anchor: 0,
        session: "list-whole".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let mut h = panel(app);
    assert_eq!(pressed(&h), [false, false], "the whole text mixes a listed and an unlisted paragraph");
    click(&mut h, BULLETED);
    assert_eq!(lists(h.state(), id), "bb");
}

/// #31469: the heading over the two list buttons reads "Bullets and Numbering", as in the reference application.
#[test]
fn the_heading_over_the_list_buttons_reads_bullets_and_numbering() {
    let h = panel(new_app(Tool::Move));
    assert!(h.query_by_label("Bullets and Numbering").is_some(), "the Paragraph panel has a Bullets and Numbering heading");
    assert!(h.query_by_label("Lists").is_none(), "the old Lists heading is gone");
}
