use atalaya_core::github::{Block, blocks, images};

fn text(source: &str) -> String {
    match blocks(source, "me/app", false).as_slice() {
        [Block::Text(text)] => text.trim_end().to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn references_become_links() {
    let issue = |id: &str| format!("[#{id}](https://github.com/me/app/issues/{id})");
    assert_eq!(text("Closes #12, (#3)."), format!("Closes {}, ({}).", issue("12"), issue("3")));
    assert_eq!(text("see you/lib#7"), "see [you/lib#7](https://github.com/you/lib/issues/7)");
    assert_eq!(
        text("https://github.com/me/app/pull/9."),
        "[#9](https://github.com/me/app/pull/9)."
    );
}

#[test]
fn code_links_and_colours_stay_as_they_are() {
    for same in ["`#12`", "``a ` #12``", "[#12](x)", "&#39;", "# Title", "#fff #12px a#1", "\\#12"]
    {
        assert_eq!(text(same), same);
    }
    assert_eq!(text("```\n#12 $a <details>\n```"), "```\n#12 $a <details>\n```");
}

#[test]
fn dollars_are_not_formulas() {
    assert_eq!(text("$HOME and $PATH"), "\\$HOME and \\$PATH");
}

#[test]
fn pictures_open_in_place() {
    let found = |s: &str| images(&blocks(s, "me/app", true));
    assert_eq!(text("![a b](https://x/1.png)"), "[![a b](https://x/1.png)](zoom:https://x/1.png)");
    assert_eq!(found("[![a](u/1.png)](https://site)"), ["u/1.png"]);
    assert_eq!(
        found("| <img width=\"4\" src=\"u/2.png\"> | ![b](u/3.png) |"),
        ["u/2.png", "u/3.png"]
    );
    assert_eq!(found("<a href=\"l\"><img src='u/4.png'></a>"), ["u/4.png"]);
    assert_eq!(found("<img data-src=\"bad.png\" src=\"u/5.png\">"), ["u/5.png"]);
    assert_eq!(found("<IMG SRC=\"u/6.png\">"), ["u/6.png"]);
    assert_eq!(found("<img alt=\"a\"src=\"u/7.png\">"), ["u/7.png"]);
    for tag in
        ["<img/src=\"u/8.png\">", "<img alt=\"a\"/src=\"u/8.png\">", "<img\x0csrc=\"u/8.png\">"]
    {
        assert_eq!(found(tag), ["u/8.png"], "{tag:?}");
    }
}

#[test]
fn tilde_fences_stay_raw() {
    assert_eq!(text("~~~\r\n#12\r\n```\r\n~~~"), "~~~\n#12\n```\n~~~");
}

#[test]
fn details_fold_and_nest() {
    let source = "before\n<details open><summary><b>One</b> &amp; `x`</summary>\n\nin\n<details>\n<summary>\nTwo</summary>\ndeep\n</details>\n</details>\nafter <!-- hidden\nstill --> end";
    let got = blocks(source, "me/app", false);
    let [Block::Text(a), Block::Fold { title, open, inner }, Block::Text(z)] = got.as_slice()
    else {
        panic!("{got:?}")
    };
    assert_eq!((a.trim(), title.as_str(), *open), ("before", "One & x", true));
    assert!(z.contains("after") && z.contains("end") && !z.contains("hidden"));
    assert!(matches!(&inner[1], Block::Fold { title, .. } if title == "Two"), "{inner:?}");
}

#[test]
fn an_unclosed_section_keeps_its_text() {
    let got = blocks("<details>\n<summary>T</summary>\nlost?", "me/app", true);
    assert!(matches!(&got[..], [Block::Fold { inner, .. }] if inner.len() == 1), "{got:?}");
}

#[test]
fn comments_keep_their_line_breaks() {
    let got = blocks("one\ntwo\n\nthree", "me/app", true);
    assert_eq!(got, [Block::Text("one  \ntwo\n\nthree\n".into())]);
}
