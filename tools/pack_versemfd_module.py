#!/usr/bin/env python3
"""Packs the VerseMFD module as the .vmfd file its Marketplace takes (the layout VerseMFD itself exports).

Usage: python3 tools/pack_versemfd_module.py [out folder]
"""
import json
import pathlib
import sys
import zipfile

SRC = pathlib.Path(__file__).resolve().parent.parent / "integrations/versemfd-module/starscreen-g4haf"
m = json.loads((SRC / "module.json").read_text(encoding="utf-8"))
about = {"app": "1.5.0", "author": m["author"], "description": m["description"], "format": 1, "id": m["id"],
         "kind": "module", "license": m["license"], "name": m["name"], "version": m["version"]}
out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".") / f"starscreen-{m['version']}.vmfd"
with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
    def put(name, data):
        z.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data)
    put("vmfd.json", json.dumps(about, indent=2, ensure_ascii=False).encode() + b"\n")
    for f in sorted(p.name for p in SRC.iterdir()):
        put(f"modules/{m['id']}/{f}", (SRC / f).read_bytes())
print(out)
