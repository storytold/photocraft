//! #30456: a Duotone document's one channel is named after its ink count, Monotone with one ink and Duotone with two,
//! in `channel.list`; a Grayscale document keeps Gray, and commands still take the channel as `gray`.

use serde_json::json;

use crate::Session;

fn grayscale() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "grayscale"})).unwrap();
    s
}

/// The composite's name and the colour channels' names, as `channel.list` gives them.
fn names(s: &mut Session) -> (String, Vec<String>) {
    let list = s.execute("channel.list", json!({})).unwrap();
    let colors = list["colors"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect();
    (list["composite"].as_str().unwrap().to_owned(), colors)
}

fn named(name: &str) -> (String, Vec<String>) {
    (name.to_owned(), vec![name.to_owned()])
}

#[test]
fn the_channel_takes_the_name_of_the_ink_count() {
    let mut s = grayscale();
    assert_eq!(names(&mut s), named("Gray"));
    s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    assert_eq!(names(&mut s), named("Monotone"));
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    assert_eq!(names(&mut s), named("Duotone"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(names(&mut s), named("Monotone"), "Undo brings the one-ink name back");
    // Three inks were not measured: they keep today's name.
    s.execute("image.mode.duotone", json!({"type": "tritone"})).unwrap();
    assert_eq!(names(&mut s), named("Gray"));
}

#[test]
fn a_command_still_takes_the_channel_as_gray() {
    let mut s = grayscale();
    s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    s.execute("channel.duplicate", json!({"channel": "gray"})).unwrap();
    let list = s.execute("channel.list", json!({})).unwrap();
    assert_eq!(list["alpha"].as_array().map(Vec::len), Some(1), "the copy of `gray` is there: {list}");
}

#[test]
fn the_listed_name_is_taken_back_by_name() {
    for (kind, name) in [("monotone", "Monotone"), ("duotone", "Duotone")] {
        let mut s = grayscale();
        s.execute("image.mode.duotone", json!({"type": kind})).unwrap();
        assert_eq!(names(&mut s).0, name);
        for listed in [json!(name), json!(name.to_lowercase()), json!({"color": name})] {
            s.execute("channel.duplicate", json!({"channel": listed.clone()})).unwrap_or_else(|e| panic!("{listed}: {e}"));
        }
        let list = s.execute("channel.list", json!({})).unwrap();
        assert_eq!(list["alpha"].as_array().map(Vec::len), Some(3), "three copies of the listed channel: {list}");
    }
}

#[test]
fn an_alpha_channel_of_that_name_is_still_taken_by_name() {
    let mut s = grayscale();
    s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    s.execute("channel.new", json!({"name": "Monotone"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Monotone", "visible": false})).unwrap();
    let list = s.execute("channel.list", json!({})).unwrap();
    assert_eq!(list["alpha"][0]["name"], json!("Monotone"), "{list}");
    assert_eq!(list["alpha"][0]["visible"], json!(false), "the alpha channel took the name: {list}");
    assert_eq!(list["colors"][0]["visible"], json!(true), "not the ink channel: {list}");
}
