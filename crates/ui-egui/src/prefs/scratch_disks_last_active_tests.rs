//! The last enabled scratch disk cannot be unticked; with two enabled, one can.
use serde_json::{Value, json};

use super::scratch_disk_may_untick;

fn enabled(list: &[bool]) -> Vec<Value> {
    list.iter().map(|on| json!({"enabled": on, "path": "x"})).collect()
}

#[test]
fn only_active_disk_stays_ticked() {
    assert!(!scratch_disk_may_untick(&enabled(&[true])));
    assert!(!scratch_disk_may_untick(&enabled(&[false, true])));
}

#[test]
fn one_of_two_active_disks_can_be_unticked_then_the_other_is_locked() {
    assert!(scratch_disk_may_untick(&enabled(&[true, true])));
    assert!(!scratch_disk_may_untick(&enabled(&[false, true])));
}

#[test]
fn list_with_no_active_disk_is_left_alone() {
    assert!(!scratch_disk_may_untick(&enabled(&[false])));
    assert!(!scratch_disk_may_untick(&[]));
}
