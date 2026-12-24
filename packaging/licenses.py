#!/usr/bin/env python3
"""Print the licenses of the libraries inside the programs built for the given targets."""
import json, pathlib, subprocess, sys

found, seen = {}, set()
for target in sys.argv[1:]:
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--features", "gui",
         "--filter-platform", target], check=True, stdout=subprocess.PIPE).stdout)
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo, used = [meta["resolve"]["root"]], set()
    while todo:
        if (at := todo.pop()) not in used:
            used.add(at)
            todo += [d["pkg"] for d in nodes[at]["deps"]
                     if any(k["kind"] is None for k in d["dep_kinds"])]
    for p in meta["packages"]:
        if p["id"] in used and p["name"] != "odinrs":
            found[f'{p["name"]} {p["version"]}'] = p

out = ["OdinRS contains these libraries.\n"]
for name, p in sorted(found.items()):
    out.append(f'{"=" * 70}\n{name}: {p["license"] or "see below"}\n{p["repository"] or ""}\n')
    for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")):
            text = f.read_text(encoding="utf-8", errors="replace").strip()
            if text in seen and "copyright (c)" not in text.lower():
                out.append(f"{f.name}: the same text as above.\n")
            else:
                seen.add(text)
                out.append(text + "\n")
sys.stdout.reconfigure(encoding="utf-8")
print("\n".join(out))
