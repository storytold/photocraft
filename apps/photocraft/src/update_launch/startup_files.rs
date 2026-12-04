//! The one-shot file offer after an authenticated whole-session restart.

use std::{
    io::{BufRead, Write},
    path::Path,
};

use photocraft_automation::security::{LineRead, MAX_REQUEST_BYTES, read_bounded_line};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{Launch, lower_hex, problem};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    launch_nonce: String,
    grant_digest: String,
}

impl Binding {
    pub(super) fn from_recovery(launch: &Launch) -> Result<Self, String> {
        let digest = launch.recovery_grant.as_ref().ok_or("the startup file offer has no committed session binding")?;
        if !lower_hex(&launch.nonce) || !lower_hex(digest) {
            return Err("the startup file offer has an invalid session binding".into());
        }
        Ok(Self { launch_nonce: launch.nonce.clone(), grant_digest: digest.clone() })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    binding: Binding,
    paths: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    binding: Binding,
    offered: usize,
    accepted: usize,
}

pub(super) fn send(binding: Binding, paths: Vec<String>, input: &mut impl BufRead, output: &mut impl Write) -> Result<usize, String> {
    validate_paths(&paths)?;
    let offered = paths.len();
    let offer = Offer { binding, paths };
    write(output, &offer)?;
    let receipt: Receipt = read(input)?.ok_or("the updated editor did not acknowledge the startup file offer")?;
    if receipt.binding != offer.binding || receipt.offered != offered || receipt.accepted > offered {
        return Err("the startup file receipt does not match the authenticated offer".into());
    }
    Ok(receipt.accepted)
}

/// A matching receipt confirms dispatch to the ordinary open path, which can
/// still queue decoding, prompt for more information or focus an existing tab.
pub(super) fn receive(
    binding: &Binding,
    input: &mut impl BufRead,
    output: &mut impl Write,
    dispatch: impl FnOnce(Vec<String>) -> Result<usize, String>,
) -> Result<(), String> {
    let Some(offer): Option<Offer> = read(input)? else { return Ok(()) };
    if &offer.binding != binding {
        return Err("the startup file offer belongs to a different update session".into());
    }
    validate_paths(&offer.paths)?;
    let offered = offer.paths.len();
    let accepted = dispatch(offer.paths)?;
    if accepted > offered {
        return Err("the updated editor returned an invalid startup file count".into());
    }
    write(output, &Receipt { binding: binding.clone(), offered, accepted })
}

pub(super) fn validate_paths(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() || paths.len() > crate::single_instance::MAX_PATHS || paths.iter().any(|path| path.contains('\0') || !Path::new(path).is_absolute()) {
        return Err("the startup file offer contains invalid paths".into());
    }
    Ok(())
}

fn write(output: &mut impl Write, frame: &impl Serialize) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(frame).map_err(|error| error.to_string())?;
    if bytes.len() >= MAX_REQUEST_BYTES {
        return Err("the startup file offer exceeds its transport limit".into());
    }
    bytes.push(b'\n');
    output.write_all(&bytes).and_then(|()| output.flush()).map_err(problem)
}

fn read<T: DeserializeOwned>(input: &mut impl BufRead) -> Result<Option<T>, String> {
    let mut line = String::new();
    match read_bounded_line(input, &mut line).map_err(problem)? {
        LineRead::Eof => Ok(None),
        LineRead::Line if line.ends_with('\n') => serde_json::from_str(&line).map(Some).map_err(|error| error.to_string()),
        _ => Err("the startup file frame was incomplete or too large".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, pipe};

    fn binding() -> Binding {
        Binding { launch_nonce: "12".repeat(32), grant_digest: "ab".repeat(32) }
    }

    #[test]
    fn native_pipe_returns_only_the_exact_startup_files_taken_by_the_editor() {
        let (target_input, mut source_output) = pipe().unwrap();
        let (source_input, mut target_output) = pipe().unwrap();
        let owned = binding();
        let target_binding = owned.clone();
        let first = r"E:\Fixture\one.pcraft".to_owned();
        let second = r"E:\Fixture\two.png".to_owned();
        let paths = vec![first, second];
        let expected = paths.clone();
        let target = std::thread::spawn(move || {
            receive(&target_binding, &mut BufReader::new(target_input), &mut target_output, |received| {
                assert_eq!(received, expected);
                Ok(1)
            })
            .unwrap();
        });
        assert_eq!(send(owned, paths, &mut BufReader::new(source_input), &mut source_output).unwrap(), 1);
        target.join().unwrap();
    }

    #[test]
    fn wrong_grant_or_relative_path_never_reaches_open() {
        let mut wrong = binding();
        wrong.grant_digest = "ac".repeat(32);
        for (binding_offered, path) in [(wrong, r"E:\Fixture\refused.pcraft"), (binding(), "relative.pcraft")] {
            let mut packet = Vec::new();
            write(&mut packet, &Offer { binding: binding_offered, paths: vec![path.into()] }).unwrap();
            assert!(receive(&binding(), &mut Cursor::new(packet), &mut Vec::new(), |_| panic!("refused packet reached open")).is_err());
        }
        assert!(receive(&binding(), &mut Cursor::new([]), &mut Vec::new(), |_| panic!("an empty pipe had files")).is_ok());
    }
}
