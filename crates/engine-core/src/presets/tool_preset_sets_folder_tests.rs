//! #28404: the saved tool preset sets come from the user's tool presets folder, whoever wrote the files; sets saved
//! elsewhere stay listed while their file exists.

use std::path::Path;

use serde_json::json;

use crate::Session;
use crate::prefs::SavedPrefsExt;
use crate::presets::PresetsExt;
use crate::presets::tools::{dialog_folder, saved_sets};

fn session_in(folder: &Path) -> Session {
    let mut s = crate::session();
    s.presets_mut().tool_presets_folder = Some(folder.to_path_buf());
    s
}

fn write(path: &Path) -> String {
    std::fs::write(path, "a set another program wrote").unwrap();
    path.to_str().unwrap().to_owned()
}

/// The names `tool.presets.list` gives, which are the menu's.
fn names(s: &mut Session) -> Vec<String> {
    let listed = s.execute("tool.presets.list", json!({})).unwrap();
    let sets = listed["sets"].as_array().unwrap();
    let named: Vec<(String, String)> = sets.iter().map(|set| (set["name"].as_str().unwrap().to_owned(), set["path"].as_str().unwrap().to_owned())).collect();
    assert_eq!(named, saved_sets(s).unwrap(), "the command lists the menu's sets");
    named.into_iter().map(|(name, _)| name).collect()
}

#[test]
fn every_set_file_in_the_folder_is_listed_by_name_until_it_is_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session_in(dir.path());
    assert!(names(&mut s).is_empty());

    let zebra = dir.path().join("zebra.pcpresets");
    write(&zebra);
    write(&dir.path().join("A v1.2 set.PCPRESETS"));
    write(&dir.path().join("Mine.pcpresets"));
    write(&dir.path().join("notes.txt"));
    std::fs::create_dir(dir.path().join("folder.pcpresets")).unwrap();
    assert_eq!(names(&mut s), ["A v1.2 set", "Mine", "zebra"], "set files only, alphabetical, dots in the name kept");

    std::fs::remove_file(&zebra).unwrap();
    assert_eq!(names(&mut s), ["A v1.2 set", "Mine"], "a deleted file has no entry");
}

/// A folder with more set files than are listed gives the first by name, and a folder named like a set takes no place.
/// `_` comes before the letters here and after them in the order Windows lists a folder in, so one file has to make
/// room there too.
#[test]
fn an_overfull_folder_lists_the_first_sets_by_name() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["d", "B", "a", "_"] {
        write(&dir.path().join(format!("{name}.pcpresets")));
    }
    std::fs::create_dir(dir.path().join("0.pcpresets")).unwrap();
    let names: Vec<String> = super::folder_sets(dir.path(), 3).unwrap().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["_", "a", "B"]);
}

/// A backslash is an ordinary letter in a file name outside Windows.
#[cfg(unix)]
#[test]
fn a_backslash_in_a_file_name_stays_in_the_set_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session_in(dir.path());
    write(&dir.path().join("weird\\name.pcpresets"));
    assert_eq!(names(&mut s), ["weird\\name"]);
}

/// A folder that can't be listed is a failure, not an empty folder: a remembered set file must not vanish from the list.
/// A folder that is not there is empty. (A file where the folder should be can't be listed, on every system.)
#[test]
fn a_folder_that_cannot_be_listed_is_an_error_and_a_missing_one_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Tools");
    let set = write(&dir.path().join("Mine.pcpresets"));
    let mut s = session_in(&folder);
    s.presets_mut().tool_preset_sets = vec![set];
    assert_eq!(names(&mut s), ["Mine"], "a folder that is not there has no sets of its own");

    std::fs::write(&folder, "not a folder").unwrap();
    assert!(s.execute("tool.presets.list", json!({})).is_err(), "the command fails rather than listing no sets");
    assert!(super::folder_sets(&folder, 3).is_err());

    std::fs::remove_file(&folder).unwrap();
    assert!(super::folder_sets(&folder, 3).unwrap().is_empty());
}

#[test]
fn a_set_saved_elsewhere_stays_listed_while_its_file_exists() {
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let elsewhere = other.path().join("Elsewhere.pcpresets");
    // Saved before there was a folder.
    let mut before = crate::session();
    before.execute("tool.presets.save", json!({"path": elsewhere.to_str().unwrap()})).unwrap();

    let mut s = session_in(dir.path());
    s.load_prefs_json(&before.prefs_to_json()).unwrap();
    write(&dir.path().join("In the folder.pcpresets"));
    assert_eq!(names(&mut s), ["Elsewhere", "In the folder"]);

    std::fs::remove_file(&elsewhere).unwrap();
    assert_eq!(names(&mut s), ["In the folder"]);
}

#[test]
fn a_set_saved_into_the_folder_is_listed_once_and_only_from_there() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Tools");
    let mut s = session_in(&folder);
    assert!(names(&mut s).is_empty(), "no folder yet: no sets");
    assert_eq!(dialog_folder(&s), Some(folder.clone()));
    assert!(folder.is_dir(), "a file dialog has the folder to start in");

    // The second path spells the same folder differently.
    for path in [folder.join("Mine.pcpresets"), folder.join("..").join("Tools").join("Mine.pcpresets")] {
        s.execute("tool.presets.save", json!({"path": path.to_str().unwrap()})).unwrap();
        assert_eq!(names(&mut s), ["Mine"], "{}", path.display());
    }
    assert!(s.presets().tool_preset_sets.is_empty(), "it pushes no set saved elsewhere out of the remembered ones");
}
