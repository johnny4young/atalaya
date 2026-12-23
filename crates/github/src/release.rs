use crate::{Fault, Source, text};
use serde_json::Value;

/// Where Atalaya itself lives.
pub const REPO: &str = "johnny4young/atalaya";

/// The version published after this one, if there is any.
pub fn newer(source: &dyn Source, current: &str) -> Result<Option<String>, Fault> {
    let answer = match source.rest(&format!("repos/{REPO}/releases/latest")) {
        Err(Fault::Gone) => return Ok(None),
        answer => answer?,
    };
    let answer: Value = serde_json::from_str(&answer).unwrap_or_default();
    Ok(after(text(&answer, "/tag_name"), current))
}

/// Only numbers get through, because the version ends in a command to paste.
fn after(tag: &str, current: &str) -> Option<String> {
    let numbers = |version: &str| -> Option<[u32; 3]> {
        let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
        parts?.try_into().ok()
    };
    let last = numbers(tag.strip_prefix('v')?)?;
    let (stable, preview) = current.split_once('-').map_or((current, false), |(v, _)| (v, true));
    let mine = numbers(stable)?;
    let [a, b, c] = last;
    (last > mine || (last == mine && preview)).then(|| format!("{a}.{b}.{c}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_later_version_is_new() {
        assert_eq!(after("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(after("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(after("v0.1.0", "0.1.0"), None);
        assert_eq!(after("v0.1.0", "0.2.0"), None);
        assert_eq!(after("v0.1.0", "0.1.0-rc.1").as_deref(), Some("0.1.0"));
    }

    #[test]
    fn a_tag_that_is_not_a_version_is_ignored() {
        for tag in ["", "0.2.0", "v0.2", "v0.2.0; rm -rf ~", "v0.2.0-rc.1", "nightly"] {
            assert_eq!(after(tag, "0.1.0"), None, "{tag}");
        }
    }
}
