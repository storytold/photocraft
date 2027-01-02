//! PDF password security in a save's params (#31009): `"pdfOpenPassword"`,
//! `"pdfPermissionsPassword"` and the limits the permissions password sets (`"pdfPrinting"`,
//! `"pdfChanges"`, `"pdfCopy"`, `"pdfScreenReaders"`, `"pdfPlainMetadata"`), and
//! `"pdfEncryption"`.
//!
//! Passwords are secrets: no error text here contains one, and [`journal_params`] takes all these
//! keys out of the journal, also from the saves nested in a Batch's or a script's steps (a
//! script given as text too), so a recorded action, Batch or History never holds them. An
//! inserted or recorded-again action step and a Script Events binding lose them too
//! ([`strip_nested`]). A recorded step saves the PDF without protection.

use photocraft_io::{PdfChanges, PdfEncryption, PdfLimits, PdfPassword, PdfPrinting, PdfSecurity};

use super::{EngineError, Result, Session, Value};

/// Every security key a save takes, the two passwords first.
pub const PDF_SECURITY_KEYS: [&str; 8] =
    ["pdfOpenPassword", "pdfPermissionsPassword", "pdfPrinting", "pdfChanges", "pdfCopy", "pdfScreenReaders", "pdfPlainMetadata", "pdfEncryption"];

/// What a save that protects its PDF warns: the passwords are never recorded.
pub const NOT_RECORDED: &str = "The PDF passwords are not recorded: a recorded step or Batch saves this PDF without protection";

/// The [`PdfSecurity`] in `p` (`None` when it names none of the keys); anything malformed or a
/// security the file can't have is a bad parameter of command `cmd`, whose text never contains
/// a password.
pub fn pdf_security_params(p: &Value, cmd: &str) -> Result<Option<PdfSecurity>> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    if !PDF_SECURITY_KEYS.iter().any(|k| given(k).is_some()) {
        return Ok(None);
    }
    // No text echoes a value: it may be a password typed in the wrong place.
    let password = |k: &str| -> Result<Option<PdfPassword>> {
        match given(k) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(PdfPassword::new(text.as_str()))),
            Some(_) => Err(bad(format!("`{k}` must be a string"))),
        }
    };
    let flag = |k: &str| -> Result<Option<bool>> {
        match given(k) {
            None => Ok(None),
            Some(v) => v.as_bool().map(Some).ok_or_else(|| bad(format!("`{k}` must be true or false"))),
        }
    };
    let choice = |k: &str, ids: &str| -> Result<Option<&str>> {
        match given(k) {
            None => Ok(None),
            Some(v) => v.as_str().map(Some).ok_or_else(|| bad(format!("`{k}` must be {ids}"))),
        }
    };
    let open = password("pdfOpenPassword")?;
    let owner = password("pdfPermissionsPassword")?;
    const PRINTING: &str = "\"none\", \"low\" or \"high\"";
    const CHANGES: &str = "\"none\", \"pages\", \"forms\", \"comments\" or \"all\"";
    const ENCRYPTION: &str = "\"aes256\" or \"rc4-128\"";
    let printing = match choice("pdfPrinting", PRINTING)? {
        None => None,
        Some(id) => Some(PdfPrinting::from_id(id).ok_or_else(|| bad(format!("`pdfPrinting` must be {PRINTING}")))?),
    };
    let changes = match choice("pdfChanges", CHANGES)? {
        None => None,
        Some(id) => Some(PdfChanges::from_id(id).ok_or_else(|| bad(format!("`pdfChanges` must be {CHANGES}")))?),
    };
    let encryption = match choice("pdfEncryption", ENCRYPTION)? {
        None => PdfEncryption::default(),
        Some(id) => PdfEncryption::from_id(id).ok_or_else(|| bad(format!("`pdfEncryption` must be {ENCRYPTION}")))?,
    };
    let copy = flag("pdfCopy")?;
    let screen_readers = flag("pdfScreenReaders")?;
    let plain_metadata = flag("pdfPlainMetadata")?;
    // A limit spelled out at its default limits nothing, so it needs no permissions password.
    let limited = printing.is_some_and(|v| v != PdfPrinting::default())
        || changes.is_some_and(|v| v != PdfChanges::default())
        || copy == Some(true)
        || screen_readers == Some(true)
        || plain_metadata == Some(true);
    // Copying allows what a screen reader reads, so the two can't disagree.
    if copy == Some(true) && screen_readers == Some(false) {
        return Err(bad("`pdfScreenReaders` can't be false while `pdfCopy` is true: copying allows what a screen reader reads".into()));
    }
    // Nothing but defaults and no password: the save is not protected, as the dialog with nothing on.
    if open.is_none() && owner.is_none() && !limited && encryption == PdfEncryption::default() {
        return Ok(None);
    }
    if limited && owner.is_none() {
        return Err(bad("`pdfPrinting`, `pdfChanges`, `pdfCopy`, `pdfScreenReaders` and `pdfPlainMetadata` need a `pdfPermissionsPassword`".into()));
    }
    let limits = PdfLimits {
        printing: printing.unwrap_or_default(),
        changes: changes.unwrap_or_default(),
        copy: copy.unwrap_or(false),
        screen_readers: screen_readers.unwrap_or(false),
        plain_metadata: plain_metadata.unwrap_or(false),
    };
    let security = PdfSecurity { open, permissions: owner.map(|pw| (pw, limits)), encryption };
    match security.problem() {
        Some(problem) => Err(bad(format!("PDF security: {problem}"))),
        None => Ok(Some(security)),
    }
}

/// Removes every security key from `p`.
pub fn strip(p: &mut Value) {
    if let Some(o) = p.as_object_mut() {
        for k in PDF_SECURITY_KEYS {
            o.remove(k);
        }
    }
}

/// Removes every security key from `p` and from each object nested in it: the steps a Batch, a
/// script, an action insert or a Script Events binding carries hold save params too, and so does
/// the text of a script (`"script"`: a JSON action or one `command.id {json}` per line), which is
/// parsed and, when a step in it holds a key, replaced by its steps without them as a JSON array.
/// Whether it removed a password (a key set to null is no password).
pub fn strip_nested(p: &mut Value) -> bool {
    strip_all(p).1
}

/// [`strip_nested`]: whether any security key was removed, whether a password was.
fn strip_all(p: &mut Value) -> (bool, bool) {
    match p {
        Value::Object(o) => {
            let (mut any, mut password) = (false, false);
            for k in PDF_SECURITY_KEYS {
                if let Some(v) = o.remove(k) {
                    any = true;
                    // Only a password is worth a warning: a limit alone protects nothing.
                    password |= !v.is_null() && matches!(k, "pdfOpenPassword" | "pdfPermissionsPassword");
                }
            }
            if let Some(text) = o.get("script").and_then(Value::as_str)
                && let Ok(mut steps) = crate::automate_cmds::parse_script(text)
            {
                let mut in_script = (false, false);
                for (_, params) in &mut steps {
                    let (a, pw) = strip_all(params);
                    in_script = (in_script.0 | a, in_script.1 | pw);
                }
                if in_script.0 {
                    let steps: Vec<Value> = steps.into_iter().map(|(id, params)| Value::Array(vec![Value::String(id), params])).collect();
                    // Browse reads the text as a JSON array of steps, as it read the original.
                    o.insert("script".into(), Value::String(Value::Array(steps).to_string()));
                    any = true;
                    password |= in_script.1;
                }
            }
            // Every nested object is visited, so no `any` that stops at the first.
            for v in o.values_mut() {
                let (a, pw) = strip_all(v);
                any |= a;
                password |= pw;
            }
            (any, password)
        }
        Value::Array(a) => a.iter_mut().fold((false, false), |(any, password), v| {
            let (a, pw) = strip_all(v);
            (any | a, password | pw)
        }),
        _ => (false, false),
    }
}

/// The `run_params` hook: the journal (recorded actions, Batch, History) keeps a save without its
/// PDF passwords and limits, also a save nested in another command's steps or in a script's text.
/// The saved file keeps its protection.
pub(crate) fn journal_params(_: &Session, _id: &str, p: &mut Value) {
    strip_nested(p);
}
