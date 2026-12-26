//! The automatic "Alpha N" name of new channels (#31187).

use super::*;

/// A document whose alpha channels have these names.
fn session(names: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for name in names {
        s.execute("channel.new", json!({"name": name})).unwrap();
    }
    s
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.to_string()).collect()
}

fn new_name(s: &mut Session, params: Value) -> String {
    s.execute("channel.new", params).unwrap();
    names(s).pop().unwrap()
}

#[test]
fn the_number_is_one_above_the_highest() {
    let huge = format!("Alpha {}", "9".repeat(30));
    for (present, expected) in [
        (&[][..], "Alpha 1"),
        (&["Alpha 1"], "Alpha 2"),
        (&["Alpha 2", "Alpha 3"], "Alpha 4"),
        (&["Alpha 20"], "Alpha 21"),
        (&["Alpha 09"], "Alpha 10"),
        (&["Alpha", "Alpha 9x", "Alpha +9", "alpha 7", "Alpha  9", "Sky"], "Alpha 1"),
        (&[huge.as_str(), "Alpha 2"], "Alpha 3"),
    ] {
        assert_eq!(new_name(&mut session(present), json!({})), expected, "{present:?}");
        assert_eq!(new_name(&mut session(present), json!({"name": ""})), expected, "{present:?}, an empty name");
    }
}

#[test]
fn past_the_largest_number_the_lowest_free_one_is_used() {
    let below = format!("Alpha {}", u64::MAX - 1);
    let largest = format!("Alpha {}", u64::MAX);
    let mut s = session(&[&below]);
    for expected in [largest.as_str(), "Alpha 1", "Alpha 2"] {
        assert_eq!(new_name(&mut s, json!({})), expected);
    }
}

#[test]
fn a_deleted_channels_number_is_used_again_when_it_was_the_highest() {
    let mut s = session(&["Alpha 1", "Alpha 2", "Alpha 3"]);
    s.execute("channel.delete", json!({"channel": 2})).unwrap();
    assert_eq!(new_name(&mut s, json!({})), "Alpha 3");
    s.execute("channel.delete", json!({"channel": 0})).unwrap();
    assert_eq!(new_name(&mut s, json!({})), "Alpha 4", "a gap is not filled");
}

#[test]
fn a_name_from_automation_is_kept_as_given() {
    let mut s = session(&["Alpha 1"]);
    for name in ["Alpha 1", "Alpha 9", "Red", " spaces ", "  "] {
        assert_eq!(new_name(&mut s, json!({"name": name})), name);
    }
}

#[test]
fn saving_a_selection_numbers_its_channel_the_same_way() {
    let mut s = session(&["Alpha 3"]);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.saveSelection", json!({})).unwrap();
    assert_eq!(names(&s), ["Alpha 3", "Alpha 4"]);
}

#[test]
fn channel_options_gives_an_emptied_name_the_automatic_one() {
    let mut s = session(&["Alpha 1"]);
    let mut rename = |name: &str| {
        s.execute("channel.options", json!({"channel": 0, "name": name})).unwrap();
        names(&s).remove(0)
    };
    assert_eq!(rename(""), "Alpha 2");
    assert_eq!(rename("Alpha 9"), "Alpha 9");
    assert_eq!(rename("Red"), "Red");
    assert_eq!(rename(" "), "Red", "only spaces: as before");
}

#[test]
fn spot_channels_keep_their_numbering_and_name() {
    let mut s = session(&[]);
    for name in ["Spot Color 2", "Spot Color 3"] {
        s.execute("channel.newSpot", json!({"name": name})).unwrap();
    }
    s.execute("channel.newSpot", json!({})).unwrap();
    s.execute("channel.options", json!({"channel": 0, "name": ""})).unwrap();
    assert_eq!(names(&s), ["Spot Color 2", "Spot Color 3", "Spot Color 1"]);
}
