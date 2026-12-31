//! Release and source Flatpaks must allow release checks and host update helpers, and find a cursor
//! theme.
const MANIFESTS: [&str; 2] = [
    include_str!("../../../../packaging/linux/flatpak/ai.storyteller.photocraft.bundle.yml"),
    include_str!("../../../../packaging/linux/flatpak/ai.storyteller.photocraft.yml"),
];

fn finish_args(manifest: &str) -> Vec<&str> {
    manifest
        .split("finish-args:")
        .nth(1)
        .unwrap_or_default()
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with(' ') || line.starts_with('#'))
        .filter_map(|line| line.trim().strip_prefix("- "))
        .map(|arg| arg.trim_matches(['\'', '"']))
        .collect()
}

#[test]
fn flatpak_update_permissions() {
    let args = MANIFESTS.map(finish_args);
    assert_eq!(args[0], args[1], "source and release permissions must agree");
    for permissions in args {
        for required in ["--share=network", "--talk-name=org.freedesktop.Flatpak"] {
            assert!(permissions.contains(&required), "missing update permission: {required}");
        }
    }
}

/// Without the cursor-shape protocol the app loads the pointer from a theme on disk, and one it
/// can't load leaves the pointer hidden. The host's themes come first; the app's own `default` is for
/// a host whose `default` links to a file the sandbox can't see.
#[test]
fn flatpak_finds_a_cursor_theme() {
    for manifest in MANIFESTS {
        let args = finish_args(manifest);
        let path = args.iter().find_map(|arg| arg.strip_prefix("--env=XCURSOR_PATH=")).expect("XCURSOR_PATH is set");
        let place = |dir: &str| path.split(':').position(|entry| entry == dir).unwrap_or_else(|| panic!("{dir} is not searched: {path}"));
        let own = place("/app/share/icons");
        for host in ["/run/host/user-share/icons", "/run/host/share/icons"] {
            assert!(place(host) < own, "the host's themes win over the fallback: {path}");
        }
        let fallback = manifest
            .lines()
            .find(|line| line.trim().starts_with("- ") && line.ends_with("> /app/share/icons/default/index.theme"))
            .expect("the fallback theme is installed");
        let parent = fallback.split("Inherits=").nth(1).unwrap_or_default();
        assert!(parent.starts_with(|c: char| c.is_ascii_alphanumeric()), "the fallback names a theme: {fallback}");
    }
}
