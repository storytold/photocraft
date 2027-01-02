//! Dodge and Burn (and other sequential-dab retouching tools): a stroke cut short by the dab
//! scheduler's budget commits what it painted and reports `truncated: true` and `warnings`
//! instead of plain success (#26103), while strokes within budget stay quiet.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::retouch_cmds::{LiveDab, LiveRetouchExt};

fn mid_grey_session(build_up: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 40, "mode": "rgb", "depth": 8})).unwrap();
    s.edit("fill mid grey", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 80, 40), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.tools.brush.size = 10.0;
    s.tools.brush.hardness = 1.0;
    s.tools.brush.spacing = 0.25;
    s.tools.brush.spacing_enabled = true;
    s.tools.brush.build_up = build_up;
    s.tools.brush.build_up_rate = 20.0;
    s.tools.brush.smoothing.enabled = false;
    s
}

#[test]
fn dodge_airbrush_long_hold_reports_budget_warning() {
    let mut s = mid_grey_session(true);
    // At 20 Hz (50 ms/dab), a 30 s hold segment exceeds MAX_AIRBRUSH_DABS_PER_SEGMENT (512).
    let r = s
        .execute(
            "paint.dodge",
            json!({
                "points": [
                    [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                    [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 30000.0],
                    [55.0, 20.0, 1.0, 0.0, 0.0, 0.0, 30050.0]
                ],
                "exposure": 50
            }),
        )
        .unwrap();
    assert_eq!(r["truncated"], json!(true), "cut-short stroke reports truncated: {r}");
    let warnings = r["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{r}");
    assert!(warnings[0].as_str().is_some_and(|w| w.contains("budget")), "{r}");
    // What was painted before truncation is still committed.
    let px = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(15, 20);
    assert!(px[0] > 0.5, "dodged pixel lightened: {px:?}");
}

#[test]
fn live_dab_commit_preserves_budget_warning() {
    let mut s = mid_grey_session(true);
    let params = json!({
        "points": [
            [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 30000.0],
            [55.0, 20.0, 1.0, 0.0, 0.0, 0.0, 30050.0]
        ],
        "exposure": 50
    });
    let live = LiveDab::begin(&s, "paint.dodge", &params).unwrap();
    s.offer_live_dab(live).unwrap();
    let r = s.execute("paint.dodge", params).unwrap();
    assert_eq!(r["fromLive"], json!(true), "{r}");
    assert_eq!(r["truncated"], json!(true), "live commit preserves truncated: {r}");
    let warnings = r["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{r}");
}

#[test]
fn dodge_and_burn_cut_short_by_step_budget_report_warning() {
    // Dodge with Airbrush: hold uses up the 12-step budget before the move to x=60.
    let mut dodge = mid_grey_session(true);
    let r = super::dab_cmd_with_max_steps(
        &mut dodge,
        &json!({
            "points": [
                [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 500.0],
                [60.0, 20.0, 1.0, 0.0, 0.0, 0.0, 520.0]
            ],
            "exposure": 50
        }),
        "paint.dodge",
        Some(12),
    )
    .unwrap();
    assert_eq!(r["truncated"], json!(true), "dodge cut-short stroke: {r}");
    assert_eq!(r["warnings"].as_array().map(Vec::len), Some(1), "{r}");
    let surf = dodge.active().unwrap().doc.layers[0].surface().unwrap();
    assert!(surf.pixel(15, 20)[0] > 0.5, "hold point was dodged");
    assert_eq!(surf.pixel(60, 20)[0], surf.pixel(75, 5)[0], "dropped move end stayed untouched");

    // Burn: a drag whose dabs exceed the step budget reports truncation and commits what ran.
    let mut burn = mid_grey_session(false);
    let r = super::dab_cmd_with_max_steps(
        &mut burn,
        &json!({
            "points": [[10.0, 20.0, 1.0], [70.0, 20.0, 1.0]],
            "exposure": 50
        }),
        "paint.burn",
        Some(5),
    )
    .unwrap();
    assert_eq!(r["truncated"], json!(true), "burn cut-short stroke: {r}");
    assert_eq!(r["warnings"].as_array().map(Vec::len), Some(1), "{r}");
    let surf = burn.active().unwrap().doc.layers[0].surface().unwrap();
    assert!(surf.pixel(10, 20)[0] < 0.5, "start of burn stroke darkened");
    assert_eq!(surf.pixel(70, 20)[0], surf.pixel(75, 5)[0], "dropped end of burn stroke stayed untouched");
}

#[test]
fn normal_dodge_and_burn_strokes_stay_quiet() {
    for (cmd, build_up) in [("paint.dodge", false), ("paint.dodge", true), ("paint.burn", false)] {
        let mut s = mid_grey_session(build_up);
        let r = s
            .execute(
                cmd,
                json!({
                    "points": [
                        [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                        [15.0, 20.0, 1.0, 0.0, 0.0, 0.0, 150.0],
                        [45.0, 20.0, 1.0, 0.0, 0.0, 0.0, 200.0]
                    ],
                    "exposure": 50
                }),
            )
            .unwrap();
        assert!(r.get("truncated").is_none(), "{cmd} build_up={build_up}: {r}");
        assert!(r.get("warnings").is_none(), "{cmd} build_up={build_up}: {r}");
    }
}
