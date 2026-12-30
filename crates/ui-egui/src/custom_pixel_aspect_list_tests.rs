//! View › Pixel Aspect Ratio's list is keyed by factor, not by name (#27908).

use serde_json::{Value, json};

use crate::PhotocraftApp;

const PAR: &str = "view.pixelAspectRatio.";
const ANAMORPHIC: &str = "view.pixelAspectRatio.anamorphic2To1";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, item: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("{PAR}{item}"), params).unwrap_or_else(|e| panic!("{item}: {e}"));
}

fn save(app: &mut PhotocraftApp, name: &str, ratio: f64) {
    invoke(app, "custom", json!({"name": name, "ratio": ratio}));
}

/// The submenu's ratios as `(menu id, label)`, from Square on.
fn list(app: &PhotocraftApp) -> Vec<(String, String)> {
    let rows = crate::menus::menu_rows(app).into_iter().filter(|r| r.path == ["View", "Pixel Aspect Ratio"]);
    rows.skip_while(|r| !r.command.id.ends_with(".square")).map(|r| (r.command.id, r.label)).collect()
}

fn labels(app: &PhotocraftApp) -> Vec<String> {
    list(app).into_iter().map(|(_, label)| label).collect()
}

/// The labels of the submenu's checked rows.
fn checked(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app).into_iter();
    rows.filter(|r| r.path == ["View", "Pixel Aspect Ratio"] && r.kind.checked() == Some(true)).map(|r| r.label).collect()
}

/// A new app with the preferences `app` leaves behind.
fn restart(app: &PhotocraftApp) -> Box<PhotocraftApp> {
    let saved = app.session.prefs().clone();
    let mut next = self::app();
    next.session.prefs.edit(|p| *p = saved);
    crate::workspace_ui::load(&mut next);
    next
}

#[test]
fn a_listed_factor_renames_its_entry_and_a_new_one_goes_to_the_end() {
    let mut app = app();
    let factory = list(&app);
    let slot = factory.iter().position(|(id, _)| id == ANAMORPHIC).unwrap();

    // A factory entry takes the name in its place, and shows it untranslated.
    save(&mut app, "Untitled", 2.0);
    let mut want = factory.clone();
    want[slot].1 = "Untitled (2)".into();
    assert_eq!(list(&app), want);
    assert_eq!(checked(&app), ["Untitled (2)"]);
    assert_eq!(crate::workspace_ui::shown_par_label(&app, ANAMORPHIC, "Untitled (2)", "Anamorph 2:1 (2)".into()), "Untitled (2)");

    // New factors go to the end, whatever their name; a saved one is renamed in its place and keeps its menu id.
    save(&mut app, "Untitled", 0.1);
    save(&mut app, "Untitled", 3.0);
    save(&mut app, "Cinema", 1.25);
    let ids = |app: &PhotocraftApp| list(app).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    let before = ids(&app);
    save(&mut app, "Cinema", 3.0);
    assert_eq!(list(&restart(&app)), list(&app), "the ids are kept too, where a renamed entry has a later one's name");
    save(&mut app, "Wide", 3.0);
    assert_eq!(ids(&app), before);
    assert_eq!(labels(&app)[factory.len()..], ["Untitled (0.1)", "Wide (3)", "Cinema (1.25)"]);
    assert_eq!(checked(&app), ["Wide (3)"]);

    // Factor 1 adds an entry, and Square keeps the check.
    save(&mut app, "One", 1.0);
    assert_eq!(labels(&app).last().unwrap(), "One (1)");
    assert_eq!(checked(&app), [factory[0].1.as_str()]);

    // Reset gives the factory names back; Append keeps the saved ratios no factory entry gives.
    invoke(&mut app, "reset", json!({"mode": "append"}));
    assert_eq!(list(&app)[..factory.len()], factory);
    assert_eq!(labels(&app)[factory.len()..], ["Untitled (0.1)", "Wide (3)", "Cinema (1.25)"]);
    save(&mut app, "Untitled", 2.0);
    invoke(&mut app, "reset", json!({"mode": "replace"}));
    assert_eq!(list(&app), factory);
}

#[test]
fn entries_that_share_a_name_are_chosen_and_deleted_on_their_own_and_kept() {
    let mut app = app();
    let factory = list(&app).len();
    for ratio in [2.0, 0.1, 3.0, 4.0] {
        save(&mut app, "Untitled", ratio);
    }
    let mut app = restart(&app);
    let before = list(&app);
    assert_eq!(labels(&app)[factory..], ["Untitled (0.1)", "Untitled (3)", "Untitled (4)"]);
    assert_eq!(before[factory].0, format!("{PAR}saved.Untitled"), "the first one's id is its name");
    for (id, label) in before.iter().filter(|(_, label)| label.starts_with("Untitled")) {
        invoke(&mut app, id.strip_prefix(PAR).unwrap(), json!({}));
        assert_eq!(checked(&app), [label.as_str()], "{id}");
    }

    // Deleting one, the first included, leaves the others with their ids, also after a restart.
    invoke(&mut app, "delete", json!({"preset": "saved.Untitled"}));
    invoke(&mut app, "delete", json!({"preset": "anamorphic2To1"}));
    let kept: Vec<_> = before.iter().filter(|(_, label)| label != "Untitled (0.1)" && label != "Untitled (2)").cloned().collect();
    assert_eq!(list(&app), kept);
    assert_eq!(list(&restart(&app)), kept);

    // A deleted entry's id is no entry's, even with one of its name left or saved anew.
    invoke(&mut app, "delete", json!({"preset": "saved.Untitled:3"}));
    save(&mut app, "Untitled", 5.0);
    let (before, ctx) = (list(&app), app.ctx().clone());
    assert!(crate::menus::invoke(&mut app, &ctx, &format!("{PAR}saved.Untitled"), json!({})).is_err());
    assert!(crate::menus::invoke(&mut app, &ctx, &format!("{PAR}delete"), json!({"preset": "saved.Untitled"})).is_err());
    // A shared name does not say which entry; the refusal names the keys, which do.
    for (item, key) in [("delete", "preset"), ("custom", "delete"), ("custom", "select")] {
        let error = crate::menus::invoke(&mut app, &ctx, &format!("{PAR}{item}"), json!({key: "Untitled"})).unwrap_err();
        assert!(error.contains("saved.Untitled:4, saved.Untitled:5"), "{item} {key}: {error}");
    }
    assert_eq!(list(&app), before);
    invoke(&mut app, "custom", json!({"select": "saved.Untitled:4"}));
    assert_eq!(checked(&app), ["Untitled (4)"]);
}

/// An empty name is a name (#27905): its entry keeps an id of its own when it is renamed.
#[test]
fn an_entry_without_a_name_keeps_its_id_when_renamed() {
    let mut app = app();
    save(&mut app, "", 3.0);
    save(&mut app, "Wide", 4.0);
    save(&mut app, "Wide", 3.0);
    let want = [(format!("{PAR}saved."), "Wide (3)".to_owned()), (format!("{PAR}saved.Wide"), "Wide (4)".to_owned())];
    assert!(list(&app).ends_with(&want), "{:?}", list(&app));
    assert_eq!(list(&restart(&app)), list(&app));
}

/// Earlier versions listed a factor once per name.
#[test]
fn a_list_with_one_factor_twice_still_loads() {
    let mut app = app();
    let factory = list(&app).len();
    let section = json!({"deleted": ["hdv1080"], "saved": [{"name": "Two", "ratio": 2.0}, {"name": "A", "ratio": 3.0}, {"name": "B", "ratio": 3.0}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let mut app = restart(&app);
    assert_eq!(labels(&app)[factory - 1..], ["Two (2)", "A (3)", "B (3)"]);
    save(&mut app, "B", 3.0);
    assert_eq!(checked(&app), ["B (3)"]);
    save(&mut app, "C", 3.0);
    assert_eq!(labels(&app)[factory - 1..], ["Two (2)", "C (3)", "B (3)"]);
    assert_eq!(checked(&app), ["C (3)"]);
}

/// Factors that differ by more than `SAME_RATIO` but read the same to two decimals are told apart in the labels, in the
/// menu and in the New Document dialog.
#[test]
fn entries_that_share_a_name_and_a_short_factor_get_more_decimals() {
    let mut app = app();
    let factory = list(&app).len();
    save(&mut app, "Wide", 3.001);
    save(&mut app, "Wide", 3.002);
    assert_eq!(labels(&app)[factory..], ["Wide (3.001)", "Wide (3.002)"]);
    let dialog: Vec<_> = crate::dialogs::new_doc_ui::custom_pixel_aspects(&app).into_iter().map(|(_, label)| label).collect();
    assert_eq!(dialog, ["Wide (3.001)", "Wide (3.002)"]);
    assert_eq!(list(&restart(&app)), list(&app));
}

/// A name only one entry has counts before a key: `saved.Cinema` is the ratio of that name, not the key of `Cinema`.
#[test]
fn a_name_that_looks_like_a_key_still_names_its_entry() {
    let mut app = app();
    save(&mut app, "Cinema", 1.25);
    save(&mut app, "saved.Cinema", 1.3);
    invoke(&mut app, "custom", json!({"delete": "saved.Cinema"}));
    let factory = list(&app).len() - 1;
    assert_eq!(labels(&app)[factory..], ["Cinema (1.25)"]);

    // Two entries of that name: it says neither which of them nor that the key's entry is meant.
    save(&mut app, "saved.Cinema", 1.3);
    save(&mut app, "saved.Cinema", 1.4);
    let (before, ctx) = (list(&app), app.ctx().clone());
    for key in ["select", "delete"] {
        assert!(crate::menus::invoke(&mut app, &ctx, &format!("{PAR}custom"), json!({key: "saved.Cinema"})).is_err(), "{key}");
    }
    assert_eq!(list(&app), before);
}

/// Two entries renamed to one name from factors less than `SAME_RATIO` apart have ids of their own, so both stay.
#[test]
fn renamed_entries_with_ids_of_their_own_survive_a_restart() {
    let mut app = app();
    // The factors saved below have three decimals, so the command keeps them: 3 reaches only A, and 3.001 only B.
    let section = json!({"saved": [{"name": "A", "ratio": 3.0004}, {"name": "B", "ratio": 3.0008}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let mut app = restart(&app);
    let factory = list(&app).len() - 2;
    save(&mut app, "C", 3.0);
    save(&mut app, "C", 3.001);
    assert_eq!(list(&app).len(), factory + 2);
    let before = list(&app);
    assert_eq!(list(&restart(&app)), before);
}

/// An older build reads the first saved ratio of a name, and writes the list back without ids and factory names. Its
/// changes count, and what it could not read comes back.
#[test]
fn a_list_rewritten_by_an_older_build_keeps_what_that_build_could_not_read() {
    let mut app = app();
    let factory = list(&app).len();
    save(&mut app, "Untitled", 2.0);
    save(&mut app, "A", 3.0);
    save(&mut app, "B", 3.0);
    save(&mut app, "A", 4.0);
    save(&mut app, "Gone", 5.0);
    save(&mut app, "B", 7.0);
    let mut want = list(&app);
    // The older build saw B (3), A (4) and Gone (5): it deletes Gone and saves "New".
    let section = json!({"deleted": [], "saved": [{"name": "B", "ratio": 3.0}, {"name": "A", "ratio": 4.0}, {"name": "New", "ratio": 6.0}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let mut app = restart(&app);
    want.retain(|(_, label)| label != "Gone (5)");
    want.push((format!("{PAR}saved.New"), "New (6)".into()));
    assert_eq!(list(&app), want);
    assert_eq!(labels(&app)[factory..], ["B (3)", "A (4)", "B (7)", "New (6)"]);

    // A list the older build removed stays removed.
    app.session.prefs.edit(|p| {
        p.sections.remove(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION);
    });
    let app = restart(&app);
    assert_eq!(list(&app).len(), factory);
    assert!(!app.session.prefs().sections.contains_key(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_COPY_SECTION));
}

/// An older build reads only the first entry of a name, so what it writes never holds the ones behind it.
#[test]
fn an_entry_behind_another_of_its_name_survives_an_older_build() {
    let mut app = app();
    save(&mut app, "Wide", 3.0);
    save(&mut app, "Wide", 4.0);
    let want = list(&app);
    let section = json!({"deleted": [], "saved": [{"name": "Wide", "ratio": 3.0}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    assert_eq!(list(&restart(&app)), want);
}

/// Writes `section` as an older build does, and starts again.
fn after_older_build(app: &mut PhotocraftApp, section: Value) -> Box<PhotocraftApp> {
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    restart(app)
}

/// Replace, then a save, leaves a list with none of the earlier names: nothing of the earlier list comes back.
#[test]
fn an_older_builds_replace_followed_by_a_save_is_not_undone() {
    let mut app = app();
    let factory = list(&app);
    save(&mut app, "Untitled", 2.0);
    save(&mut app, "Wide", 3.0);
    save(&mut app, "Wide", 4.0);
    let app = after_older_build(&mut app, json!({"deleted": [], "saved": [{"name": "New", "ratio": 6.0}]}));
    let mut want = factory;
    want.push((format!("{PAR}saved.New"), "New (6)".into()));
    assert_eq!(list(&app), want);
}

/// A name the older build removed takes the entries behind it too. The factory names stay: it kept another of the names.
#[test]
fn a_name_removed_by_an_older_build_takes_every_entry_of_it() {
    let mut app = app();
    save(&mut app, "Untitled", 2.0);
    save(&mut app, "Cinema", 1.25);
    let want = list(&app);
    save(&mut app, "Wide", 3.0);
    save(&mut app, "Wide", 4.0);
    let app = after_older_build(&mut app, json!({"deleted": [], "saved": [{"name": "Cinema", "ratio": 1.25}]}));
    assert_eq!(list(&app), want);
}

/// Only a Reset lists a deleted factory entry again: the factory names are back, and Append keeps the other ratios.
#[test]
fn an_older_builds_append_is_not_undone() {
    let mut app = app();
    let factory = list(&app);
    save(&mut app, "Untitled", 2.0);
    invoke(&mut app, "delete", json!({"preset": "dvcproHd1080"}));
    save(&mut app, "Wide", 1.5);
    save(&mut app, "Wide", 4.0);
    save(&mut app, "Cinema", 1.25);
    // Its Append drops the `Wide` it reads, which a factory entry gives.
    let app = after_older_build(&mut app, json!({"deleted": [], "saved": [{"name": "Cinema", "ratio": 1.25}]}));
    let mut want = factory;
    want.push((format!("{PAR}saved.Wide:4"), "Wide (4)".into()));
    want.push((format!("{PAR}saved.Cinema"), "Cinema (1.25)".into()));
    assert_eq!(list(&app), want);
}

/// The older build changes the factor of the entry it reads to that of one behind it, which leaves one entry.
#[test]
fn an_older_build_that_makes_two_entries_equal_leaves_one() {
    let mut app = app();
    save(&mut app, "Wide", 3.0);
    let want = list(&app).len();
    save(&mut app, "Wide", 4.0);
    let section = json!({"deleted": [], "saved": [{"name": "Wide", "ratio": 4.0}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let mut app = restart(&app);
    assert_eq!(list(&app).len(), want);
    invoke(&mut app, "saved.Wide", json!({}));
    assert_eq!(checked(&app), ["Wide (4)"]);
}

/// The merge gives the older build's new entry an id when its name is another's key. A later change of that entry by the
/// older build leaves it the id.
#[test]
fn an_id_given_in_a_merge_stays_with_its_entry() {
    let mut app = app();
    save(&mut app, "X", 3.0);
    save(&mut app, "Y", 3.0);
    let older_writes = |app: &mut PhotocraftApp, ratio: f64| {
        let section = json!({"deleted": [], "saved": [{"name": "Y", "ratio": 3.0}, {"name": "X", "ratio": ratio}]});
        app.session.prefs.edit(|p| {
            p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
        });
    };
    older_writes(&mut app, 4.0);
    let mut app = restart(&app);
    let id = list(&app).pop().unwrap().0;
    older_writes(&mut app, 5.0);
    assert_eq!(list(&restart(&app)).pop().unwrap(), (id, "X (5)".to_owned()));
}

/// A rename can give an entry the name of its neighbour in factor, which has no id of its own.
#[test]
fn a_renamed_entry_before_one_of_its_name_keeps_both_after_a_restart() {
    let mut app = app();
    let section = json!({"saved": [{"name": "A", "ratio": 3.0}, {"name": "C", "ratio": 3.0004}]});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let mut app = restart(&app);
    save(&mut app, "C", 2.9998);
    let before = list(&app);
    assert_eq!(list(&restart(&app)), before);
}

#[test]
fn entries_with_factors_closer_than_four_decimals_read_differently() {
    let mut app = app();
    let factory = list(&app).len();
    // The command keeps three decimals, so no save makes two entries this close: the list holds them as renames leave
    // them, with ids of their own.
    let saved = json!([{"name": "C", "ratio": 3.0, "id": "A"}, {"name": "C", "ratio": 3.00001, "id": "B"}]);
    let section = json!({"deleted": [], "renamed": {}, "saved": saved});
    app.session.prefs.edit(|p| {
        p.sections.insert(photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION.into(), section);
    });
    let app = restart(&app);
    assert_eq!(labels(&app)[factory..], ["C (3)", "C (3.00001)"]);
}

/// The name `saved.A` hides the key `saved.A`; `byKey` reaches it.
#[test]
fn a_key_that_a_name_hides_is_reached_by_key() {
    let mut app = app();
    save(&mut app, "A", 3.0);
    save(&mut app, "A", 4.0);
    save(&mut app, "saved.A", 5.0);
    let ctx = app.ctx().clone();
    let error = crate::menus::invoke(&mut app, &ctx, &format!("{PAR}custom"), json!({"select": "A"})).unwrap_err();
    assert!(error.contains("byKey"), "{error}");
    invoke(&mut app, "custom", json!({"select": "saved.A", "byKey": true}));
    assert_eq!(checked(&app), ["A (3)"]);
    invoke(&mut app, "custom", json!({"delete": "saved.A", "byKey": true}));
    let factory = list(&app).len() - 2;
    assert_eq!(labels(&app)[factory..], ["A (4)", "saved.A (5)"]);
}

/// The New Document dialog remembers a custom ratio by factor and name; the factor still finds it after a rename.
#[test]
fn a_remembered_ratio_is_found_again_after_a_rename() {
    let mut app = app();
    save(&mut app, "Cinema", 1.25);
    let listed = |app: &PhotocraftApp, id: &str| crate::dialogs::new_doc_ui::listed_pixel_aspect(&crate::dialogs::new_doc_ui::custom_pixel_aspects(app), id);
    let before = listed(&app, "custom:1.25:Cinema");
    save(&mut app, "Scope", 1.25);
    assert_eq!(listed(&app, &before), "custom:1.25:Scope");
    invoke(&mut app, "delete", json!({"preset": "saved.Cinema"}));
    assert_ne!(listed(&app, &before), before);
    assert_eq!(listed(&app, &before), listed(&app, "square"));
}
