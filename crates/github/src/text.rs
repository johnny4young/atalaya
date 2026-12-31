use crate::{Fault, Source, login, nodes, number, part, text, when};
use atalaya_core::{Comment, Detail, Failure, File, Item, Kind};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    io::BufRead,
};

/// Failed checks whose log is read. More than these fail for the same reason.
const LOGS: usize = 3;
/// Caps how much of a single job log is scanned; memory stays bounded to the rolling window.
const LOG_LIMIT: u64 = 128 * 1024 * 1024;

/// The full text of an item, and where each of its pictures can be read right now.
pub fn fetch(
    source: &dyn Source,
    owner: &str,
    repo: &str,
    item: &Item,
    now: i64,
) -> Result<(Detail, HashMap<String, String>), Fault> {
    let place = format!("repos/{owner}/{repo}");
    let mut detail = Detail { as_of: now, ..Detail::default() };
    let mut pictures = HashMap::new();
    match item.kind {
        Kind::Commit => {
            let answer = json(source.rest(&format!("{place}/commits/{}", item.id))?);
            let message = text(&answer, "/commit/message");
            detail.author = match text(&answer, "/author/login") {
                "" => text(&answer, "/commit/author/name").into(),
                login => login.into(),
            };
            detail.body =
                message.split_once('\n').map(|(_, rest)| rest.trim().into()).unwrap_or_default();
            detail.added = number(&answer, "/stats/additions");
            detail.removed = number(&answer, "/stats/deletions");
            detail.files = files(&answer["files"]);
        }
        Kind::Release => {
            let query = format!(
                "{{repository(owner:\"{owner}\",name:\"{repo}\"){{release(tagName:{}){{description descriptionHTML author{{__typename login}}}}}}}}",
                Value::String(item.id.clone())
            );
            let answer = source.graphql(&query)?;
            let release = part(part(&answer, "repository")?, "release")?;
            detail.author = login(&release["author"]);
            detail.body = text(release, "/description").into();
            sources(text(release, "/descriptionHTML"), &mut pictures);
        }
        Kind::Pr | Kind::Issue => {
            const SAID: &str = "author{__typename login} body bodyHTML";
            let (field, more) = match item.kind {
                Kind::Pr => (
                    "pullRequest",
                    format!(
                        "additions deletions reviews(last:40){{nodes{{{SAID} submittedAt}}}} reviewThreads(last:60){{nodes{{path comments(first:20){{nodes{{{SAID} createdAt}}}}}}}} statusCheckRollup{{contexts(first:100){{nodes{{... on CheckRun{{name conclusion databaseId annotations(first:5){{nodes{{path message}}}}}} ... on StatusContext{{context state description}}}}}}}}"
                    ),
                ),
                _ => ("issue", String::new()),
            };
            let query = format!(
                "{{repository(owner:\"{owner}\",name:\"{repo}\"){{it:{field}(number:{}){{{SAID} updatedAt comments(last:80){{nodes{{{SAID} createdAt}}}} {more}}}}}}}",
                item.id
            );
            let answer = source.graphql(&query)?;
            let it = part(part(&answer, "repository")?, "it")?;
            detail.as_of = when(it, "/updatedAt").unwrap_or(now);
            detail.author = login(&it["author"]);
            detail.body = text(it, "/body").into();
            detail.added = number(it, "/additions");
            detail.removed = number(it, "/deletions");
            sources(text(it, "/bodyHTML"), &mut pictures);
            let mut say = |c: &Value, date: &str, path: Option<&str>| {
                let (body, at) = (text(c, "/body"), when(c, date));
                let Some(at) = at.filter(|_| !body.trim().is_empty()) else { return };
                sources(text(c, "/bodyHTML"), &mut pictures);
                let path = path.map(String::from);
                detail.comments.push(Comment {
                    author: login(&c["author"]),
                    at,
                    body: body.into(),
                    path,
                });
            };
            nodes(it, "/comments/nodes").for_each(|c| say(c, "/createdAt", None));
            nodes(it, "/reviews/nodes").for_each(|c| say(c, "/submittedAt", None));
            for thread in nodes(it, "/reviewThreads/nodes") {
                let path = Some(text(thread, "/path"));
                nodes(thread, "/comments/nodes").for_each(|c| say(c, "/createdAt", path));
            }
            detail.comments.sort_by_key(|c| c.at);
            if item.kind == Kind::Pr {
                let path = format!("{place}/pulls/{}/files?per_page=100", item.id);
                detail.files = files(&json(source.rest(&path)?));
                if item.closed.is_none() {
                    detail.failures = failures(source, &place, it);
                }
            }
        }
    }
    Ok((detail, pictures))
}

fn json(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or_default()
}

fn files(list: &Value) -> Vec<File> {
    let one = |f: &Value| File {
        path: text(f, "/filename").into(),
        added: number(f, "/additions"),
        removed: number(f, "/deletions"),
        patch: text(f, "/patch").into(),
    };
    nodes(list, "").map(one).collect()
}

fn failures(source: &dyn Source, place: &str, pr: &Value) -> Vec<Failure> {
    let failed = |c: &&Value| {
        matches!(text(c, "/conclusion"), "FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE")
            || matches!(text(c, "/state"), "FAILURE" | "ERROR")
    };
    let mut logs = 0;
    let one = |check: &Value| {
        let name = match text(check, "/name") {
            "" => text(check, "/context"),
            name => name,
        };
        let job = number(check, "/databaseId");
        let mut notes = vec![];
        if job > 0 && logs < LOGS {
            logs += 1;
            // Checks of other services have no log here, and what they noted is enough.
            let log = source.rest_stream(
                &format!("{place}/actions/jobs/{job}/logs"),
                LOG_LIMIT,
                &cause_in,
            );
            notes.extend(log.ok().flatten());
        }
        if notes.is_empty() {
            let noted = nodes(check, "/annotations/nodes");
            notes.extend(noted.map(|n| format!("{}\n{}", text(n, "/path"), text(n, "/message"))));
            notes.extend(Some(text(check, "/description").to_string()).filter(|d| !d.is_empty()));
        }
        Failure { name: name.into(), notes }
    };
    nodes(pr, "/statusCheckRollup/contexts/nodes").filter(failed).map(one).collect()
}

const BEFORE: usize = 28;
const MAX_LINE: usize = 64 * 1024;
const ERROR_MARK: &[u8] = b"##[error]";

fn read_line_capped(reader: &mut dyn BufRead, out: &mut Vec<u8>, max: usize) -> bool {
    out.clear();
    let (mut saw_any, mut truncated, mut done) = (false, false, false);
    loop {
        let buf = match reader.fill_buf() {
            Ok([]) => break,
            Ok(buf) => buf,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        };
        saw_any = true;
        let (take, part, line_done) = match buf.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, &buf[..pos], true),
            None => (buf.len(), buf, false),
        };
        let room = max.saturating_sub(out.len());
        if part.len() > room {
            truncated = true;
        }
        out.extend_from_slice(&part[..part.len().min(room)]);
        reader.consume(take);
        if line_done {
            done = true;
            break;
        }
    }
    if done && !truncated && out.last() == Some(&b'\r') {
        out.pop();
    }
    saw_any
}

fn clean(line: &str) -> String {
    let line = line.trim_start_matches('\u{feff}');
    let dated = line.len() > 28 && line.as_bytes()[10] == b'T' && line.as_bytes()[4] == b'-';
    let line = if dated { line.split_once(' ').map_or("", |(_, rest)| rest) } else { line };
    let mut out = String::new();
    let mut rest = line;
    while let Some((plain, colour)) = rest.split_once('\u{1b}') {
        out += plain;
        rest = colour.split_once(|c: char| c.is_ascii_alphabetic()).map_or("", |(_, r)| r);
    }
    out + rest
}

/// The lines of a CI log around its first error, without dates or colours.
fn cause_in(reader: &mut dyn BufRead) -> Option<String> {
    let mut before = VecDeque::with_capacity(BEFORE);
    let mut found = Vec::new();
    let mut after = None;
    let mut raw = Vec::new();
    while read_line_capped(reader, &mut raw, MAX_LINE) {
        if let Some(left) = after.as_mut() {
            found.push(std::mem::take(&mut raw));
            *left -= 1;
            if *left == 0 {
                break;
            }
        } else if raw.windows(ERROR_MARK.len()).any(|w| w == ERROR_MARK) {
            found.extend(before.drain(..));
            found.push(std::mem::take(&mut raw));
            after = Some(2);
        } else {
            let recycled = if before.len() == BEFORE { before.pop_front() } else { None };
            let next = std::mem::replace(&mut raw, recycled.unwrap_or_default());
            before.push_back(next);
        }
    }
    after.map(|_| {
        found.iter().map(|b| clean(&String::from_utf8_lossy(b))).collect::<Vec<_>>().join("\n")
    })
}

#[cfg(test)]
fn cause(log: &str) -> Option<String> {
    cause_in(&mut std::io::Cursor::new(log.as_bytes()))
}

/// GitHub's own HTML says where each picture can be read: private ones with a signed address
/// that lasts minutes, and those of other sites through its proxy.
fn sources(html: &str, out: &mut HashMap<String, String>) {
    for tag in html.split("<img ").skip(1) {
        let tag = tag.split('>').next().unwrap_or_default();
        let value = |name: &str| {
            let (_, rest) = tag.split_once(&format!("{name}=\""))?;
            Some(rest.split('"').next()?.replace("&amp;", "&"))
        };
        let canonical = value("data-canonical-src");
        let Some(at) = value(" src").or_else(|| value("src")) else { continue };
        let Some(host) = picture_host(&at) else { continue };
        let file = at.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        // `123-<uuid>.png`, where the text only says `.../assets/<uuid>`.
        // Only GitHub names those files; elsewhere a comment could take the place of a picture.
        if host == "private-user-images.githubusercontent.com"
            && let Some(id) = stem.get(stem.len().saturating_sub(36)..).filter(|id| is_uuid(id))
        {
            out.entry(id.into()).or_insert_with(|| at.clone());
        }
        out.entry(canonical.unwrap_or_else(|| at.clone())).or_insert(at);
    }
}

fn is_uuid(id: &str) -> bool {
    let part = |(n, c): (usize, char)| match n {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    };
    id.len() == 36 && id.chars().enumerate().all(part)
}

/// The host of a picture GitHub serves; none for any other address.
pub(crate) fn picture_host(url: &str) -> Option<String> {
    let uri: ureq::http::Uri = url.parse().ok()?;
    let host = uri.host()?.to_ascii_lowercase();
    // Without a user or a port, what is compared is all there is.
    let plain = uri.authority()?.as_str().eq_ignore_ascii_case(&host);
    let ours = host == "github.com" || host.ends_with(".githubusercontent.com");
    (uri.scheme_str() == Some("https") && plain && ours).then_some(host)
}

/// Where to read a picture of a text, given what `fetch` found.
pub fn picture_source<'a>(url: &str, found: &'a HashMap<String, String>) -> Option<&'a str> {
    let id = url.get(url.len().saturating_sub(36)..).unwrap_or_default();
    found.get(url).or_else(|| found.get(id)).map(String::as_str)
}

/// The name a picture is stored with: the same address always gives the same one.
pub fn picture_file(url: &str) -> String {
    let hash = |seed: u64| {
        url.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
    };
    format!("{:016x}{:016x}", hash(0xcbf2_9ce4_8422_2325), hash(0x9e37_79b9_7f4a_7c15))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_picture_is_found_by_its_id() {
        let id = "0b1c2d3e-0000-4000-8000-123456789abc";
        let html = format!(
            r#"<p><img width="9" src="https://private-user-images.githubusercontent.com/1/2-{id}.png?jwt=a&amp;b=1" alt="x"></p>
            <img src="https://camo.githubusercontent.com/f/6" data-canonical-src="https://example.com/a.png">
            <img src="https://evil.example/p.png">"#
        );
        let mut found = HashMap::new();
        sources(&html, &mut found);
        let at = |url: &str| picture_source(url, &found).map(String::from);
        let private = format!("https://github.com/user-attachments/assets/{id}");
        assert!(at(&private).unwrap().ends_with("?jwt=a&b=1"));
        assert_eq!(
            at("https://example.com/a.png").unwrap(),
            "https://camo.githubusercontent.com/f/6"
        );
        assert_eq!(at("https://evil.example/p.png"), None);
    }

    #[test]
    fn a_comment_cannot_take_the_place_of_a_picture() {
        let id = "0b1c2d3e-0000-4000-8000-123456789abc";
        let theirs = format!(
            r#"<img src="https://raw.githubusercontent.com/x/y/{id}.png">
            <img src="https://private-user-images.githubusercontent.com/9/9-{id}.png?jwt=late">"#
        );
        let ours = format!(
            r#"<img src="https://private-user-images.githubusercontent.com/1/2-{id}.png?jwt=ours">"#
        );
        let mut found = HashMap::new();
        sources(&ours, &mut found);
        sources(&theirs, &mut found);
        assert!(found[id].ends_with("jwt=ours"));
        let mut alone = HashMap::new();
        sources(&theirs[..theirs.find('\n').unwrap()], &mut alone);
        assert_eq!(alone.get(id), None);
    }

    #[test]
    fn pictures_only_come_from_github() {
        for good in ["https://github.com/a.png", "https://camo.githubusercontent.com/f/6?x=1"] {
            assert!(picture_host(good).is_some(), "{good}");
        }
        for bad in [
            "http://github.com/a.png",
            "https://evil.example?.githubusercontent.com/a.png",
            "https://evil.example#.githubusercontent.com/a.png",
            "https://evil.example\\.githubusercontent.com/a.png",
            "https://github.com@evil.example/a.png",
            "https://x@camo.githubusercontent.com/a.png",
            "https://camo.githubusercontent.com:8443/a.png",
            "https://githubusercontent.com.evil.example/a.png",
        ] {
            assert_eq!(picture_host(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_log_is_cut_around_its_error() {
        let mut log = "2026-12-22T10:00:00.0000000Z noise\n".repeat(50);
        log += "2026-12-22T10:00:01.0000000Z \u{1b}[31mexpected 4\u{1b}[0m\n";
        log += "2026-12-22T10:00:01.0000000Z ##[error]Process completed with exit code 1.\nafter\n";
        let cause = cause(&log).unwrap();
        assert_eq!(cause.lines().count(), 30);
        assert!(cause.contains("\nexpected 4\n##[error]Process"));
    }

    struct ScriptedReader {
        chunks: std::collections::VecDeque<Vec<u8>>,
        stop_after: usize,
        reads: usize,
    }

    impl std::io::Read for ScriptedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let data = self.fill_buf()?;
            let n = data.len().min(buf.len());
            buf[..n].copy_from_slice(&data[..n]);
            self.consume(n);
            Ok(n)
        }
    }

    impl BufRead for ScriptedReader {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            if self.reads >= self.stop_after {
                panic!("read past stop_after ({}) chunks", self.stop_after);
            }
            self.reads += 1;
            Ok(self.chunks.front().map_or(&[], Vec::as_slice))
        }
        fn consume(&mut self, amt: usize) {
            let Some(front) = self.chunks.front_mut() else { return };
            front.drain(..amt);
            if front.is_empty() {
                self.chunks.pop_front();
            }
        }
    }

    struct NoiseThenError {
        noise_remaining: u64,
        tail: std::io::Cursor<Vec<u8>>,
        line: Vec<u8>,
    }

    impl std::io::Read for NoiseThenError {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let data = self.fill_buf()?;
            let n = data.len().min(buf.len());
            buf[..n].copy_from_slice(&data[..n]);
            self.consume(n);
            Ok(n)
        }
    }

    impl BufRead for NoiseThenError {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            if self.noise_remaining > 0 {
                let len = self.line.len().min(self.noise_remaining as usize);
                Ok(&self.line[..len])
            } else {
                self.tail.fill_buf()
            }
        }
        fn consume(&mut self, amt: usize) {
            if self.noise_remaining > 0 {
                self.noise_remaining -= amt as u64;
            } else {
                self.tail.consume(amt);
            }
        }
    }

    #[test]
    fn a_log_stops_reading_after_two_trailing_lines() {
        let mut reader = ScriptedReader {
            chunks: [
                b"before\n".to_vec(),
                b"##[error]boom\n".to_vec(),
                b"t1\n".to_vec(),
                b"t2\n".to_vec(),
                b"should-not-read\n".to_vec(),
            ]
            .into_iter()
            .collect(),
            stop_after: 4,
            reads: 0,
        };
        assert_eq!(cause_in(&mut reader).as_deref(), Some("before\n##[error]boom\nt1\nt2"));
    }

    #[test]
    fn a_single_huge_line_is_bounded_and_later_errors_still_match() {
        let mut data = vec![b'x'; MAX_LINE + 10_000];
        data.extend_from_slice(b"\n##[error]real\nafter\n");
        let found = cause_in(&mut std::io::Cursor::new(data)).unwrap();
        let lines: Vec<&str> = found.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].len(), MAX_LINE);
        assert_eq!(lines[1], "##[error]real");
        assert_eq!(lines[2], "after");
    }

    #[test]
    fn a_late_error_past_20_mib_is_still_found() {
        let line = b"noise line padding 0123456789abcdef\n".to_vec();
        let lines = (21 * 1024 * 1024 / line.len()) + 1;
        let mut reader = NoiseThenError {
            noise_remaining: (lines * line.len()) as u64,
            tail: std::io::Cursor::new(b"##[error]late\nt1\nt2\nt3\n".to_vec()),
            line,
        };
        let found = cause_in(&mut reader).unwrap();
        assert!(found.ends_with("##[error]late\nt1\nt2"), "{found}");
    }

    #[test]
    fn a_huge_line_without_error_returns_none() {
        let mut reader = NoiseThenError {
            noise_remaining: 10 * 1024 * 1024,
            tail: std::io::Cursor::new(Vec::new()),
            line: vec![b'a'; 8192],
        };
        assert_eq!(cause_in(&mut reader), None);
    }

    #[test]
    fn cause_handles_crlf_boundary_and_eof_after_error() {
        assert_eq!(
            cause("one\r\n##[error]two\r\nthree\r\n").as_deref(),
            Some("one\n##[error]two\nthree")
        );
        let mut crlf = vec![b'x'; MAX_LINE - 1];
        crlf.extend_from_slice(b"\r\n##[error]two\r\n");
        let found = cause_in(&mut std::io::Cursor::new(crlf)).unwrap();
        let mut lines = found.lines();
        let first = lines.next().unwrap();
        assert_eq!(first.len(), MAX_LINE - 1);
        assert!(!first.ends_with('\r'));
        assert_eq!(lines.next(), Some("##[error]two"));
        assert_eq!(cause("one\n##[error]two").as_deref(), Some("one\n##[error]two"));
        assert_eq!(cause("##[error]only").as_deref(), Some("##[error]only"));
    }
}
