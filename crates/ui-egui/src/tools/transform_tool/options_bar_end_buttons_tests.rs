//! #27068: on a wide window the options bar's Cancel and Commit sat at the far right, away from the transform
//! settings. They follow the last setting, and stay in view and work on a narrow window, in Free Transform and in Warp.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

use super::*;

#[test]
fn cancel_and_commit_follow_the_last_setting_and_work_at_any_width() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let phases = [
        ("edit.freeTransform", "Switch between free transform and warp modes", "Cancel transform", "Commit transform"),
        ("edit.transform.warp", "Reset warp", "Cancel warp", "Commit warp"),
    ];
    for (command, last, cancel, commit) in phases {
        for width in [2400.0, 1000.0] {
            let app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 24, 24));
            let mut h = harness(app, egui::vec2(width, 750.0));
            h.run_steps(4);
            let ctx = h.ctx.clone();
            // Each button once on a fresh window and once after the other.
            for accept in [width > 2000.0, width < 2000.0] {
                let before = h.state().session.active().unwrap().history.past_len();
                crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
                h.run_steps(4);
                if command == "edit.freeTransform" {
                    move_box(h.state_mut(), 8.0, 0.0);
                } else {
                    let bent = Warp::preset(WarpStyle::Arc, 50.0, rect_of(open(h.state())));
                    set_warp(h.state_mut(), bent);
                }
                h.run_steps(4);

                let cancel = h.get_by_role_and_label(Role::Button, cancel);
                let commit = h.get_by_role_and_label(Role::Button, commit);
                let (cancel_at, commit_at) = (cancel.rect(), commit.rect());
                assert!(cancel_at.left() > 0.0 && cancel_at.right() <= commit_at.left() && commit_at.right() <= width, "{command} at {width}");
                if width > 2000.0 {
                    let gap = cancel_at.left() - h.get_by_role_and_label(Role::Button, last).rect().right();
                    assert!(gap >= 0.0 && gap < cancel_at.width(), "{command}: Cancel is {gap} pt past the last setting");
                }
                if accept {
                    commit.click()
                } else {
                    cancel.click()
                }
                h.run_steps(4);
                assert!(h.state().ui.transform.is_none(), "{command} at {width}: the button ends the transform");
                let steps = h.state().session.active().unwrap().history.past_len() - before;
                assert_eq!(steps, usize::from(accept), "{command} at {width}: only Commit changes the layer");
            }
        }
    }
}
