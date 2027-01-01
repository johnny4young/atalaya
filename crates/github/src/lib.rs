//! What the board knows from GitHub. It only reads, and always through the user's own `gh`,
//! so the app never sees a token.

mod gh;
mod release;
mod repos;
mod store;
mod sync;
mod text;

pub use gh::{
    Door, Fault, Gh, GhDoor, Install, NEEDED, Seek, Source, access, first, install, log_in,
};
pub use release::{REPO, newer};
pub use repos::{Listed, active, list};
pub use store::{Home, Own, Pick, Settings, Store};
pub use sync::{Mark, Report, Saved, arrange, refresh};
pub use text::{fetch, picture_file, picture_source};

use atalaya_core::epoch;
use serde_json::Value;

fn text<'a>(node: &'a Value, path: &str) -> &'a str {
    node.pointer(path).and_then(Value::as_str).unwrap_or_default()
}

/// Quotes a string for a GraphQL double-quoted string literal.
fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("string serializes")
}

fn number(node: &Value, path: &str) -> usize {
    node.pointer(path).and_then(Value::as_u64).unwrap_or_default() as usize
}

/// GitHub leaves as null what it could not answer. That is not an empty list.
fn incomplete() -> Fault {
    Fault::Other("GitHub left part of the answer out".into())
}

/// One part of an answer, or why it did not come.
fn part<'a>(answer: &'a Value, name: &str) -> Result<&'a Value, Fault> {
    match &answer[name] {
        Value::Null => Err(Fault::Gone),
        Value::String(why) if crate::gh::is_sso(why) => Err(Fault::Sso),
        Value::String(why) => Err(Fault::Other(why.clone())),
        part => Ok(part),
    }
}

fn when(node: &Value, path: &str) -> Option<i64> {
    epoch(text(node, path))
}

fn nodes<'a>(node: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    node.pointer(path).and_then(Value::as_array).into_iter().flatten().filter(|n| !n.is_null())
}

/// Bots end in `[bot]`, as in the rest of GitHub; deleted accounts are `ghost`.
fn login(author: &Value) -> String {
    let name = text(author, "/login");
    match name {
        "" => "ghost".into(),
        _ if text(author, "/__typename") == "Bot" && !name.ends_with("[bot]") => {
            format!("{name}[bot]")
        }
        _ => name.into(),
    }
}
