//! The old editor's durable restart locator, valid only before the target writer decision.

use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

use craft::platform::owner_only;
use craft_update::http::sha256_file;
use photocraft_ui_egui::{MAX_SESSION_HANDOFF_BYTES, PhotocraftApp};
use serde::{Deserialize, Serialize};

use super::{
    Ready, SourceRecovery,
    admission::{Publication, directory_name, idle_target_writer, move_without_replace, path_exists, publish_once, read_record},
    lower_hex, pinned_regular_file, problem,
    session_adoption::Adoption,
    session_rehearsal::checkpoint_path,
    source_instance::SourceLease,
    verify_private_directory,
};

const LOCATOR: &str = "source-session-restart.json";
const RETIRED: &str = "source-session-restart.retired.json";
const SCHEMA: u32 = 1;

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    schema: u32,
    launch_directory: String,
    receiver: Ready,
    adoption: Adoption,
}

impl Checkpoint {
    pub(super) fn new(directory: &Path, receiver: &Ready, adoption: &Adoption) -> Result<Self, String> {
        let checkpoint = Self { schema: SCHEMA, launch_directory: directory_name(directory)?.into(), receiver: receiver.clone(), adoption: adoption.clone() };
        checkpoint.validate()?;
        Ok(checkpoint)
    }

    fn validate(&self) -> Result<(), String> {
        let launch = &self.receiver.launch;
        self.adoption.validate(&self.receiver)?;
        if self.schema != SCHEMA
            || launch.recovery_grant.is_some()
            || launch.recovery_launcher_version.is_some()
            || ![&launch.nonce, &launch.source_sha256, &launch.target_sha256, &launch.package_sha256].into_iter().all(|digest| lower_hex(digest))
            || launch.source_sha256 == launch.target_sha256
            || !self.launch_directory.starts_with(&format!(".standby-{}-", &launch.nonce[..32]))
            || self.launch_directory.contains(['/', '\\', ':'])
        {
            return Err("the saved source checkpoint does not name the verified update".into());
        }
        Ok(())
    }

    pub(super) fn publish(&self, directory: &Path) -> Result<(), String> {
        let root = directory.parent().ok_or("the update has no private transaction folder")?;
        let path = checkpoint_path(directory, self.adoption.generation);
        let pinned = pinned_regular_file(&path)?;
        if !(1..=MAX_SESSION_HANDOFF_BYTES as u64).contains(&pinned.metadata().map_err(problem)?.len()) {
            return Err("the frozen editing session exceeds the recovery bound".into());
        }
        match publish_once(&root.join(LOCATOR), self)? {
            Publication::Published => Ok(()),
            Publication::Indeterminate(error) => Err(error),
        }
    }

    pub(super) fn retire(&self, directory: &Path) -> Result<(), String> {
        let root = directory.parent().ok_or("the update has no private transaction folder")?;
        let locator = root.join(LOCATOR);
        if !path_exists(&locator)? {
            return Ok(());
        }
        let stored: Self = read_record(&locator)?;
        if &stored != self {
            return Err("the saved source checkpoint changed before retirement".into());
        }
        move_without_replace(&locator, &directory.join(RETIRED))
    }

    fn read_payload(&self, directory: &Path) -> Result<Vec<u8>, String> {
        let file = pinned_regular_file(&checkpoint_path(directory, self.adoption.generation))?;
        let mut bytes = Vec::new();
        file.take(MAX_SESSION_HANDOFF_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(problem)?;
        if bytes.is_empty() || bytes.len() > MAX_SESSION_HANDOFF_BYTES || blake3::hash(&bytes).to_hex().as_str() != self.adoption.envelope_revision {
            return Err("the old editor's frozen checkpoint is incomplete or has changed".into());
        }
        Ok(bytes)
    }
}

/// Both guards stay held until after the exact A session is attached and the locator retired.
pub(crate) struct SourceResume {
    checkpoint: Checkpoint,
    directory: PathBuf,
    bytes: Vec<u8>,
    _source: SourceLease,
    _target: File,
}

impl SourceResume {
    pub(super) fn load(root: &Path, source: SourceLease) -> Result<Self, String> {
        source.require_update_root(root)?;
        let user = owner_only::current_user_sid().map_err(problem)?;
        verify_private_directory(root, &user)?;
        let target = idle_target_writer(root)?.ok_or("The updated editor is still closing. Retry PhotoCraft once it exits.")?;
        if SourceRecovery::pending(root)? {
            return Err("the updated editor already has a durable decision".into());
        }
        let checkpoint: Checkpoint = read_record(&root.join(LOCATOR))?;
        checkpoint.validate()?;
        let directory = root.join(&checkpoint.launch_directory);
        verify_private_directory(&directory, &user)?;
        let image = std::env::current_exe().map_err(problem)?;
        let _pin = pinned_regular_file(&image)?;
        if sha256_file(&image)? != checkpoint.receiver.launch.source_sha256 {
            return Err("Open the original PhotoCraft version to recover the editing session saved before the update.".into());
        }
        let bytes = checkpoint.read_payload(&directory)?;
        Ok(Self { checkpoint, directory, bytes, _source: source, _target: target })
    }

    pub(crate) fn restore(self, app: &mut PhotocraftApp) -> Result<(), String> {
        let launch = &self.checkpoint.receiver.launch;
        app.restore_precommit_session(&self.bytes, &launch.source_sha256, &launch.target_sha256)?;
        self.checkpoint.retire(&self.directory)?;
        Ok(())
    }
}

pub(super) fn pending(root: &Path) -> Result<bool, String> {
    path_exists(&root.join(LOCATOR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_launch::{Launch, SourceStartup, acquire_target_writer, admission::publish_bytes_once};
    use egui_kittest::Harness;
    use photocraft_ui_egui::Services;
    use serde_json::json;
    use std::fs;

    #[test]
    fn ordinary_startup_restores_the_frozen_source_once_when_no_target_owns_it() {
        let temp = tempfile::tempdir().unwrap();
        let user = owner_only::current_user_sid().unwrap();
        let root = temp.path().join("explicit-update");
        owner_only::create_private_dir(&root, &user).unwrap();
        let launch = Launch {
            nonce: "37".repeat(32),
            source_pid: 11,
            source_created: 12,
            source_sha256: sha256_file(&std::env::current_exe().unwrap()).unwrap(),
            package_sha256: "49".repeat(32),
            target_sha256: "50".repeat(32),
            version: "0.23.2".into(),
            recovery_grant: None,
            recovery_launcher_version: None,
        };
        let ready = Ready { launch, target_pid: 13, target_created: 14 };
        let directory = root.join(format!(".standby-{}-fixture", &ready.launch.nonce[..32]));
        owner_only::create_private_dir(&directory, &user).unwrap();
        let mut harness = Harness::builder().build_eframe(|cc| {
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"name":"Frozen original","width":16,"height":16,"background":"transparent"})).unwrap();
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Services::default())
        });
        harness.run_steps(4);
        let source = harness.state_mut();
        source.session.enable_automatic_handoff_recording();
        let native_bytes = |app: &PhotocraftApp| photocraft_format::save_to_bytes(&app.session.active().unwrap().doc, &Default::default()).unwrap();
        let before = native_bytes(source);
        source.session.execute("paint.bucket", json!({"x":2,"y":2,"color":"#a04340","antiAlias":false})).unwrap();
        let painted = native_bytes(source);
        assert_ne!(before, painted);
        source.session.execute("edit.undo", json!({})).unwrap();

        let bytes = source.export_handoff_checkpoint(&ready.launch.source_sha256, &ready.launch.target_sha256).unwrap();
        let adoption = Adoption {
            launch_nonce: ready.launch.nonce.clone(),
            generation: 1,
            envelope_revision: blake3::hash(&bytes).to_hex().to_string(),
            replay_revision: "61".repeat(32),
            operations: 2,
        };
        let path = checkpoint_path(&directory, adoption.generation);
        assert!(matches!(publish_bytes_once(&path, &bytes), Ok(Publication::Published)));
        let checkpoint = Checkpoint::new(&directory, &ready, &adoption).unwrap();
        checkpoint.publish(&directory).unwrap();

        let busy = acquire_target_writer(&root).unwrap();
        assert!(SourceStartup::prepare_stable_startup(&root).unwrap());
        assert!(SourceStartup::check(&root, true).is_err(), "a live target can still own the next decision");
        drop(busy);

        let committed_name = root.join("session-writer-grant.json");
        fs::write(&committed_name, b"unreadable committed decision").unwrap();
        assert!(SourceStartup::check(&root, true).is_err(), "even an unreadable target decision prevents source recovery");
        assert!(pending(&root).unwrap());
        fs::remove_file(committed_name).unwrap();

        fs::write(&path, b"changed source").unwrap();
        assert!(SourceStartup::check(&root, true).is_err(), "the abandoned checkpoint must match its recorded revision");
        fs::write(&path, &bytes).unwrap();

        let startup = SourceStartup::check(&root, true).unwrap();
        let resume = startup.precommit.unwrap();
        assert!(startup.recovered.is_none());
        assert!(SourceStartup::check(&root, true).is_err(), "the resumed source owns the exclusive registration");
        let mut resumed =
            PhotocraftApp::with_source_recovery_context(egui::Context::default(), photocraft_engine::Session::new(), Services::default(), |app| {
                resume.restore(app)
            })
            .unwrap();
        assert!(!pending(&root).unwrap());
        assert!(directory.join(RETIRED).is_file());
        assert!(path.is_file(), "the original frozen source checkpoint is retained");
        assert_eq!(native_bytes(&resumed), before);
        assert!(resumed.session.active().unwrap().history.can_redo());
        resumed.run("edit.redo", json!({})).unwrap();
        assert_eq!(native_bytes(&resumed), painted);
        assert!(SourceStartup::check(&root, true).unwrap().precommit.is_none(), "another ordinary launch cannot replay a retired source checkpoint");
    }
}
