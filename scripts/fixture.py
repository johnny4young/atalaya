#!/usr/bin/env python3
"""Writes fixtures/: an invented board, its texts and its pictures, for the tests and the first run."""
import json
import pathlib
import struct
import zlib

NOW, H, D = 1_797_979_578, 3600, 86_400
VERBS = ["Add", "Fix", "Simplify", "Measure", "Document", "Review"]
THINGS = ["search", "the history", "permissions", "the cache", "the summary", "notes", "the menu"]


def title(n):
    return f"{VERBS[n % len(VERBS)]} {THINGS[n * 5 % len(THINGS)]}"


def pr(n, ci, hours, size=40, files=(), **more):
    t = NOW - hours * H
    return dict(kind="pr", id=str(n), title=title(n), opened=t, touched=t, ci=ci, size=size, files=list(files), **more)


def issue(n, hours, bug=False, **more):
    t = NOW - hours * H
    return dict(kind="issue", id=str(n), title=title(n), opened=t, touched=t, labels=["bug" if bug else "enhancement"], **more)


def merged(n, opened, closed, name=None, **more):
    a, b = NOW - opened * H, NOW - closed * H
    return dict(kind="pr", id=str(n), title=name or title(n), opened=a, touched=b, closed=b, merged=True, **more)


def commit(n, hours, **more):
    t = NOW - hours * H
    return dict(kind="commit", id=f"{n:07x}", title=title(n), opened=t, touched=t, **more)


def repo(name, items, release="v1.0.0", days=9, ahead=0, pending=False, last=1, ready=(), alerts=(), batches=(), alerts_on=True, **more):
    released = NOW - days * D if release else None
    tag = [dict(kind="release", id=release, title=release, opened=released, touched=released)] if release else []
    commits = [commit(1000 + n, last + n * 5) for n in range(ahead)]
    return dict(
        name=name, main_failing=False, release=release, released_at=released, ahead=ahead,
        release_pending=pending, last_commit=NOW - last * H, ready=[str(n) for n in ready],
        alerts_on=alerts_on, alerts_hidden=False, alerts=list(alerts), batches=list(batches), items=items + commits + tag, **more,
    )


def alert(package, severity, fixed):
    return dict(package=package, severity=severity, fixed_in=fixed, title=f"Unchecked input in {package}")


batch = [issue(300 + n, 3, bug=n % 3 > 0) for n in range(14)]
personal = [
    repo("almacen", batch + [issue(210 + n, 24 * (3 + n), bug=n == 0) for n in range(5)] + [issue(12, 24 * 45)]
         + [pr(320, "failure", 2, 300, ["src/stock.rs", "src/ui.rs"], images=3), pr(321, "failure", 30, 20, ["Cargo.lock"]),
            pr(322, "cancelled", 5, 80, ["src/stock.rs"]), merged(319, 6, 2, unchecked=2)]
         + [merged(400 + n, 80 + n, 60 + n * 9) for n in range(6)]
         + [merged(380, 320, 300, by="revisora"), merged(381, 28, 26, by="revisora"), merged(382, 50, 49, "Bump tiny-cli to 3.2.0", by="dependabot[bot]"),
            issue(383, 27, by="visitante", closed=NOW - 25 * H)]
         + [commit(5000 + n, 150 + n * 13) for n in range(75)],
         "v1.8.0", 6, 12, alerts=[alert("yaml-lite", "high", "2.1.4")],
         batches=[dict(at=NOW - 3 * H, ids=[i["id"] for i in batch])]),
    repo("brujula", [issue(40 + n, 24 * (2 + n), bug=n < 3) for n in range(8)]
         + [pr(61, "failure", 3, 500, ["map/route.go"]), pr(62, "success", 8, 30, ["map/route.go"]), pr(63, "success", 9, 60, ["docs/a.md"], conflict=True)]
         + [merged(50, 9, 1, "Bump yaml-lite to 2.1.4")]
         + [merged(50 + n, 9 + n, 1 + n) for n in range(1, 4)], "v2.5.0", 12, 20, ready=[62]),
    repo("cometa", [issue(70 + n, 5 + n, bug=n % 2 == 0) for n in range(11)] + [merged(90 + n, 7, 1 + n) for n in range(3)],
         "v2.7.0", 30, 46, pending=True),
    repo("espiga", [issue(20 + n, 30 + n * 20, bug=n == 1) for n in range(6)] + [issue(3, 24 * 60), issue(4, 24 * 41)]
         + [pr(35, "success", 6, 15, ["a.swift"], images=2), pr(36, "success", 20, 45, ["b.swift"])], "v0.14.0", 4, 9, ready=[35, 36]),
    repo("faro", [issue(n, 50 + n) for n in range(1, 8)] + [pr(15, "success", 26, 70, ["x.py"])], "v1.5.0", 21, 8, pending=True, last=40),
    repo("girasol", [issue(n, 3 + n, bug=True) for n in range(1, 5)], None, last=2),
    repo("huerto", [issue(n, 90 + n) for n in range(1, 10)] + [merged(30 + n, 70, 50 + n) for n in range(5)], "v0.27.0", 3, 5, last=3),
    repo("islote", [issue(n, 40 + n, bug=n < 3) for n in range(1, 6)] + [pr(18, "success", 29, 12, ["ci.yml"])], "v2.4.0", 2, 3, last=2,
         alerts=[alert("dom-tools", "high", None), alert("dom-tools", "moderate", None), alert("mini-http", "low", "4.0.1")]),
    repo("jardin", [], "v1.0.0", 1, 0, last=10, alerts_on=False),
    repo("telar", [merged(77, 40, 30, "Keep the last row when the page is short"), issue(78, 24 * 40)], None, owner="vecina"),
]
team = [
    repo("taller-api", [issue(n, 20 + n, bug=n % 2 == 0) for n in range(1, 13)], "v0.3.0", 8, 6),
    repo("taller-web", [pr(5, "pending", 1, 90, ["app.ts"]), issue(2, 70)], None),
]
board = dict(now=NOW, last_visit=NOW - 4 * H, spaces=[
    dict(name="Personal", owner="ejemplo", repos=personal),
    dict(name="taller", owner="taller", repos=team),
])


def picture(path, width, height, dark, bars):
    """A made-up screenshot: a sidebar, a heading and a bar chart."""
    paper, soft, ink = ((24, 26, 28), (38, 41, 44), (205, 209, 212)) if dark else ((250, 250, 248), (232, 232, 228), (60, 63, 66))
    rows = []
    for y in range(height):
        row = [paper] * width
        row[: width // 5] = [soft] * (width // 5)
        if 60 < y % 90 < 78 and y < height - 90:
            row[40 : width // 5 - 40] = [ink] * (width // 5 - 80)
        if 60 < y < 96:
            row[width // 4 : width // 2] = [ink] * (width // 2 - width // 4)
        for n, tall in enumerate(bars):
            left = width // 4 + n * (width * 7 // 10) // len(bars)
            wide = width * 5 // 10 // len(bars)
            if height - 70 - tall * (height - 260) // 100 < y < height - 70:
                row[left : left + wide] = [(68, 140, 196) if n % 3 else (212, 128, 52)] * wide
        rows.append(b"\0" + b"".join(bytes(c) for c in row))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    head = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))


SHOT = "https://github.com/user-attachments/assets/"
SHOWCASE = f"""Shelves now say how much is left before you open them. Closes #210, follows #319 and ejemplo/brujula#61.

> [!IMPORTANT]
> Run `almacen migrate` once before the first start.

## What changes

| Surface | Before | After |
|---|---|---|
| Shelf list | Name only | Name, stock and last move |
| Empty shelf | Blank page | Says what to do next |
| Search | 420 ms | **38 ms** |

- [x] Counts match the ledger
- [x] Works without a network
- [ ] Try it with a real scanner

```rust
/// Stock that can still be promised to someone.
pub fn available(shelf: &Shelf) -> u32 {{
    shelf.counted.saturating_sub(shelf.reserved)
}}
```

| Before | After |
|---|---|
| ![Before]({SHOT}before) | ![After]({SHOT}after) |

<details>
<summary>How it was measured</summary>

Ten runs over 40,000 shelves, with `$HOME` on the same disk.

1. Warm the cache.
2. Search for a name that is not there.

</details>

> The old list stays behind a flag for one release.

<img width="800" src="{SHOT}chart" alt="Search time">
"""
AUDIT = """┌───────────────┬──────────────────────┐
│ high          │ Unchecked input      │
├───────────────┼──────────────────────┤
│ Package       │ yaml-lite            │
├───────────────┼──────────────────────┤
│ Patched in    │ >=2.1.4              │
└───────────────┴──────────────────────┘
1 vulnerability found"""
PATCH = """@@ -12,7 +12,9 @@ impl Shelf {
     pub fn label(&self) -> String {
-        self.name.clone()
+        let left = self.available();
+        format!("{} ({left} left)", self.name)
     }
"""


def detail(item):
    out = dict(author=item.get("by", "ejemplo"), body="" if item["kind"] in ("commit", "release") else f"{item['title']} so it is easier to follow.\n", comments=[])
    if item["kind"] == "pr":
        out |= dict(added=item.get("size", 40), removed=12)
        out["files"] = [dict(path=f, added=2, removed=1, patch=PATCH) for f in item.get("files", [])]
    return out


root = pathlib.Path(__file__).parent.parent / "fixtures"
(root / "images").mkdir(parents=True, exist_ok=True)
picture(root / "images/before.png", 1600, 1000, False, [30, 44, 38, 61, 52, 70])
picture(root / "images/after.png", 1600, 1000, True, [35, 58, 49, 72, 80, 91])
picture(root / "images/chart.png", 2400, 900, False, [88, 74, 61, 40, 22, 14, 9, 8])
for space in board["spaces"]:
    for r in space["repos"]:
        folder = root / "details" / r.get("owner", space["owner"])
        folder.mkdir(parents=True, exist_ok=True)
        details = {f"{i['kind']}/{i['id']}": detail(i) for i in r["items"]}
        if r["name"] == "almacen":
            details["pr/320"] |= dict(
                body=SHOWCASE,
                images={SHOT + n: f"{n}.png" for n in ("before", "after", "chart")},
                comments=[
                    dict(author="revisora", at=NOW - H, path="src/stock.rs", body="Should this count reserved units?\nI would show both."),
                    dict(author="ejemplo", at=NOW - H // 2, body="It does now, see #322."),
                ],
                failures=[dict(name="test (macos)", notes=["shelf::label: expected \"Bolts (4 left)\"\n   found \"Bolts\""])],
            )
            details["pr/321"] |= dict(failures=[dict(name="audit", notes=[AUDIT])])
            details["pr/319"] |= dict(body="Moves the ledger.\n\n- [x] Old entries open\n- [ ] Write the guide\n- [ ] Tell the warehouse\n")
        (folder / f"{r['name']}.json").write_text(json.dumps(details, ensure_ascii=False, indent=1) + "\n")
(root / "board.json").write_text(json.dumps(board, ensure_ascii=False, indent=1) + "\n")
