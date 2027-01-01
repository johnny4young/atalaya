//! GitHub's own Markdown habits, rewritten as plain Markdown that any renderer draws.

/// Address given to pictures so a click opens them in place.
pub const ZOOM: &str = "zoom:";

#[derive(Debug, PartialEq)]
pub enum Block {
    Text(String),
    /// A `<details>` section.
    Fold {
        title: String,
        open: bool,
        inner: Vec<Block>,
    },
}

/// Splits `source` into text and folding sections. `home` is the `owner/repo` that `#12` means.
/// Comments keep their line breaks on GitHub; commit messages (`breaks: false`) are wrapped by hand.
pub fn blocks(source: &str, home: &str, breaks: bool) -> Vec<Block> {
    let source = source.replace("\r\n", "\n");
    let clean = without_comments(&source);
    let mut open: Vec<(String, bool, Vec<Block>)> = vec![];
    let mut out: Vec<Block> = vec![];
    let mut text = String::new();
    let mut fence: Option<(char, usize)> = None;

    fn flush(text: &mut String, to: &mut Vec<Block>) {
        if !text.trim().is_empty() {
            to.push(Block::Text(std::mem::take(text)));
        }
        text.clear();
    }

    let mut lines = clean.lines().peekable();
    while let Some(line) = lines.next() {
        let inside = fence.is_some();
        fence = after(line, fence);
        if inside || fence.is_some() {
            text += line;
            text.push('\n');
            continue;
        }
        let mut rest = line;
        let mut folded = false;
        while let Some((at, tag)) = next_tag(rest) {
            folded = true;
            text += &inline(&rest[..at], home);
            let end = rest[at..].find('>').map_or(rest.len(), |n| at + n + 1);
            match tag {
                Tag::Open => {
                    let to = open.last_mut().map_or(&mut out, |o| &mut o.2);
                    flush(&mut text, to);
                    let is_open = rest[at..end].contains(" open");
                    open.push((String::new(), is_open, vec![]));
                    rest = &rest[end..];
                }
                Tag::Close => {
                    // A stray closing tag closes nothing.
                    if let Some((title, is_open, mut inner)) = open.pop() {
                        flush(&mut text, &mut inner);
                        let to = open.last_mut().map_or(&mut out, |o| &mut o.2);
                        to.push(Block::Fold { title, open: is_open, inner });
                    }
                    rest = &rest[end..];
                }
                Tag::Summary => {
                    let mut title = rest[end..].to_string();
                    while !title.to_ascii_lowercase().contains("</summary>") {
                        let Some(next) = lines.next() else { break };
                        title.push(' ');
                        title += next;
                    }
                    let close = title.to_ascii_lowercase().find("</summary>");
                    let tail = close.map_or(0, |c| title.len() - c - "</summary>".len());
                    let label = plain(&title[..close.unwrap_or(title.len())]);
                    match open.last_mut() {
                        Some(fold) => fold.0 = label,
                        None => text += &label,
                    }
                    // What follows the title starts the content.
                    text += &inline(&title[title.len() - tail..], home);
                    rest = "";
                }
            }
        }
        text += &inline(rest, home);
        let more = lines.peek().is_some_and(|next| !next.trim().is_empty());
        if breaks && more && !folded && !rest.trim().is_empty() && !rest.trim_end().ends_with('>') {
            text += "  ";
        }
        text.push('\n');
    }
    // A section nobody closed still shows what it holds.
    while let Some((title, is_open, mut inner)) = open.pop() {
        flush(&mut text, &mut inner);
        let to = open.last_mut().map_or(&mut out, |o| &mut o.2);
        to.push(Block::Fold { title, open: is_open, inner });
    }
    flush(&mut text, &mut out);
    out
}

/// Pictures in reading order.
pub fn images(blocks: &[Block]) -> Vec<String> {
    let mut out = vec![];
    for block in blocks {
        match block {
            Block::Fold { inner, .. } => out.extend(images(inner)),
            Block::Text(text) => {
                for (at, _) in text.match_indices(ZOOM) {
                    let url = &text[at + ZOOM.len()..];
                    let end = url.find([')', '"', '>']).unwrap_or(url.len());
                    out.push(url[..end].to_string());
                }
            }
        }
    }
    out
}

/// The fence that is open after `line`.
fn after(line: &str, fence: Option<(char, usize)>) -> Option<(char, usize)> {
    let start = line.trim_start_matches([' ', '>', '\t']);
    let Some(mark) = start.chars().next().filter(|c| matches!(c, '`' | '~')) else { return fence };
    let size = start.chars().take_while(|c| *c == mark).count();
    match fence {
        Some((open, least)) => {
            let closes = mark == open && size >= least && start[size..].trim().is_empty();
            if closes { None } else { fence }
        }
        None if size >= 3 && !(mark == '`' && start[size..].contains('`')) => Some((mark, size)),
        None => None,
    }
}

enum Tag {
    Open,
    Close,
    Summary,
}

fn next_tag(line: &str) -> Option<(usize, Tag)> {
    let mut code = false;
    for (at, c) in line.char_indices() {
        match c {
            '`' => code = !code,
            '<' if !code => {
                let rest = &line.as_bytes()[at..];
                let is = |tag: &str| {
                    rest.get(..tag.len()).is_some_and(|r| r.eq_ignore_ascii_case(tag.as_bytes()))
                        && rest.get(tag.len()).is_none_or(|c| matches!(c, b'>' | b' '))
                };
                if is("<details") {
                    return Some((at, Tag::Open));
                }
                if is("</details") {
                    return Some((at, Tag::Close));
                }
                if is("<summary") {
                    return Some((at, Tag::Summary));
                }
            }
            _ => {}
        }
    }
    None
}

/// Text without tags nor the marks of bold, italics and code.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            '*' | '`' => {}
            c if !tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut fence = None;
    let mut hidden = false;
    for line in source.split_inclusive('\n') {
        let mut rest = line;
        if !hidden {
            let inside = fence.is_some();
            fence = after(line, fence);
            if inside || fence.is_some() {
                out += line;
                continue;
            }
        }
        loop {
            let mark = if hidden { "-->" } else { "<!--" };
            // An odd number of backticks before it means it is inside code.
            let found = rest
                .find(mark)
                .filter(|&at| hidden || rest[..at].bytes().filter(|b| *b == b'`').count() % 2 == 0);
            let Some(at) = found else { break };
            if !hidden {
                out += &rest[..at];
            }
            rest = &rest[at + mark.len()..];
            hidden = !hidden;
        }
        if !hidden {
            out += rest;
        } else if line.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Rewrites one line outside a code block.
fn inline(line: &str, home: &str) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let before = out.chars().next_back();
        let used = match c {
            '\\' => c.len_utf8() + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => {
                let size = rest.bytes().take_while(|b| *b == b'`').count();
                let ticks = &rest[..size];
                rest[size..].find(ticks).map_or(size, |n| size + n + size)
            }
            // The renderer reads a pair of dollars as a formula it cannot draw.
            '$' => {
                out.push('\\');
                1
            }
            '<' => match tag(rest, &mut out) {
                Some(used) => {
                    rest = &rest[used..];
                    continue;
                }
                None => 1,
            },
            '!' | '[' => match link(rest) {
                Some((used, image)) => {
                    match image {
                        Some((image, url)) => out += &format!("[{image}]({ZOOM}{url})"),
                        None => out += &rest[..used],
                    }
                    rest = &rest[used..];
                    continue;
                }
                None => 1,
            },
            'h' if !before.is_some_and(is_word)
                && (rest.starts_with("https://") || rest.starts_with("http://")) =>
            {
                let end = rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len());
                let mut url =
                    rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
                while url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
                    url = &url[..url.len() - 1];
                }
                let used = url.len();
                match crate::issue_in(url) {
                    Some((owner, repo, id)) if format!("{owner}/{repo}") == home => {
                        out += &format!("[#{id}]({url})");
                    }
                    Some((owner, repo, id)) => out += &format!("[{owner}/{repo}#{id}]({url})"),
                    None => out += url,
                }
                rest = &rest[used..];
                continue;
            }
            '#' => {
                let digits = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
                let ends = !rest[1 + digits..].starts_with(is_word);
                let name = out.rfind(|c: char| !(is_word(c) || matches!(c, '-' | '.' | '/')));
                let name = name.map_or(0, |at| at + out[at..].chars().next().unwrap().len_utf8());
                let place = out[name..].to_string();
                let other = place.split('/').filter(|p| !p.is_empty()).count() == 2;
                let entity = before == Some('&');
                if digits > 0 && ends && !entity && (place.is_empty() || other) {
                    let id = &rest[1..1 + digits];
                    let repo = if other { place.as_str() } else { home };
                    out.truncate(name);
                    out += &format!("[{place}#{id}](https://github.com/{repo}/issues/{id})");
                    rest = &rest[1 + digits..];
                    continue;
                }
                1
            }
            c => c.len_utf8(),
        };
        out += &rest[..used];
        rest = &rest[used..];
    }
    out
}

/// An HTML tag is copied as it is; a picture becomes clickable.
fn tag(text: &str, out: &mut String) -> Option<usize> {
    let next = text[1..].chars().next()?;
    if !(next.is_ascii_alphabetic() || next == '/') {
        return None;
    }
    let end = text.find('>')? + 1;
    let head = text[..end].to_ascii_lowercase();
    let picture = |html: &str| {
        let low = html.to_ascii_lowercase();
        let at = low.find("<img")?;
        let (html, low) = (&html[at..], &low[at..]);
        let src = low
            .match_indices("src=")
            .find(|&(i, _)| {
                let before = low.as_bytes()[i - 1];
                before.is_ascii_whitespace() || matches!(before, b'"' | b'\'' | b'/')
            })
            .map(|(i, _)| i + 4)?;
        let quote = html[src..].chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let url = &html[src + 1..];
        Some(url[..url.find(quote)?].to_string())
    };
    if head.starts_with("<img") {
        match picture(&text[..end]) {
            Some(url) => *out += &format!("<a href=\"{ZOOM}{url}\">{}</a>", &text[..end]),
            None => *out += &text[..end],
        }
        return Some(end);
    }
    // Nothing inside a link may become another one.
    if head.starts_with("<a ") {
        let close = text.to_ascii_lowercase().find("</a>").map_or(text.len(), |n| n + 4);
        let inner = &text[end..close];
        match picture(inner) {
            Some(url) => *out += &format!("<a href=\"{ZOOM}{url}\">{inner}"),
            None => *out += &text[..close],
        }
        return Some(close);
    }
    *out += &text[..end];
    Some(end)
}

/// Measures a link or picture. Pictures, also those inside a link, come with their address.
fn link(text: &str) -> Option<(usize, Option<(String, String)>)> {
    let is_image = text.starts_with("![");
    let from = if is_image { 1 } else { 0 };
    if !text[from..].starts_with('[') {
        return None;
    }
    let label = closing(&text[from..], '[', ']')? + from;
    let after = &text[label + 1..];
    let end = match after.chars().next() {
        Some('(') => label + 1 + closing(after, '(', ')')? + 1,
        Some('[') => label + 1 + closing(after, '[', ']')? + 1,
        _ => return None,
    };
    if is_image {
        let target = after[1..end - label - 2].split_whitespace().next()?;
        let url = target.trim_start_matches('<').trim_end_matches('>').to_string();
        return Some((end, after.starts_with('(').then(|| (text[..end].to_string(), url))));
    }
    let inner = &text[from + 1..label];
    let image = inner.starts_with("![").then(|| link(inner)).flatten().and_then(|l| l.1);
    Some((end, image))
}

fn closing(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    let mut skip = false;
    for (at, c) in text.char_indices() {
        if std::mem::take(&mut skip) {
            continue;
        }
        match c {
            '\\' => skip = true,
            c if c == open => depth += 1,
            c if c == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}
