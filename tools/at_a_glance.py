#!/usr/bin/env python3
"""Renders docs/img/at-a-glance.html to docs/img/starscreen-2.0-at-a-glance.png.

Needs: pip install playwright, Google Chrome, and the two open fonts from npm
(npm i @fontsource/orbitron @fontsource/exo-2); pass the folder holding node_modules.
"""
import base64
import pathlib
import sys

from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parent.parent
FONTS = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".") / "node_modules/@fontsource"


def face(name, folder, weight):
    data = base64.b64encode((FONTS / folder / f"files/{folder}-latin-{weight}-normal.woff2").read_bytes()).decode()
    return f'@font-face{{font-family:"{name}";font-weight:{weight};src:url(data:font/woff2;base64,{data})}}'


css = "".join(face("Orbitron", "orbitron", w) for w in (500, 600, 700)) + "".join(face("Exo 2", "exo-2", w) for w in (400, 700))
with sync_playwright() as p:
    page = p.chromium.launch(channel="chrome").new_page(viewport={"width": 1600, "height": 1000})
    page.goto((ROOT / "docs/img/at-a-glance.html").as_uri())
    page.add_style_tag(content=css)
    page.evaluate("document.fonts.ready")
    page.wait_for_timeout(500)
    page.screenshot(path=ROOT / "docs/img/starscreen-2.0-at-a-glance.png", full_page=True)
