//! #14132: Copies takes 1 to 9999.

use super::*;

fn copies_of(s: &mut Session, command: &str, copies: Value) -> u64 {
    let path = std::env::temp_dir().join(format!("photocraft-copies-{}.pdf", std::process::id()));
    let r = s.execute(command, json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4", "copies": copies})).unwrap();
    let _ = std::fs::remove_file(path);
    r["copies"].as_u64().unwrap()
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "copies", "background": "#ffffff"})).unwrap();
    s
}

#[test]
fn copies_past_999_are_kept_up_to_9999() {
    let mut s = session();
    assert!(copies_of(&mut s, "file.print", json!(1000)) > 999);
    assert_eq!(copies_of(&mut s, "file.print", json!(9999)), 9999);
}

#[test]
fn copies_outside_the_range_become_the_closest_value() {
    let mut s = session();
    assert_eq!(copies_of(&mut s, "file.print", json!(10000)), 9999);
    assert_eq!(copies_of(&mut s, "file.print", json!(1_000_000)), 9999);
    assert_eq!(copies_of(&mut s, "file.print", json!(0)), 1);
    assert_eq!(copies_of(&mut s, "file.print", json!(-5)), 1);
}

#[test]
fn print_one_copy_still_prints_one() {
    let mut s = session();
    assert_eq!(copies_of(&mut s, "file.printOneCopy", json!(5000)), 1);
}

#[test]
fn the_params_doc_names_the_range() {
    let _ = crate::install();
    let specs = crate::commands::find("file.print").expect("file.print is registered");
    assert!(specs.params.contains(&format!("\"copies\":1..{MAX_COPIES}=1")), "{}", specs.params);
}
