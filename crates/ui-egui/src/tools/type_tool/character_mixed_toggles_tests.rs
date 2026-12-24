//! #25367: any selected layer turns on the three character toggle marks.

use super::super::options_bar::options_bar_mixed_alignment_tests::{character, fixture, select};
use super::{CharacterMenuCommand as C, Shown};
use crate::app::framework::BuildApp;
use photocraft_doc::text::CharStyle;

#[test]
fn mixed_toggles_clear_every_layer_then_set_every_layer_in_one_step() {
    for reverse in [false, true] {
        for (command, on) in
            [(C::FauxBold, (|s: &CharStyle| s.faux_bold) as fn(&CharStyle) -> bool), (C::FauxItalic, |s| s.faux_italic), (C::Underline, |s| s.underline)]
        {
            let (mut app, ids) = fixture();
            let order = if reverse { [ids[1], ids[0]] } else { [ids[0], ids[1]] };
            select(&mut app, &order);
            assert!(Shown::of(&app).checked(command));
            let ctx = app.ctx().clone();
            for expected in [false, true] {
                let before = app.session.active().unwrap().history.past_len();
                super::run(&mut app, &ctx, command).unwrap();
                let history = &app.session.active().unwrap().history;
                assert_eq!(history.past_len(), before + 1);
                assert_eq!(history.entries().last().map(String::as_str), Some("Set Character Style"));
                assert!(order.iter().all(|&id| on(&character(&app, id)) == expected));
                assert_eq!(Shown::of(&app).checked(command), expected);
            }
            select(&mut app, &[ids[0]]);
            assert!(!Shown::of(&app).checked(C::Strikethrough));
        }
    }
}

#[test]
fn mounted_character_toggle_clears_mixed_selection() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (mut app, ids) = fixture();
    select(&mut app, &[ids[1], ids[0]]);
    let ctx = app.ctx().clone();
    let before = app.session.active().unwrap().history.past_len();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1300.0, 1000.0))
        .build_app(|ui, app| super::super::panel::character_panel(app, ui, false), app);
    h.run_steps(4);
    h.get_by_label("Faux Bold").click();
    h.run_steps(4);
    assert!(ids[..2].iter().all(|&id| !character(h.state(), id).faux_bold));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before + 1);
}
