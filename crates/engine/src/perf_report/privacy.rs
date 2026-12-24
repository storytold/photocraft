//! Taking this account's names out of a report's texts.

use serde_json::Value;

/// What stands where a name was.
pub const REMOVED: &str = "<removed>";

/// Names shorter than this are left alone: they would match inside ordinary words.
const SHORTEST: usize = 3;

/// The texts that identify this account and machine.
#[derive(Clone, Debug, Default)]
pub struct Identity {
    /// Longest first, so a home folder goes before the user name inside it.
    names: Vec<String>,
}

impl Identity {
    /// An identity of the given names.
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let mut names: Vec<String> = names.into_iter().map(|n| n.trim().to_lowercase()).filter(|n| n.chars().count() >= SHORTEST).collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names.dedup();
        Self { names }
    }

    /// This process's account: its home folder, user name and host name, as the environment gives
    /// them, and the host name file on Linux.
    pub fn current() -> Self {
        let vars = ["USERPROFILE", "HOME", "USERNAME", "USER", "LOGNAME", "COMPUTERNAME", "HOSTNAME", "USERDOMAIN"];
        let mut names: Vec<String> = vars.iter().filter_map(|v| std::env::var(v).ok()).collect();
        if cfg!(target_os = "linux") {
            names.extend(std::fs::read_to_string("/etc/hostname").ok());
        }
        Self::new(names)
    }

    /// Replaces every one of the names in every text of `value`, keys included, and whole texts
    /// that hold a file path.
    pub fn scrub(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.clean(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.scrub(item)),
            Value::Object(map) => {
                *map = std::mem::take(map)
                    .into_iter()
                    .map(|(key, mut item)| {
                        self.scrub(&mut item);
                        (self.clean(&key), item)
                    })
                    .collect();
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    fn clean(&self, text: &str) -> String {
        if holds_path(text) {
            return REMOVED.to_owned();
        }
        let mut out = text.to_owned();
        for name in &self.names {
            out = replace_word(&out, name);
        }
        out
    }
}

/// Whether some word of `text` is an absolute path (`C:\…`, `\\server\…`, `/home/…`, `~/…`).
fn holds_path(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ',' | '=')).any(|word| {
        let mut chars = word.chars();
        let drive = matches!((chars.next(), chars.next(), chars.next()), (Some(d), Some(':'), Some('\\' | '/')) if d.is_ascii_alphabetic());
        let rooted = word.strip_prefix('/').is_some_and(|rest| rest.contains('/') || rest.chars().next().is_some_and(char::is_alphabetic));
        drive || rooted || word.starts_with("\\\\") || word.starts_with("~/") || word.starts_with("file:")
    })
}

/// `text` with each occurrence of the lowercase `name` that stands as a word of its own, in any
/// case, replaced.
fn replace_word(text: &str, name: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let matches_at = |at: usize| {
        let word = |i: usize| chars.get(i).is_some_and(|c| c.is_alphanumeric());
        name.iter().enumerate().all(|(k, n)| chars.get(at + k).is_some_and(|c| c.to_lowercase().eq(std::iter::once(*n)) || c == n))
            && !(at > 0 && word(at - 1))
            && !word(at + name.len())
    };
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    while let Some(c) = chars.get(i) {
        if matches_at(i) {
            out.push_str(REMOVED);
            i += name.len();
        } else {
            out.push(*c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_and_paths_go_and_driver_texts_stay() {
        let identity = Identity::new(["/home/ada".into(), "ada".into(), "ADA-LAPTOP".into(), "x".into()]);
        let mut value = json!({
            "driver": "Mesa 24.1 / LLVM 17 (radv)",
            "note": "Ada's build on ada-laptop",
            "path": "loaded C:\\Users\\Someone Else\\brushes.abr",
            "unix": "log at /var/tmp/x",
            "nested": [{"ada": "canada"}],
        });
        identity.scrub(&mut value);
        assert_eq!(value["driver"], "Mesa 24.1 / LLVM 17 (radv)");
        assert_eq!(value["path"], REMOVED);
        assert_eq!(value["unix"], REMOVED);
        assert_eq!(value["nested"][0][REMOVED], "canada", "a name inside another word is no name");
        assert!(!value["note"].as_str().unwrap().to_lowercase().contains("ada"), "{value}");
    }
}
