//! A proof setup with a built-in profile reads no file, so automation may set it.

use super::{authorize_desktop_engine_step, authorize_engine_step};
use photocraft_engine::color_cmds::ColorExt;

#[test]
fn proof_setup_runs_under_automation_but_never_reads_a_profile_file() {
    let outside = tempfile::Builder::new().prefix("photocraft-proof-setup-").tempdir().unwrap();
    let path = outside.path().join("cmyk.icc");
    std::fs::write(&path, craft_cms::Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let path = path.to_string_lossy().into_owned();

    for gate in [authorize_engine_step, authorize_desktop_engine_step] {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", serde_json::json!({"width": 16, "height": 16, "profile": "srgb"})).unwrap();
        session.authorize = Some(gate);
        let setup_name = |session: &photocraft_engine::Session| session.color().proof(session.active().unwrap().doc.id).setup.name;

        // While the working space is a built-in profile, asking for it reads nothing.
        session.execute("view.proofSetup", serde_json::json!({})).unwrap();
        session.execute("view.proofSetup", serde_json::json!({"profile": "srgb"})).unwrap();
        assert_eq!(setup_name(&session), "srgb");
        // Every built-in profile is accepted, with any options.
        for builtin in craft_cms::Builtin::ALL {
            let params = serde_json::json!({"profile": builtin.id(), "intent": "perceptual", "bpc": false, "simulatePaper": true});
            session.execute("view.proofSetup", params).unwrap();
            let setup = session.color().proof(session.active().unwrap().doc.id).setup;
            assert_eq!((setup.name.as_str(), setup.intent.id(), setup.bpc, setup.simulate_paper), (builtin.id(), "perceptual", false, true));
        }
        session.execute("view.proofSetup", serde_json::json!({"profile": "srgb"})).unwrap();

        session.color_mut().settings.working_cmyk = path.clone();
        for params in [serde_json::json!({}), serde_json::json!({"profile": "working-cmyk"}), serde_json::json!({"profile": "working"})] {
            let error = session.execute("view.proofSetup", params.clone()).unwrap_err().to_string();
            assert!(error.contains("profile file"), "{params}: {error}");
        }
        assert!(session.execute("view.proofSetup", serde_json::json!({"profile": path})).is_err());
        assert_eq!(setup_name(&session), "srgb", "a refused command leaves the setup alone");
        session.execute("view.proofSetup", serde_json::json!({"profile": "coated-cmyk"})).unwrap();
        assert_eq!(setup_name(&session), "coated-cmyk");

        // Without automation the working space file is still used.
        session.authorize = None;
        session.execute("view.proofSetup", serde_json::json!({})).unwrap();
        assert_eq!(setup_name(&session), "working-cmyk");
    }
}

#[test]
fn plate_proofs_never_read_a_working_cmyk_profile_file_under_automation() {
    let outside = tempfile::Builder::new().prefix("photocraft-proof-plate-").tempdir().unwrap();
    let path = outside.path().join("cmyk.icc");
    // A profile other than the built-in default, so that reading the file shows.
    std::fs::write(&path, craft_cms::Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let path = path.to_string_lossy().into_owned();
    let builtin = craft_cms::Builtin::CoatedCmyk.profile().description.clone();
    assert_ne!(builtin, craft_cms::Builtin::CoatedFogra39.profile().description);

    for gate in [authorize_engine_step, authorize_desktop_engine_step] {
        for with_document in [false, true] {
            let mut session = photocraft_engine::Session::new();
            if with_document {
                session.execute("file.new", serde_json::json!({"width": 16, "height": 16, "profile": "srgb"})).unwrap();
            }
            session.authorize = Some(gate);
            session.color_mut().settings.working_cmyk = path.clone();
            // The plate commands run, with the built-in profile standing in for the file they may not read.
            for id in ["view.proofSetup.workingCyanPlate", "view.proofSetup.workingBlackPlate", "view.proofSetup.workingCmyPlate"] {
                let reply = session.execute(id, serde_json::json!({})).unwrap();
                assert_eq!(reply["profile"], serde_json::json!(builtin), "{id}: {reply}");
            }

            // Without automation the working space file is read.
            session.authorize = None;
            let reply = session.execute("view.proofSetup.workingCyanPlate", serde_json::json!({})).unwrap();
            assert_ne!(reply["profile"], serde_json::json!(builtin), "{reply}");
        }
    }
}

#[test]
fn a_new_document_keeps_the_chosen_proof_kind_while_the_working_cmyk_is_a_profile_file() {
    let outside = tempfile::Builder::new().prefix("photocraft-proof-kind-").tempdir().unwrap();
    let path = outside.path().join("cmyk.icc");
    std::fs::write(&path, craft_cms::Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let path = path.to_string_lossy().into_owned();
    let builtin = craft_cms::Builtin::CoatedCmyk.profile().description.clone();

    for gate in [authorize_engine_step, authorize_desktop_engine_step] {
        for (cmd, kind) in [
            ("view.proofSetup.workingCyanPlate", photocraft_engine::proof_sim::ProofKind::Plate(0)),
            ("view.proofSetup.colorBlindnessProtanopia", photocraft_engine::proof_sim::ProofKind::Protanopia),
            ("view.proofSetup.legacyMacintoshRgb", photocraft_engine::proof_sim::ProofKind::LegacyMacintoshRgb),
        ] {
            let mut session = photocraft_engine::Session::new();
            session.authorize = Some(gate);
            session.color_mut().settings.working_cmyk = path.clone();
            session.execute(cmd, serde_json::json!({})).unwrap();
            session.execute("file.new", serde_json::json!({"width": 16, "height": 16, "profile": "srgb"})).unwrap();
            let id = session.active().unwrap().doc.id;
            session.execute("view.proofColors", serde_json::json!({"on": true})).unwrap();
            let proof = session.color().proof(id);
            assert!(proof.enabled, "{cmd}");
            assert_eq!(proof.setup.kind, kind, "{cmd}");
            assert_eq!(proof.setup.profile.description, builtin, "{cmd}: the file is not read");
        }
    }
}

#[test]
fn choosing_a_proof_kind_keeps_the_chosen_options_while_the_working_cmyk_is_a_profile_file() {
    let outside = tempfile::Builder::new().prefix("photocraft-proof-options-").tempdir().unwrap();
    let path = outside.path().join("cmyk.icc");
    std::fs::write(&path, craft_cms::Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let path = path.to_string_lossy().into_owned();

    for gate in [authorize_engine_step, authorize_desktop_engine_step] {
        let mut session = photocraft_engine::Session::new();
        session.authorize = Some(gate);
        // Chosen while the working CMYK is built in; the setting becomes a file afterwards.
        session
            .execute("view.proofSetup", serde_json::json!({"profile": "working-cmyk", "intent": "perceptual", "bpc": false, "simulatePaper": true}))
            .unwrap();
        session.color_mut().settings.working_cmyk = path.clone();
        session.execute("view.proofSetup.workingCyanPlate", serde_json::json!({})).unwrap();
        session.execute("view.proofSetup.legacyMacintoshRgb", serde_json::json!({})).unwrap();
        let setup = session.color().default_proof();
        assert_eq!(setup.kind, photocraft_engine::proof_sim::ProofKind::LegacyMacintoshRgb);
        assert_eq!((setup.intent.id(), setup.bpc, setup.simulate_paper), ("perceptual", false, true));
    }
}
