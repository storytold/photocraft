//! #25906: recovery autosave needs background saving. Turning Save in Background off stores recovery as off and keeps
//! its interval; turning it on again leaves recovery off.

use super::SavedPrefsExt;
use crate::Session;
use serde_json::{Value, json};

fn set(s: &mut Session, values: Value) {
    s.execute("prefs.set", json!({"values": values})).unwrap();
}

/// (background saving, recovery) as the session keeps them.
fn flags(s: &Session) -> (bool, bool) {
    let files = &s.prefs().file_handling;
    (files.save_in_background, files.autosave)
}

#[test]
fn background_saving_off_turns_recovery_off_and_keeps_its_interval() {
    let mut s = crate::session();
    set(&mut s, json!({"fileHandling.autosaveMinutes": 30, "fileHandling.saveInBackground": false}));
    assert_eq!(flags(&s), (false, false));
    let reply = s.execute("prefs.set", json!({"path": "fileHandling.autosave", "value": true})).unwrap();
    assert_eq!(flags(&s), (false, false), "recovery stays off while background saving is off");
    assert_eq!(reply["fileHandling.autosave"], false, "the reply says what was kept");
    set(&mut s, json!({"fileHandling.saveInBackground": true}));
    assert_eq!(flags(&s), (true, false), "background saving does not turn recovery on again");
    assert_eq!(s.prefs().file_handling.autosave_minutes, 30);
}

#[test]
fn both_can_be_turned_on_in_one_request() {
    let mut s = crate::session();
    set(&mut s, json!({"fileHandling.saveInBackground": false}));
    // The recovery key sorts first, so it is staged while background saving is still off.
    set(&mut s, json!({"fileHandling.autosave": true, "fileHandling.saveInBackground": true}));
    assert_eq!(flags(&s), (true, true));
}

#[test]
fn a_loaded_file_and_a_reset_follow_the_rule() {
    let mut s = crate::session();
    s.load_prefs_json(r#"{"fileHandling":{"saveInBackground":false,"autosave":true}}"#).unwrap();
    assert_eq!(flags(&s), (false, false), "an older file could hold recovery on without background saving");
    s.execute("prefs.reset", json!({"path": "fileHandling.autosave"})).unwrap();
    assert_eq!(flags(&s), (false, false), "resetting recovery alone does not turn it on");
}
