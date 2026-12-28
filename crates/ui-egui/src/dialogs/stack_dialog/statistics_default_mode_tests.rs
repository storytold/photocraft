use super::*;

#[test]
fn fresh_statistics_dialog_applies_the_mean_by_default() {
    let (dir, paths) = pngs("statistics-default", &["first.png", "second.png"]);
    let mut h = harness(vec![Picked::Paths(paths.iter().map(PathBuf::from).collect())]);
    let id = open_statistics(h.state_mut());
    h.run_steps(3);
    assert_eq!(fields(&h, id).text("mode"), Some("mean"));
    h.get_by_label("Browse…").click();
    h.run_steps(4);
    h.get_by_label("OK").click();
    h.run_steps(4);
    let doc = &h.state().session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("expected a stack smart object") };
    assert_eq!(smart.stack_mode, Some(photocraft_doc::StackMode::Mean));
    std::fs::remove_dir_all(dir).unwrap();
}
