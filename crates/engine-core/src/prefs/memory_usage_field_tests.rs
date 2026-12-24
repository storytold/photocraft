//! #25957: Preferences › Performance › Memory Usage is one limit, stored as a percent of the memory the process can reach.

use serde_json::json;

use super::{Performance, Preferences};
use crate::prefs::SavedPrefsExt;

const GIB: u64 = 1 << 30;

fn performance(value: serde_json::Value) -> Performance {
    serde_json::from_value(value).unwrap()
}

/// `bytes` as a budget on this build: 32-bit targets saturate.
fn budget(bytes: u64) -> usize {
    usize::try_from(bytes).unwrap_or(usize::MAX)
}

/// The memory this process can reach, where this system reports it.
fn ram() -> Option<u64> {
    crate::memory::reachable_memory()
}

/// About a quarter of the machine as a limit in MB, and the percent it becomes. At least the 256 MB `prefs.set` takes,
/// which is more than a quarter of a small simulated machine, and odd, so never the 8192 MB that every older file holds
/// as its default.
fn quarter(ram: u64) -> (u32, u8) {
    let mb = u32::try_from((ram >> 20) / 4).unwrap().max(256) | 1;
    (mb, super::nearest_memory_percent(mb, ram))
}

#[test]
fn a_new_install_uses_seventy_percent_of_any_machine() {
    let p = Performance::default();
    // 70 % of 8 GB and of 128 GB: a fixed amount would stop fitting one of them.
    assert_eq!(p.history_budget_for(Some(8 * GIB)), budget(6_012_954_150));
    assert_eq!(p.history_budget_for(Some(128 * GIB)), budget(96_207_267_380));
}

#[test]
fn an_older_limit_in_mb_becomes_the_nearest_percent() {
    for (saved, ram, percent) in [
        (json!({"memoryUsageMb": 2048}), 16 * GIB, 13),                            // 12.5
        (json!({"memoryUsageMb": 4096}), 12 * GIB, 33),                            // 33.3
        (json!({"memoryUsageMb": 1_048_576}), 16 * GIB, 100),                      // more than there is
        (json!({"memoryUsageMb": 0}), 16 * GIB, 1),                                // hand-edited
        (json!({"memoryUsageMb": 4096, "memoryUsagePercent": 70}), 16 * GIB, 25),  // the lower of the two
        (json!({"memoryUsageMb": 65536, "memoryUsagePercent": 70}), 16 * GIB, 70), // the lower of the two
    ] {
        let mut p = performance(saved.clone());
        p.adopt_memory_percent(Some(ram));
        assert_eq!(p.memory_usage_percent, Some(percent), "{saved}");
        assert_eq!(p.history_budget_for(Some(ram)), budget(ram / 100 * u64::from(percent.min(95))), "{saved}: the percent is the only limit left");
    }
}

/// A container on a much larger host: the converted limit and the process ceiling are shares of the same total, so an
/// older limit keeps its size instead of becoming a share of the host's memory taken of the container's.
#[test]
fn a_limit_in_mb_keeps_its_size_under_a_much_lower_cgroup_limit() {
    use photocraft_raster::memory::{Policy, Snapshot, budgets, reachable_total};
    let reachable = reachable_total(64 * GIB, Some(2 * GIB));
    for mb in [512_u32, 1024, 2048] {
        let mut p = performance(json!({"memoryUsageMb": mb}));
        p.adopt_memory_percent(Some(reachable));
        let sample = Snapshot { total_bytes: reachable, available_bytes: reachable, ..Snapshot::default() };
        let ceiling = budgets(Policy { percent: p.memory_usage_percent, absolute_bytes: 0 }, sample, 0).process_ceiling_bytes;
        let limit = u64::from(mb) << 20;
        assert!(ceiling.abs_diff(limit) <= limit / 10, "{mb} MB became a ceiling of {} MB", ceiling >> 20);
        assert_eq!(p.history_budget_for(Some(reachable)), budget(ceiling), "History and the process have one limit");
    }
}

#[test]
fn without_a_known_memory_size_the_limit_in_mb_stays() {
    let mut p = performance(json!({"memoryUsageMb": 1024}));
    let before = p.clone();
    p.adopt_memory_percent(None);
    p.adopt_memory_percent(Some(0));
    assert_eq!(p, before);
    assert_eq!(p.history_budget_for(None), 1 << 30);
}

#[test]
fn loading_an_older_file_keeps_its_limit() {
    let Some(ram) = ram() else { return };
    let (mb, percent) = quarter(ram);
    let mut s = crate::session();
    s.load_prefs_json(&json!({"performance": {"memoryUsageMb": mb}}).to_string()).unwrap();
    assert_eq!(s.prefs().performance.memory_usage_percent, Some(percent));
    // The percent holds after another start too.
    let saved = s.prefs_to_json();
    s.load_prefs_json(&saved).unwrap();
    assert_eq!(s.prefs().performance.memory_usage_percent, Some(percent));
}

#[test]
fn the_last_of_the_two_keys_set_is_the_limit() {
    let Some(ram) = ram() else { return };
    let mut p = Preferences::default();
    let (mb, percent) = quarter(ram);
    p.set("performance.memoryUsageMb", json!(mb)).unwrap();
    assert_eq!(p.performance.memory_usage_percent, Some(percent), "older clients set MB");
    p.set("performance.memoryUsagePercent", json!(80)).unwrap();
    let share = |percent: u64| budget(ram / 100 * percent);
    assert_eq!(p.performance.history_budget_bytes(), share(80), "no MB limit stays behind");
    p.set("performance.memoryUsagePercent", json!(100)).unwrap();
    assert_eq!(p.performance.history_budget_bytes(), share(95), "no more than the process may take");
    assert_eq!(u64::from(p.performance.effective_memory_usage_mb()), (ram / 100 * 95) >> 20, "the transform and GPU budgets read the same limit");
}

/// The MB key reads back as its default once the percent holds the limit, so writing that back must not change it.
#[test]
fn writing_back_the_default_mb_keeps_the_percent() {
    let mut p = Preferences::default();
    p.set("performance.memoryUsagePercent", json!(30)).unwrap();
    let read = p.performance.memory_usage_mb;
    p.set("performance.memoryUsageMb", json!(read)).unwrap();
    assert_eq!(p.performance.memory_usage_percent, Some(30));
}

/// The MB key set the percent, so resetting that key must release the limit it set.
#[test]
fn resetting_the_mb_key_releases_its_limit() {
    let Some(ram) = ram() else { return };
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "performance.memoryUsageMb", "value": quarter(ram).0})).unwrap();
    s.execute("prefs.reset", json!({"path": "performance.memoryUsageMb"})).unwrap();
    assert_eq!(s.prefs().performance.history_budget_bytes(), Performance::default().history_budget_bytes());
}

/// Both limits in one `prefs.set` leave the lower one, as a file with both does, however the request spells them.
#[test]
fn one_request_with_both_limits_keeps_the_lower_one() {
    let Some(ram) = ram() else { return };
    let (mb, percent) = quarter(ram);
    let pair = |mb: u32, percent: u8| json!({"memoryUsageMb": mb, "memoryUsagePercent": percent});
    for (request, kept) in [
        (json!({"path": "performance", "value": pair(mb, 70)}), percent.min(70)),
        (json!({"path": "performance", "value": pair(mb, 10)}), percent.min(10)),
        (json!({"path": "performance", "value": pair(8192, 70)}), 70), // 8192 MB is no limit
        (json!({"path": "", "value": {"performance": pair(mb, 70)}}), percent.min(70)),
        (json!({"values": {"performance.memoryUsageMb": mb, "performance.memoryUsagePercent": 70}}), percent.min(70)),
    ] {
        let mut s = crate::session();
        s.execute("prefs.set", request.clone()).unwrap();
        assert_eq!(s.prefs().performance.memory_usage_percent, Some(kept), "{request}");
        assert_eq!(s.prefs().performance.history_budget_bytes(), budget(ram / 100 * u64::from(kept)), "{request}: no MB limit stays behind");
    }
}

/// A script can write the whole section: an MB limit in it must not stay behind, where the page never shows it.
#[test]
fn a_limit_in_mb_inside_the_whole_section_becomes_the_percent() {
    let Some(ram) = ram() else { return };
    let (mb, percent) = quarter(ram);
    let mut p = Preferences::default();
    p.set("performance", json!({"memoryUsageMb": mb, "memoryUsagePercent": 70})).unwrap();
    assert_eq!(p.performance.memory_usage_percent, Some(percent.min(70)), "the lower of the two");
    p.set("performance.memoryUsagePercent", json!(80)).unwrap();
    assert_eq!(p.performance.history_budget_bytes(), budget(ram / 100 * 80), "no MB limit stays behind");
}

/// The file keeps an older limit in MB until Memory Usage changes: neither an older build nor an instance of one still
/// running on the same file loses it.
#[test]
fn the_settings_file_keeps_the_limit_in_mb_until_memory_usage_changes() {
    let Some(ram) = ram() else { return };
    let (mb, percent) = quarter(ram);
    let dir = tempfile::tempdir().unwrap();
    let location = craft::settings::Location::Dir(dir.path().to_path_buf());
    let open = || craft::settings::SettingsStore::<crate::prefs::SavedPrefs>::open_with(craft::settings::OpenOptions::new(location.clone())).0;
    let in_file = || {
        let p = open().get().prefs.performance.clone();
        (p.memory_usage_mb, p.memory_usage_percent)
    };
    // The older instance writes the file as it is, without this build's conversion.
    let mut old = open();
    old.update(|p| (p.prefs.performance.memory_usage_mb, p.prefs.performance.memory_usage_percent) = (mb, Some(percent)));
    old.flush().unwrap();
    let mut store = open();
    let mut s = crate::session();
    s.set_saved_prefs(store.get().clone());

    old.update(|p| p.prefs.performance.memory_usage_percent = Some(70));
    old.flush().unwrap();
    // Twice: the merge of the first save must not turn the second into a change of Memory Usage.
    for _ in 0..2 {
        s.edit_prefs(|p| p.general.beep_when_done = !p.general.beep_when_done);
        store.update(|p| *p = s.saved_prefs());
        store.flush().unwrap();
        assert_eq!(in_file(), (mb, Some(70)));
        if store.take_merged_change() {
            s.set_saved_prefs(store.get().clone());
        }
        assert_eq!(s.prefs().performance.memory_usage_percent, Some(percent.min(70)), "the limit in MB still holds");
    }

    s.execute("prefs.set", json!({"path": "performance.memoryUsagePercent", "value": 80})).unwrap();
    store.update(|p| *p = s.saved_prefs());
    store.flush().unwrap();
    assert_eq!(in_file(), (8192, Some(80)), "a chosen percent replaces both keys");

    s.execute("prefs.set", json!({"path": "performance.memoryUsagePercent", "value": percent.min(70)})).unwrap();
    store.update(|p| *p = s.saved_prefs());
    store.flush().unwrap();
    assert_eq!(in_file(), (8192, Some(percent.min(70))), "setting it back is a choice too");
}

/// A reset is a choice too, also where the older limit converts to the default percent.
#[test]
fn a_reset_drops_the_stored_limit_in_mb() {
    if ram().is_none() {
        return;
    }
    let older = json!({"performance": {"memoryUsageMb": 1_048_576, "memoryUsagePercent": 70}}).to_string();
    for reset in [json!({}), json!({"path": "performance"}), json!({"path": "performance.memoryUsageMb"}), json!({"path": "performance.memoryUsagePercent"})] {
        let mut s = crate::session();
        s.load_prefs_json(&older).unwrap();
        s.execute("prefs.reset", reset.clone()).unwrap();
        assert_eq!(s.saved_prefs().prefs.performance.memory_usage_mb, 8192, "{reset}");
    }
    let mut s = crate::session();
    s.load_prefs_json(&older).unwrap();
    s.execute("prefs.resetOnQuit", json!({})).unwrap();
    assert!(super::finish_preferences_on_quit(&mut s).unwrap());
    assert_eq!(s.saved_prefs().prefs.performance.memory_usage_mb, 8192);
}
