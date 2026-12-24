//! #25909: File › Save a Copy suggests the extension in the case Preferences › File Handling ›
//! File Extension asks for.

use crate::menus::view_cmds::dialogs::suggested_copy_name;
use photocraft_engine::prefs::FileHandling;

fn suffix(do_not_append_copy: bool) -> &'static str {
    let handling = FileHandling { do_not_append_copy, ..FileHandling::default() };
    handling.copy_suffix()
}

#[test]
fn use_upper_case_suggests_an_upper_case_extension() {
    assert_eq!(suggested_copy_name("fh1", true, suffix(false), false), "fh1 copy.PSD");
}

#[test]
fn use_upper_case_without_copy_suffix_suggests_an_upper_case_extension() {
    assert_eq!(suggested_copy_name("fh1", true, suffix(true), false), "fh1.PSD");
}

#[test]
fn use_lower_case_keeps_the_lower_case_extension() {
    assert_eq!(suggested_copy_name("fh1", true, suffix(false), true), "fh1 copy.psd");
}
