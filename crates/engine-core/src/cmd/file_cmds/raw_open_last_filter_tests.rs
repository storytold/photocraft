//! The develop that opening a raw runs is not the user's last filter (#27219).

use super::*;

#[test]
fn developing_a_raw_while_opening_it_is_not_the_last_filter() {
    let mut s = crate::session();
    s.execute("file.new", serde_json::json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    // A Batch open: it calls the opener directly, not through `file.open`.
    s.batch_raw_open = Some(s.prefs().raw_defaults.clone());
    let mut develop = CameraRaw::default();
    develop.exposure = 0.5;
    finish(&mut s, develop).unwrap();
    assert!(!s.is_enabled("filter.lastFilter"), "{:?}", s.journal);
}
