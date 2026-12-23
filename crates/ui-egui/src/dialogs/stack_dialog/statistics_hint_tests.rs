use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

use super::open_statistics;
use crate::new_doc_remember_tests::{app, harness};

#[test]
fn statistics_explains_the_file_count_between_stack_mode_and_use() {
    let mut h = harness(app());
    open_statistics(h.state_mut());
    h.run_steps(3);

    let hint = h.get_by_label("Choose two or more files to compute the statistics operation on.").rect();
    let mut choices = h.query_all_by_role(Role::ComboBox);
    let mode = choices.next().expect("Choose Stack Mode").rect();
    let source = choices.next().expect("Use: Files or Folder").rect();
    assert!(mode.bottom() <= hint.top() && hint.bottom() <= source.top());
}
