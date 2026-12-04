//! A retained draft editor gets a fresh private profile after an authenticated clean close.
//! An interruption before clean close uses that same profile's current recovery data.

use std::path::{Path, PathBuf};

use craft::platform::owner_only;
use serde::{Deserialize, Serialize};

use super::admission::{path_exists, read_record};
use super::{bootstrap_frame, lower_hex, problem};

const HEAD_NAME: &str = "draft-profile-current.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Head {
    grant_digest: String,
    nonce: String,
}

pub(super) struct DraftProfile {
    nonce: Option<String>,
}

impl DraftProfile {
    pub(super) fn current(directory: &Path, grant_digest: &str, keeps_default: bool) -> Result<Self, String> {
        let path = directory.join(HEAD_NAME);
        if !keeps_default || !path_exists(&path)? {
            return Ok(Self { nonce: None });
        }
        let head: Head = read_record(&path)?;
        if head.grant_digest != grant_digest || !lower_hex(&head.nonce) {
            return Err("the current draft profile does not match the durable update grant".into());
        }
        Ok(Self { nonce: Some(head.nonce) })
    }

    pub(super) fn nonce(&self) -> Option<&str> {
        self.nonce.as_deref()
    }

    pub(super) fn path(&self, directory: &Path) -> PathBuf {
        self.nonce.as_ref().map_or_else(|| directory.join("profile"), |nonce| directory.join(format!("profile-{nonce}")))
    }

    pub(super) fn close_path(&self, directory: &Path, original: &str) -> PathBuf {
        self.nonce.as_ref().map_or_else(|| directory.join(original), |nonce| directory.join(format!("draft-close-{nonce}.json")))
    }

    pub(super) fn recovery_digest(&self, grant_digest: &str) -> String {
        let Some(nonce) = &self.nonce else { return grant_digest.to_owned() };
        let mut hash = blake3::Hasher::new();
        hash.update(b"photocraft-draft-profile-v1");
        hash.update(grant_digest.as_bytes());
        hash.update(nonce.as_bytes());
        hash.finalize().to_hex().to_string()
    }

    /// The caller holds the target writer lock and has authenticated the current close.
    /// Commit a fresh profile only after its owner-only directory exists.
    pub(super) fn open_next(directory: &Path, grant_digest: &str, user: &str) -> Result<Self, String> {
        let nonce = photocraft_automation::security::generate_token().map_err(|error| error.to_string())?;
        let profile = Self { nonce: Some(nonce.clone()) };
        owner_only::create_private_dir(&profile.path(directory), user).map_err(problem)?;
        let record = bootstrap_frame(&Head { grant_digest: grant_digest.to_owned(), nonce })?;
        photocraft_format::atomic_write_no_follow(&directory.join(HEAD_NAME), &record).map_err(problem)?;
        Ok(profile)
    }
}
