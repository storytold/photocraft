//! Loading a copy of a profile that is already installed reuses it instead of listing it twice.

use super::*;
use craft_cms::Builtin;

#[test]
fn an_identical_installed_profile_is_reused_under_any_name() {
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("Profiles");
    let system = root.path().join("system");
    std::fs::create_dir_all(system.join("vendor")).unwrap();
    let srgb = Builtin::Srgb.profile().to_bytes();
    let installed = system.join("vendor").join("Shipped Name.icm");
    std::fs::write(&installed, srgb.as_slice()).unwrap();
    let dirs = [user.clone(), system];

    let path = store_profile(&user, &dirs, "my copy", srgb.as_slice()).unwrap();
    assert_eq!(path, installed);
    assert!(!user.exists(), "nothing is written");

    // The same description and size but other bytes (the creation date) get their own file, which is then found again.
    let mut dated = srgb.to_vec();
    dated[24] ^= 1;
    let first = store_profile(&user, &dirs, "one", &dated).unwrap();
    assert_eq!(first, user.join("one.icc"));
    assert_eq!(store_profile(&user, &dirs, "two", &dated).unwrap(), first);
    assert!(!user.join("two.icc").exists());
}
