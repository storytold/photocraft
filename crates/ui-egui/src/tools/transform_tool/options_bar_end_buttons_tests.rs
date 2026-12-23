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
        for (width, accept) in [(2400.0, false), (2400.0, true), (1000.0, false), (1000.0, true)] {
            let app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 24, 24));
            let layer = app.session.active().unwrap().active_layer.unwrap();
            let before = frame_of(&app, layer).unwrap();
            let mut h = harness(app, egui::vec2(width, 750.0));
            h.run_steps(4);
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
            h.run_steps(4);
            move_box(h.state_mut(), 8.0, 0.0);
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
            let expected = if accept { before.translate(8, 0) } else { before };
            assert_eq!(frame_of(h.state(), layer), Some(expected), "{command} at {width}");
        }
    }
}
