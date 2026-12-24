use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::open_statistics;
use crate::new_doc_remember_tests::{app, harness};

#[test]
fn statistics_offers_the_stack_modes_in_calculation_order() {
    let mut h = harness(app());
    open_statistics(h.state_mut());
    h.run_steps(3);
    h.query_all_by_role(Role::ComboBox).next().expect("Choose Stack Mode").click();
    h.run_steps(3);
    let modes: Vec<_> = h.query_all_by_role(Role::ListBoxOption).filter_map(|row| row.accesskit_node().label()).collect();
    assert_eq!(modes, ["Mean", "Summation", "Minimum", "Maximum", "Median", "Variance", "Standard Deviation", "Skewness", "Kurtosis", "Range", "Entropy"]);
}
