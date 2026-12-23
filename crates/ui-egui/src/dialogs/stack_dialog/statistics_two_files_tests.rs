use egui::accesskit::Toggled;
use egui_kittest::kittest::{NodeT, Queryable};

use super::open_statistics;
use super::two_files_tests::{disabled, harness, source};

#[test]
fn statistics_needs_two_listed_files_and_retains_the_align_tick() {
    const ALIGN: &str = "Attempt to Automatically Align Source Images";
    let paths = ["first.png", "second.png", "third.png"].map(str::to_string);
    let mut h = harness();
    let id = open_statistics(h.state_mut());
    h.run_steps(3);
    for n in 0..=paths.len() {
        source(&mut h, id, &paths[..n], None);
        assert_eq!(disabled(&h, "OK"), n < 2, "OK with {n} files");
        assert_eq!(disabled(&h, ALIGN), n < 2, "Align with {n} files");
    }

    h.get_by_label(ALIGN).click();
    h.run_steps(2);
    for n in [1, 0, 2] {
        source(&mut h, id, &paths[..n], None);
        assert_eq!(disabled(&h, "OK"), n < 2);
        let align = h.get_by_label(ALIGN);
        assert_eq!(align.accesskit_node().is_disabled(), n < 2);
        assert_eq!(align.accesskit_node().toggled(), Some(Toggled::True), "Align keeps its tick with {n} files");
    }
}
