//! #12234: the Home screen lists as many recent files as Preferences › File Handling › Recent File
//! List Contains keeps, like File › Open Recent, not only the first 11.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::PhotocraftApp;

type H = Harness<'static, (Box<PhotocraftApp>, bool)>;

/// The Home screen with 15 recent files, newest (`file15.psd`) first. The framework start screen
/// is drawn through `canvas::document_area`, as in the app.
fn home() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    for i in 1..=15 {
        app.push_recent(&format!("/tmp/photocraft-12234/file{i:02}.psd"));
    }
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 1400.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, (app, ready): &mut (Box<PhotocraftApp>, bool)| {
            if *ready {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::canvas::document_area(app, ui));
            }
        },
        (app, false),
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::default());
    h.state_mut().1 = true;
    h.run_steps(3);
    h
}

/// Whether the file named `stem` has a card. A card is named by the file name without its extension, which it shows
/// as a type badge (#19553).
fn shown(h: &H, stem: &str) -> bool {
    h.query_all_by_label_contains(stem).next().is_some()
}

/// How many of the 15 files have a row.
fn listed(h: &H) -> usize {
    (1..=15).filter(|i| shown(h, &format!("file{i:02}"))).count()
}

#[test]
fn home_recent_list_follows_the_recent_file_count() {
    let mut h = home();
    assert_eq!(listed(&h), 15, "all 15 under the default of 20");
    assert!(shown(&h, "file01"), "the oldest is listed too");

    h.state_mut().0.run("prefs.set", serde_json::json!({"values": {"fileHandling.recentFileCount": 12}})).unwrap();
    // The app's frame mirrors the stored list into the UI state; this harness draws only the
    // document area.
    h.state_mut().0.sync_recent();
    h.run_steps(3);
    assert_eq!(listed(&h), 12, "the preference caps the list");
    assert!(!shown(&h, "file03"), "the oldest drop off first");
}

/// A full history of 100 files on a desktop-sized window: most of the cards are below the fold.
fn full_history() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("prefs.set", serde_json::json!({"values": {"fileHandling.recentFileCount": 100}})).unwrap();
    for i in 1..=100 {
        app.push_recent(&format!("/tmp/photocraft-12234/full{i:03}.psd"));
    }
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, (app, ready): &mut (Box<PhotocraftApp>, bool)| {
            if *ready {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::canvas::document_area(app, ui));
            }
        },
        (app, false),
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::default());
    h.state_mut().1 = true;
    h
}

fn statted(h: &H) -> Vec<String> {
    let app = &h.state().0;
    let cache = app.thumbnail_cache.lock().unwrap();
    cache.statted().into_iter().map(str::to_owned).collect()
}

/// Home lists the whole history, but a pass stats only a few files on the UI thread, newest (the cards in view)
/// first; the rest follow in later passes.
#[test]
fn home_stats_a_bounded_number_of_recent_files_per_pass() {
    let mut h = full_history();
    h.step();
    let first = statted(&h);
    assert!(!first.is_empty() && first.len() <= 2 * crate::home_recent_ui::STATS_PER_PASS, "statted {} of 100 in the first frame", first.len());
    assert!(first.iter().any(|p| p.ends_with("full100.psd")), "the newest card, in view, is statted first: {first:?}");
    assert!(!first.iter().any(|p| p.ends_with("full001.psd")), "the oldest card, far below the fold, waits");
    h.run_steps(20);
    assert_eq!(statted(&h).len(), 100, "later passes stat the rest");
    assert_eq!((1..=100).filter(|i| shown(&h, &format!("full{i:03}"))).count(), 100, "all 100 are listed");
}

/// A focus gain makes every card due a new stat, also those past the first pass's stats: they stay due in the
/// passes that follow, when the window's focus event is gone and their last stat is younger than the recheck interval.
#[test]
fn home_restats_every_recent_file_after_a_focus_gain() {
    let mut h = full_history();
    h.run_steps(20);
    assert_eq!(statted(&h).len(), 100);
    h.state().0.thumbnail_cache.lock().unwrap().set_recheck(std::time::Duration::from_secs(3600));
    h.event(egui::Event::WindowFocused(true));
    h.step();
    let stale = h.state().0.thumbnail_cache.lock().unwrap().stale_since_focus();
    assert!(stale > 0, "one pass does not stat all 100 again");
    h.run_steps(20);
    assert_eq!(h.state().0.thumbnail_cache.lock().unwrap().stale_since_focus(), 0, "later passes stat the rest after the focus gain");
}

/// Home comes to rest although every stat is old again before the list is through, as on a PC without a GPU, where a
/// frame takes long: also after a focus gain, which still stats every file again.
#[test]
fn home_rests_when_stats_are_old_before_the_list_is_through() {
    let mut h = full_history();
    h.state().0.thumbnail_cache.lock().unwrap().set_recheck(std::time::Duration::ZERO);
    h.run_steps(40);
    assert_eq!(statted(&h).len(), 100);
    assert!(!h.ctx.has_requested_repaint(), "an old stat alone asks for no frame");
    h.event(egui::Event::WindowFocused(true));
    h.run_steps(40);
    assert_eq!(h.state().0.thumbnail_cache.lock().unwrap().stale_since_focus(), 0, "every file is statted after the focus gain");
    assert!(!h.ctx.has_requested_repaint(), "Home rests again after the focus gain");
}

/// With Recent File List Contains at 0, Home lists no files but keeps the drop card, as with Show
/// Home Recent Files off.
#[test]
fn home_keeps_the_drop_card_with_a_recent_file_count_of_zero() {
    let mut h = home();
    h.state_mut().0.run("prefs.set", serde_json::json!({"values": {"fileHandling.recentFileCount": 0}})).unwrap();
    h.state_mut().0.sync_recent();
    h.run_steps(3);
    assert_eq!(listed(&h), 0, "no files are listed");
    assert!(h.query_by_label_contains("Drop an image or PSD anywhere to open it.").is_some(), "the drop card stays");
}
