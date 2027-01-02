//! Password security for a saved PDF (#31009): a password to open the file, and a permissions
//! password that limits printing, changes and copying (ISO 32000-1 §7.6.3, the standard security
//! handler). The finished file is encrypted as a whole by craft-pdf's object layer, after the
//! plain PDF writer has produced it, so every part of the file (images, vector text, notes, spot
//! plates) is protected the same way.
//!
//! Passwords are secrets: [`PdfPassword`] never prints them (`Debug` shows `<hidden>`), is never
//! serialized, and overwrites its bytes when dropped. Error texts here never contain them.

use std::fmt;
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::IoError;
use craft_pdf::cos::{Algorithm, NewEncryption};

/// A password, held in memory only.
#[derive(Clone, PartialEq, Eq)]
pub struct PdfPassword(Zeroizing<String>);

impl PdfPassword {
    /// Wraps `text` as a password.
    pub fn new(text: impl Into<String>) -> Self {
        PdfPassword(Zeroizing::new(text.into()))
    }

    /// The password, for the encryption. Never store, record or log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PdfPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// What a reader may print without the permissions password.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PdfPrinting {
    /// No printing.
    #[default]
    None,
    /// Low resolution (150 dpi): printing, but not the faithful high-quality print (bit 12 off).
    LowResolution,
    /// High resolution: printing at full quality.
    HighResolution,
}

impl PdfPrinting {
    pub const ALL: [PdfPrinting; 3] = [PdfPrinting::None, PdfPrinting::LowResolution, PdfPrinting::HighResolution];

    /// The name a save's params take it by (`"pdfPrinting"`).
    pub fn id(self) -> &'static str {
        match self {
            PdfPrinting::None => "none",
            PdfPrinting::LowResolution => "low",
            PdfPrinting::HighResolution => "high",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// What a reader may change without the permissions password.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PdfChanges {
    /// No changes.
    #[default]
    None,
    /// Adding, removing and turning pages.
    Pages,
    /// Form filling and signatures.
    FormFields,
    /// Comments, form filling and signatures.
    Comments,
    /// Every change except taking pages out.
    AnyExceptExtracting,
}

impl PdfChanges {
    pub const ALL: [PdfChanges; 5] = [PdfChanges::None, PdfChanges::Pages, PdfChanges::FormFields, PdfChanges::Comments, PdfChanges::AnyExceptExtracting];

    /// The name a save's params take it by (`"pdfChanges"`).
    pub fn id(self) -> &'static str {
        match self {
            PdfChanges::None => "none",
            PdfChanges::Pages => "pages",
            PdfChanges::FormFields => "forms",
            PdfChanges::Comments => "comments",
            PdfChanges::AnyExceptExtracting => "all",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// The limits a permissions password sets. All off by default: nothing is allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PdfLimits {
    pub printing: PdfPrinting,
    pub changes: PdfChanges,
    /// Copying text, images and other content.
    pub copy: bool,
    /// Text access for screen readers (accessibility extraction).
    pub screen_readers: bool,
    /// Leave the XMP metadata unencrypted, so search tools can read it (AES only here).
    pub plain_metadata: bool,
}

// ISO 32000-1 Table 22, bit n = 1 << (n - 1).
const PRINT: i32 = 1 << 2;
const MODIFY: i32 = 1 << 3;
const COPY: i32 = 1 << 4;
const ANNOTATE: i32 = 1 << 5;
const FILL_FORMS: i32 = 1 << 8;
const ACCESSIBILITY: i32 = 1 << 9;
const ASSEMBLE: i32 = 1 << 10;
const HIGH_QUALITY_PRINT: i32 = 1 << 11;

impl PdfLimits {
    /// The `/P` permission bits these limits allow, before the reserved bits (the writer sets
    /// those). Taken from ISO 32000-1 Table 22; only "nothing allowed" was measured in the
    /// reference (-3904 at 128-bit RC4).
    pub fn permission_bits(&self) -> i32 {
        let printing = match self.printing {
            PdfPrinting::None => 0,
            PdfPrinting::LowResolution => PRINT,
            PdfPrinting::HighResolution => PRINT | HIGH_QUALITY_PRINT,
        };
        let changes = match self.changes {
            PdfChanges::None => 0,
            PdfChanges::Pages => ASSEMBLE,
            PdfChanges::FormFields => FILL_FORMS,
            PdfChanges::Comments => ANNOTATE | FILL_FORMS,
            PdfChanges::AnyExceptExtracting => MODIFY | ANNOTATE | FILL_FORMS | ASSEMBLE,
        };
        // Copying content includes the text a screen reader reads.
        let copy = if self.copy { COPY | ACCESSIBILITY } else { 0 };
        let screen_readers = if self.screen_readers { ACCESSIBILITY } else { 0 };
        printing | changes | copy | screen_readers
    }
}

/// How the file is encrypted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PdfEncryption {
    /// 256-bit AES (`/V 5 /R 6`). The file declares PDF 1.7 with Adobe extension level 8, which
    /// current PDF readers open.
    #[default]
    Aes256,
    /// 128-bit RC4 (`/V 2 /R 3`, PDF 1.4). Weak: RC4 is broken (RFC 7465). Offered for readers
    /// without AES.
    Rc4_128,
}

impl PdfEncryption {
    pub const ALL: [PdfEncryption; 2] = [PdfEncryption::Aes256, PdfEncryption::Rc4_128];

    /// The name a save's params take it by (`"pdfEncryption"`).
    pub fn id(self) -> &'static str {
        match self {
            PdfEncryption::Aes256 => "aes256",
            PdfEncryption::Rc4_128 => "rc4-128",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.id() == id)
    }

    /// The PDF version a file encrypted this way declares.
    pub fn declared_version(self) -> &'static str {
        match self {
            PdfEncryption::Aes256 => "PDF 1.7",
            PdfEncryption::Rc4_128 => "PDF 1.4",
        }
    }

    /// Whether the metadata can stay unencrypted. 128-bit RC4 is written as PDF 1.4 (`/V 2`),
    /// which always encrypts it.
    pub fn can_leave_metadata_plain(self) -> bool {
        self == PdfEncryption::Aes256
    }

    fn algorithm(self) -> Algorithm {
        match self {
            PdfEncryption::Aes256 => Algorithm::Aes256,
            PdfEncryption::Rc4_128 => Algorithm::Rc4_128,
        }
    }
}

/// The security of a saved PDF: an open password, a permissions password with its limits, or
/// both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfSecurity {
    /// The password that opens the file.
    pub open: Option<PdfPassword>,
    /// The password that lifts the limits, with the limits.
    pub permissions: Option<(PdfPassword, PdfLimits)>,
    pub encryption: PdfEncryption,
}

/// Why security can't be written as asked. The texts never contain a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityProblem {
    /// Neither password was given.
    NoPassword,
    /// The open password is empty (or has no characters the encryption keeps).
    EmptyOpenPassword,
    /// The permissions password is empty (or has no characters the encryption keeps).
    EmptyPermissionsPassword,
    /// The two passwords are the same to the file.
    SamePasswords,
    /// Plain metadata was asked for with an encryption that always encrypts it.
    PlainMetadataNeedsAes,
    /// 128-bit RC4 would leave out characters of a password (it keeps PDFDocEncoding only), so the file would open
    /// with part of what was typed.
    Rc4DropsCharacters,
    /// 256-bit AES keeps 127 bytes of a password at most.
    PasswordTooLong,
}

impl SecurityProblem {
    /// The problem in words (English; the dialog shows its own translated texts).
    pub fn message(self) -> &'static str {
        match self {
            SecurityProblem::NoPassword => "choose a password to open the file, a permissions password, or both",
            SecurityProblem::EmptyOpenPassword => "the password to open the file can't be empty",
            SecurityProblem::EmptyPermissionsPassword => "the permissions password can't be empty",
            SecurityProblem::SamePasswords => "the password to open the file and the permissions password must be different",
            SecurityProblem::PlainMetadataNeedsAes => "128-bit RC4 always encrypts the metadata; plain-text metadata needs 256-bit AES",
            SecurityProblem::PasswordTooLong => "256-bit AES keeps at most 127 bytes of a password; choose a shorter one",
            SecurityProblem::Rc4DropsCharacters => "128-bit RC4 keeps at most 32 characters, all from PDFDocEncoding; choose 256-bit AES or another password",
        }
    }
}

impl fmt::Display for SecurityProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl PdfSecurity {
    /// What stops this security from being written, if anything. A password is empty when the
    /// encryption keeps none of its characters (PDFDocEncoding for RC4, SASLprep for AES), and
    /// two passwords are the same when the encryption derives the same bytes from them.
    pub fn problem(&self) -> Option<SecurityProblem> {
        let algorithm = self.encryption.algorithm();
        let empty = algorithm_bytes(algorithm, "");
        let open = self.open.as_ref().map(|pw| algorithm_bytes(algorithm, pw.expose()));
        let owner = self.permissions.as_ref().map(|(pw, _)| algorithm_bytes(algorithm, pw.expose()));
        // RC4 keeps PDFDocEncoding characters only. The bytes are padded to 32, so a character the encryption leaves out
        // is found as the one that gives the bytes of an empty password.
        // RC4 also keeps 32 bytes at most: a longer password would open the file with its first 32.
        let drops = |pw: &PdfPassword| {
            pw.expose().chars().count() > 32 || pw.expose().chars().any(|c| *algorithm_bytes(algorithm, c.encode_utf8(&mut [0; 4])) == *empty)
        };
        let rc4 = self.encryption == PdfEncryption::Rc4_128;
        let too_long = |pw: &PdfPassword| pw.expose().len() > 127;
        if !rc4 && (self.open.as_ref().is_some_and(too_long) || self.permissions.as_ref().is_some_and(|(pw, _)| too_long(pw))) {
            return Some(SecurityProblem::PasswordTooLong);
        }
        let open_drops = self.open.as_ref().is_some_and(drops);
        let owner_drops = self.permissions.as_ref().is_some_and(|(pw, _)| drops(pw));
        if rc4 && (open_drops || owner_drops) {
            return Some(SecurityProblem::Rc4DropsCharacters);
        }
        match (&open, &owner) {
            (None, None) => return Some(SecurityProblem::NoPassword),
            (Some(open), _) if *open == empty => return Some(SecurityProblem::EmptyOpenPassword),
            (_, Some(owner)) if *owner == empty => return Some(SecurityProblem::EmptyPermissionsPassword),
            (Some(open), Some(owner)) if open == owner => return Some(SecurityProblem::SamePasswords),
            _ => {}
        }
        if self.permissions.as_ref().is_some_and(|(_, limits)| limits.plain_metadata) && !self.encryption.can_leave_metadata_plain() {
            return Some(SecurityProblem::PlainMetadataNeedsAes);
        }
        None
    }
}

/// The bytes `algorithm` derives its keys from for `password`, zeroed when dropped.
fn algorithm_bytes(algorithm: Algorithm, password: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(craft_pdf::cos::effective_password(algorithm, password))
}

/// Entropy for one encryption: 32 bytes of key seed and 16 for the owner password of a file that
/// has only an open password.
pub type Entropy = [u8; 48];

/// Fresh entropy from the operating system (the browser's `crypto.getRandomValues` on the web).
/// Never a time- or hash-seeded fallback: a guessable seed would give a guessable key.
fn fresh_entropy() -> Result<Zeroizing<Entropy>, IoError> {
    let mut out = Zeroizing::new([0u8; 48]);
    getrandom::fill(out.as_mut_slice()).map_err(|_| IoError::Unsupported("can't get random bytes to encrypt the PDF; nothing was written".into()))?;
    Ok(out)
}

/// `bytes`, a finished PDF, encrypted with `security` and written again in full.
pub fn protect(bytes: Vec<u8>, security: &PdfSecurity) -> Result<Vec<u8>, IoError> {
    let entropy = fresh_entropy()?;
    protect_with_entropy(bytes, security, &entropy)
}

/// [`protect`] with the given entropy, so tests get the same file every time. Not public: only
/// [`protect`], with fresh entropy, may be called from another crate.
pub(crate) fn protect_with_entropy(bytes: Vec<u8>, security: &PdfSecurity, entropy: &Entropy) -> Result<Vec<u8>, IoError> {
    if let Some(problem) = security.problem() {
        return Err(IoError::Unsupported(format!("PDF security: {problem}; nothing was written")));
    }
    // The encryption reads the file into a second document and writes it out again.
    let need = (bytes.len() as u64).saturating_mul(3);
    if photocraft_raster::headroom::ensure(need).is_err() {
        return Err(IoError::OutOfMemory("not enough memory to encrypt the PDF; nothing was written".into()));
    }
    let failed = |e: craft_pdf::cos::CosError| IoError::Unsupported(format!("the PDF could not be encrypted ({e}); nothing was written"));
    let mut doc = craft_pdf::cos::Document::open(Arc::new(bytes)).map_err(failed)?;
    let mut seed = Zeroizing::new([0u8; 32]);
    let mut owner_seed = Zeroizing::new([0u8; 16]);
    let (head, tail) = entropy.split_at(32);
    seed.copy_from_slice(head);
    owner_seed.copy_from_slice(tail);
    // Without a permissions password nobody gets owner rights: the owner password is random and
    // never shown. (Left empty, an RC4 file would take the open password as its owner password.)
    let random_owner = Zeroizing::new(owner_seed.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let (owner, permissions, plain_metadata) = match &security.permissions {
        Some((pw, limits)) => (pw.expose(), limits.permission_bits(), limits.plain_metadata),
        None => (random_owner.as_str(), -1, false),
    };
    let params = NewEncryption {
        algorithm: security.encryption.algorithm(),
        user_password: security.open.as_ref().map_or("", PdfPassword::expose),
        owner_password: owner,
        permissions,
        encrypt_metadata: !plain_metadata,
        seed: *seed,
    };
    match security.encryption {
        PdfEncryption::Aes256 => doc.set_encryption(&params),
        // RC4 is refused by `set_encryption`; the dialog names it weak.
        PdfEncryption::Rc4_128 => doc.set_encryption_legacy(&params),
    }
    .map_err(failed)?;
    // A classic cross-reference table, as the plain writer writes.
    let options = craft_pdf::cos::SaveOptions { object_streams: false, ..Default::default() };
    craft_pdf::cos::write_full(&doc, &options).map_err(failed)
}
