#!/usr/bin/env python3
"""Writes fixtures/board.json: an invented board used by the tests and by the first run."""
import json
import pathlib

NOW, H, D = 1_797_979_578, 3600, 86_400
VERBS = ["Agregar", "Corregir", "Simplificar", "Medir", "Documentar", "Revisar"]
THINGS = ["la búsqueda", "el historial", "los permisos", "la caché", "el resumen", "las notas", "el menú"]


def title(n):
    return f"{VERBS[n % len(VERBS)]} {THINGS[n * 5 % len(THINGS)]}"


def pr(n, ci, hours, size=40, files=(), **more):
    t = NOW - hours * H
    return dict(kind="pr", id=str(n), title=title(n), opened=t, touched=t, ci=ci, size=size, files=list(files), **more)


def issue(n, hours, bug=False, **more):
    t = NOW - hours * H
    return dict(kind="issue", id=str(n), title=title(n), opened=t, touched=t, labels=["bug" if bug else "enhancement"], **more)


def merged(n, opened, closed, **more):
    a, b = NOW - opened * H, NOW - closed * H
    return dict(kind="pr", id=str(n), title=title(n), opened=a, touched=b, closed=b, merged=True, **more)


def commit(n, hours):
    t = NOW - hours * H
    return dict(kind="commit", id=f"{n:07x}", title=title(n), opened=t, touched=t)


def repo(name, items, release="v1.0.0", days=9, ahead=0, pending=False, last=1, ready=(), alerts=(), batches=(), alerts_on=True):
    released = NOW - days * D if release else None
    tag = [dict(kind="release", id=release, title=release, opened=released, touched=released)] if release else []
    commits = [commit(1000 + n, last + n * 5) for n in range(ahead)]
    return dict(
        name=name, main_failing=False, release=release, released_at=released, ahead=ahead,
        release_pending=pending, last_commit=NOW - last * H, ready=[str(n) for n in ready],
        alerts_on=alerts_on, alerts=list(alerts), batches=list(batches), items=items + commits + tag,
    )


def alert(package, severity, fixed):
    return dict(package=package, severity=severity, fixed_in=fixed, title=f"Entrada sin validar en {package}")


batch = [issue(300 + n, 3, bug=n % 3 > 0) for n in range(14)]
personal = [
    repo("almacen", batch + [issue(210 + n, 24 * (3 + n), bug=n == 0) for n in range(5)] + [issue(12, 24 * 45)]
         + [pr(320, "failure", 2, 300, ["src/stock.rs", "src/ui.rs"], images=3), pr(321, "failure", 30, 20, ["Cargo.lock"]),
            pr(322, "cancelled", 5, 80, ["src/stock.rs"]), merged(319, 6, 2, unchecked=2)]
         + [merged(400 + n, 80 + n, 60 + n * 9) for n in range(6)],
         "v1.8.0", 6, 12, alerts=[alert("yaml-lite", "high", "2.1.4")],
         batches=[dict(at=NOW - 3 * H, ids=[i["id"] for i in batch])]),
    repo("brujula", [issue(40 + n, 24 * (2 + n), bug=n < 3) for n in range(8)]
         + [pr(61, "failure", 3, 500, ["map/route.go"]), pr(62, "success", 8, 30, ["map/route.go"]), pr(63, "success", 9, 60, ["docs/a.md"], conflict=True)]
         + [merged(50 + n, 9 + n, 1 + n) for n in range(4)], "v2.5.0", 12, 20, ready=[62]),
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
]
team = [
    repo("taller-api", [issue(n, 20 + n, bug=n % 2 == 0) for n in range(1, 13)], "v0.3.0", 8, 6),
    repo("taller-web", [pr(5, "pending", 1, 90, ["app.ts"]), issue(2, 70)], None),
]
board = dict(now=NOW, last_visit=NOW - 4 * H, spaces=[
    dict(name="Personal", owner="ejemplo", repos=personal),
    dict(name="taller", owner="taller", repos=team),
])
out = pathlib.Path(__file__).parent.parent / "fixtures" / "board.json"
out.write_text(json.dumps(board, ensure_ascii=False, indent=1) + "\n")
