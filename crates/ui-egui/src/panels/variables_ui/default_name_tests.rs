use super::{DataSetRow, default_data_set_name};

fn row(name: impl Into<String>) -> DataSetRow {
    DataSetRow { name: name.into(), ..Default::default() }
}

#[test]
fn new_skips_surviving_names_after_deletion() {
    let mut sets = Vec::new();
    for expected in ["Data Set 1", "Data Set 2", "Data Set 3"] {
        let name = default_data_set_name(&sets);
        assert_eq!(name, expected);
        sets.push(row(name));
    }

    sets.drain(..2);
    let name = default_data_set_name(&sets);
    assert_eq!(name, "Data Set 2");
    sets.push(row(name));
    assert_eq!(default_data_set_name(&sets), "Data Set 4");

    sets.clear();
    assert_eq!(default_data_set_name(&sets), "Data Set 1");
}

#[test]
fn new_counts_custom_names_and_skips_only_exact_matches() {
    assert_eq!(default_data_set_name(&[row("Data Set 1"), row("X")]), "Data Set 3");
    assert_eq!(default_data_set_name(&[row("data set 2")]), "Data Set 2");
    assert_eq!(default_data_set_name(&[row("Data Set 3"), row("Data Set 4")]), "Data Set 5");
}
