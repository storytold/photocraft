//! #30820: Last Filter repeats Median and Emboss with the values their dialog was last confirmed with, also after a script ran
//! them with others.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt as _;

const MEDIAN: &str = "filter.noise.median";
const EMBOSS: &str = "filter.stylize.emboss";
const LAST: &str = "filter.lastFilter";

/// Adds a document with an uneven picture, which is active then.
fn picture(s: &mut Session) {
    s.execute("file.new", json!({"width": 48, "height": 40, "background": "white"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..60i32 {
            let (x, y) = (i * 7 % 44, i * 11 % 36);
            let v = (i % 5) as f32 / 5.0;
            surface.fill_rect(Rect::new(x, y, x + 2 + i % 4, y + 2 + i % 3), &[v, 1.0 - v, 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
}

fn pixels(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    let mut px = vec![0.0; 48 * 40 * surface.channels()];
    surface.read_region_into(doc.bounds(), &mut px);
    px
}

/// The picture after `command` with `params`, run by a script.
fn result(command: &str, params: &Value) -> Vec<f32> {
    let mut s = crate::session();
    picture(&mut s);
    s.execute(command, params.clone()).unwrap();
    pixels(&s)
}

/// OK in the dialog of `command`.
fn confirm(s: &mut Session, command: &str, params: &Value) {
    s.begin_dialog_run(command);
    s.execute(command, params.clone()).unwrap();
    s.end_dialog_run();
}

fn values(command: &str) -> [Value; 2] {
    if command == MEDIAN {
        [json!({"radius": 3}), json!({"radius": 1})]
    } else {
        [json!({"angle": 30, "height": 7, "amount": 250}), json!({"angle": 0, "height": 2, "amount": 100})]
    }
}

#[test]
fn a_scripted_run_does_not_replace_the_dialogs_values() {
    for command in [MEDIAN, EMBOSS] {
        let [dialog, script] = values(command);
        assert!(result(command, &dialog) != result(command, &script), "{command}: the values make a difference");
        let mut s = crate::session();
        picture(&mut s);
        confirm(&mut s, command, &dialog);
        s.execute(command, script.clone()).unwrap();
        picture(&mut s);
        let steps = s.active().unwrap().history.past_len();
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &dialog), "{command}");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{command}");
        // The journal and so a recorded action hold what ran.
        let ran: Vec<&Value> = s.journal.iter().filter(|(id, _)| id == command).map(|(_, p)| p).collect();
        let key = if command == MEDIAN { "radius" } else { "angle" };
        assert_eq!(ran.iter().map(|p| p[key].clone()).collect::<Vec<_>>(), [&dialog, &script, &dialog].map(|p| p[key].clone()), "{command}");
    }
}

#[test]
fn without_a_dialog_run_the_last_run_is_repeated() {
    for command in [MEDIAN, EMBOSS] {
        let [first, second] = values(command);
        let mut s = crate::session();
        picture(&mut s);
        s.execute(command, first).unwrap();
        s.execute(command, second.clone()).unwrap();
        picture(&mut s);
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &second), "{command}");
    }
}

/// The newest filter is the one repeated, and the others repeat their last run whoever ran it.
#[test]
fn other_filters_repeat_as_before() {
    let mut s = crate::session();
    picture(&mut s);
    confirm(&mut s, MEDIAN, &json!({"radius": 3}));
    let blur = "filter.blur.gaussianBlur";
    confirm(&mut s, blur, &json!({"radius": 4}));
    s.execute(blur, json!({"radius": 1})).unwrap();
    picture(&mut s);
    s.execute(LAST, json!({})).unwrap();
    assert!(pixels(&s) == result(blur, &json!({"radius": 1})));
}

/// The radius Last Filter would run Median with.
fn repeats(s: &Session) -> Option<i64> {
    let (id, params) = crate::filters::last_filter(s)?;
    assert_eq!(id, MEDIAN);
    params["radius"].as_i64()
}

/// OK in the dialog of Median on a new document, run as a job.
fn confirm_job(s: &mut Session, radius: i64) -> crate::jobs::JobId {
    picture(s);
    s.begin_dialog_run(MEDIAN);
    let started = s.start(MEDIAN, json!({"radius": radius})).unwrap();
    s.end_dialog_run();
    let crate::jobs::Started::Job(job) = started else { panic!("a job") };
    job
}

/// The values count as the job is applied, so a script that runs before the app hears of the job's end finds them. A cancelled
/// job does not count, nor does an earlier OK whose job ends last.
#[test]
fn a_job_counts_as_it_is_applied_and_in_the_order_of_the_dialogs() {
    let mut s = crate::session();
    let job = confirm_job(&mut s, 3);
    s.wait_job(job).unwrap();
    assert_eq!(repeats(&s), Some(3));

    let (earlier, later) = (confirm_job(&mut s, 5), confirm_job(&mut s, 7));
    s.wait_job(later).unwrap();
    s.wait_job(earlier).unwrap();
    assert_eq!(repeats(&s), Some(7));

    let cancelled = confirm_job(&mut s, 9);
    s.cancel_job(cancelled);
    assert_eq!(repeats(&s), Some(7));
}

/// A refused OK leaves no mark on a later scripted run.
#[test]
fn a_run_after_a_refused_dialog_is_no_confirmation() {
    let mut s = crate::session();
    picture(&mut s);
    confirm(&mut s, MEDIAN, &json!({"radius": 3}));
    s.begin_dialog_run(MEDIAN);
    s.execute(MEDIAN, json!("no object")).unwrap_err();
    s.end_dialog_run();
    s.execute(MEDIAN, json!({"radius": 1})).unwrap();
    assert_eq!(repeats(&s), Some(3));
}

/// Record Again runs the edited filter as part of its own command, and its OK counts like any other.
#[test]
fn record_again_counts_as_a_dialog() {
    let mut s = crate::session();
    picture(&mut s);
    s.execute("actions.record", json!({"name": "Median"})).unwrap();
    s.execute(MEDIAN, json!({"radius": 2})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    confirm(&mut s, MEDIAN, &json!({"radius": 3}));
    let revision = s.actions().list.revision();
    s.begin_dialog_run(MEDIAN);
    s.execute("actions.recordAgain", json!({"action": 0, "step": 0, "revision": revision, "params": {"radius": 7}})).unwrap();
    s.end_dialog_run();
    assert_eq!(repeats(&s), Some(7));
}

/// An uneven picture converted to Multichannel: three inks, all of them the target.
fn inks() -> Session {
    let mut s = crate::session();
    picture(&mut s);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "the conversion targets every ink");
    s
}

/// OK in the dialog of Median with every ink of a Multichannel document targeted.
fn confirm_on_inks(s: &mut Session, radius: i64) -> crate::Result<Value> {
    s.begin_dialog_run(MEDIAN);
    let result = s.execute(MEDIAN, json!({"radius": radius}));
    s.end_dialog_run();
    result
}

/// What the plates were given to share one history step is no setting of the dialog: Last Filter adds a step of its own each time.
#[test]
fn the_plates_key_is_not_a_value_of_the_dialog() {
    let mut s = inks();
    confirm_on_inks(&mut s, 3).unwrap();
    let (_, params) = crate::filters::last_filter(&s).unwrap();
    assert_eq!(params["radius"], 3);
    assert!(params.get("coalesce").is_none() && params.get("target").is_none(), "{params}");
    let steps = s.active().unwrap().history.past_len();
    s.execute(LAST, json!({})).unwrap();
    s.execute(LAST, json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 2);
}

/// A plate that is refused after the first one ran rolls the whole run back, and the OK with it.
#[test]
fn an_all_inks_run_that_rolls_back_is_no_confirmation() {
    let mut s = inks();
    confirm_on_inks(&mut s, 3).unwrap();
    s.authorize = Some(|_, params| match params["target"]["channel"].as_u64() {
        Some(1) => Err(crate::EngineError::Other("refused".into())),
        _ => Ok(()),
    });
    confirm_on_inks(&mut s, 7).unwrap_err();
    s.authorize = None;
    assert_eq!(repeats(&s), Some(3));
    // A later run that does succeed counts as usual.
    confirm_on_inks(&mut s, 5).unwrap();
    assert_eq!(repeats(&s), Some(5));
}

/// The jobs of two documents that end in one poll: whatever runs after the poll, a script of a finished save say, finds the values
/// of the OK whose job was applied in it, although another job's event comes first.
#[test]
fn a_poll_that_applies_two_jobs_already_holds_the_confirmed_values() {
    let mut s = crate::session();
    let first = confirm_job(&mut s, 3);
    s.wait_job(first).unwrap();
    picture(&mut s);
    let crate::jobs::Started::Job(other) = s.start(MEDIAN, json!({"radius": 5})).unwrap() else { panic!("a job") };
    let confirmed = confirm_job(&mut s, 7);
    // Both jobs have ended by the time the first poll looks.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut events = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while events.len() < 2 {
        assert!(std::time::Instant::now() < deadline, "the jobs end");
        events.extend(s.poll_jobs());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let position = |id| events.iter().position(|e| e.id == id).unwrap();
    assert!(position(other) < position(confirmed), "the other document's job is reported first");
    assert_eq!(repeats(&s), Some(7));
    // What a script run after the poll does.
    s.execute(LAST, json!({})).unwrap();
    let ran = s.journal.iter().rev().find(|(id, _)| id == MEDIAN).map(|(_, p)| p["radius"].clone());
    assert_eq!(ran, Some(json!(7)));
}
