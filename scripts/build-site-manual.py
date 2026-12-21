#!/usr/bin/env python3
"""Builds the website's navigable manual page from docs/manual/manual.html.

The printable manual (and PDF) stay the source of truth for the text. This script extracts the
chapters, adds ids to section headings, builds a sidebar table of contents and copies the manual
images and PDF into site/.
"""

from __future__ import annotations

import html
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANUAL = ROOT / "docs" / "manual" / "manual.html"
SITE = ROOT / "site"


def version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'(?m)^version = "([^"]+)"', text)
    return match.group(1) if match else ""


def slug(text: str) -> str:
    text = re.sub(r"<[^>]+>", "", text)
    text = html.unescape(text).lower()
    text = re.sub(r"[^a-z0-9]+", "-", text).strip("-")
    return text or "section"


def main() -> None:
    source = MANUAL.read_text(encoding="utf-8").replace("{{VERSION}}", version())
    start = source.index('<h1 id="welcome">')
    end = source.index("</body>")
    body = source[start:end]
    # Drop the print-only end footer line (it uses a specific class the web CSS doesn't need).
    body = re.sub(r'<p class="end">.*?</p>', "", body, flags=re.S)

    toc: list[tuple[str, str, list[tuple[str, str]]]] = []
    used: set[str] = set()

    def heading(match: re.Match[str]) -> str:
        level, attrs, text = match.group(1), match.group(2), match.group(3)
        id_match = re.search(r'id="([^"]+)"', attrs)
        anchor = id_match.group(1) if id_match else slug(text)
        if anchor in used:
            i = 2
            while f"{anchor}-{i}" in used:
                i += 1
            anchor = f"{anchor}-{i}"
        used.add(anchor)
        if not id_match:
            attrs = f' id="{anchor}"' + attrs
        plain = html.unescape(re.sub(r"<[^>]+>", "", text)).strip()
        if level == "1":
            toc.append((anchor, plain, []))
        elif toc:
            toc[-1][2].append((anchor, plain))
        return f'<h{level}{attrs}>{text}</h{level}>'

    body = re.sub(r"<h([12])([^>]*)>(.*?)</h\1>", heading, body, flags=re.S)

    sidebar_parts = []
    for anchor, title, subs in toc:
        sub_links = "".join(f'<a class="sub" href="#{a}">{html.escape(t)}</a>' for a, t in subs)
        sidebar_parts.append(
            f'<div class="toc-chapter"><a class="chapter" href="#{anchor}">{html.escape(title)}</a>{sub_links}</div>'
        )
    sidebar = "\n".join(sidebar_parts)

    page = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>EtchRay {version()} User Manual</title>
<meta name="description" content="The complete EtchRay user manual: install, add your laser, design, layers, rotary, preview, origin, fonts, files and safety.">
<link rel="icon" href="icon.png" type="image/png">
<link rel="stylesheet" href="manual.css">
</head>
<body>
<header class="docs-header">
  <a class="brand" href="index.html">
    <img src="icon.png" alt="" width="32" height="32">
    <span>EtchRay</span>
  </a>
  <nav class="docs-nav">
    <a href="index.html">Home</a>
    <a href="manual.html" aria-current="page">Manual</a>
    <a href="index.html#features">Features</a>
    <a href="index.html#download">Download</a>
    <a href="https://github.com/waltersenekal/EtchRay/blob/main/CONTRIBUTING.md">Contributing</a>
    <a href="https://github.com/waltersenekal/EtchRay">GitHub</a>
  </nav>
  <button class="menu-toggle" type="button" aria-label="Toggle navigation" onclick="document.body.classList.toggle('nav-open')">☰</button>
</header>
<div class="docs-layout">
  <aside class="sidebar" aria-label="Manual contents">
    <div class="sidebar-head">
      <strong>User manual</strong>
      <span>EtchRay {version()}</span>
      <a class="pdf-link" href="EtchRay-User-Manual.pdf">Download PDF</a>
    </div>
    <nav class="toc">
      {sidebar}
    </nav>
  </aside>
  <main class="docs-content">
    <div class="manual-banner">
      <span>EtchRay {version()} · User manual</span>
      <a href="EtchRay-User-Manual.pdf">PDF version</a>
    </div>
    {body}
    <footer class="docs-footer">
      <p><strong>EtchRay</strong> is free software under the <a href="https://github.com/waltersenekal/EtchRay/blob/main/LICENSE">GNU GPL v3.0 or later</a>, with no warranty. Anyone can use it and contribute; there are no accounts, paid tiers, sponsors or donations.</p>
      <p>EtchRay is an independent fork of <a href="https://github.com/DnG-Crafts/BurnCraft">BurnCraft</a> by DnG-Crafts and contributors. Original code and copyright remain with them.</p>
      <p><a href="index.html">Home</a> · <a href="https://github.com/waltersenekal/EtchRay">Source</a> · <a href="https://github.com/waltersenekal/EtchRay/issues">Issues</a> · <a href="https://github.com/waltersenekal/EtchRay/blob/main/CONTRIBUTING.md">Contributing</a></p>
    </footer>
  </main>
</div>
<script>
// Highlight the current chapter in the sidebar and open the menu on narrow screens.
(function () {{
  const links = [...document.querySelectorAll('.sidebar a[href^="#"]')];
  const targets = links.map(a => document.querySelector(a.getAttribute('href'))).filter(Boolean);
  const update = () => {{
    let current = targets[0];
    for (const el of targets) {{
      if (el.getBoundingClientRect().top <= 120) current = el;
    }}
    links.forEach(a => a.classList.toggle('active', a.getAttribute('href') === '#' + current?.id));
  }};
  addEventListener('scroll', update, {{ passive: true }});
  update();
  document.querySelectorAll('.sidebar a').forEach(a => a.addEventListener('click', () => document.body.classList.remove('nav-open')));
}})();
</script>
</body>
</html>
"""
    SITE.mkdir(exist_ok=True)
    (SITE / "manual.html").write_text(page, encoding="utf-8")
    assets = SITE / "assets"
    assets.mkdir(exist_ok=True)
    for item in (ROOT / "docs" / "manual" / "assets").iterdir():
        if item.is_file():
            shutil.copy2(item, assets / item.name)
    shutil.copy2(ROOT / "docs" / "manual" / "EtchRay-User-Manual.pdf", SITE / "EtchRay-User-Manual.pdf")
    print(f"Wrote site/manual.html ({len(toc)} chapters)")


if __name__ == "__main__":
    main()
