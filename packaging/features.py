#!/usr/bin/env python3
"""Draw docs/features-light.svg and docs/features-dark.svg, the grid in the README."""
from html import escape
from pathlib import Path

CARDS = [
    ("Flash", "M13 2 5 13.5h6L10 22l9-12.5h-6.5z",
     ["A firmware zip, or its BL, AP, CP", "and CSC files. Or just one", "partition, taken from the full", "package or a single image."]),
    ("See it before it's written", "M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
     ["The plan lists every partition,", "matched with the device's own", "table. Nothing is written until", "you agree."]),
    ("Stops bad files", "M12 2.5 4 5.5v6c0 5 3.4 8.4 8 10 4.6-1.6 8-5 8-10v-6zM8.5 12l2.5 2.5 4.5-5",
     ["Damaged packages, mixed models", "and images that don't fit. The", "bootloader, your data and the", "IMEI each need your permission."]),
    ("Back up and restore", "M4 8.5v11h16v-11M2.5 4h19v4.5h-19zM12 11v5.5M9.5 14l2.5 2.5 2.5-2.5",
     ["Copies the partitions you choose", "and compares each one with the", "device. Restore them together", "from one folder. Needs root."]),
    ("Restart without buttons", "M20 12a8 8 0 1 1-2.6-5.9M20.5 3v4.5H16",
     ["Into Download Mode, recovery or", "Android, with USB debugging on.", "Leaving Download Mode works", "without it."]),
    ("Commands and AI agents", "M2.5 4h19v16h-19zM6.5 9l3 3-3 3M12 15.5h5",
     ["The same checks from a terminal,", "with JSON output. An agent can", "write only a plan that was", "already reviewed."]),
]
LOOKS = {
    "light": ("#f6f8fa", "#d1d9e0", "#1f2328", "#59636e"),
    "dark": ("#151b23", "#3d444d", "#f0f6fc", "#9198a1"),
}
for look, (ground, line, title, text) in LOOKS.items():
    out = ['<svg xmlns="http://www.w3.org/2000/svg" width="932" height="444" viewBox="0 0 932 444" '
           "font-family=\"-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif\">"]
    for i, (name, icon, lines) in enumerate(CARDS):
        out.append(f'<g transform="translate({i % 3 * 316} {i // 3 * 230})">'
                   f'<rect x=".5" y=".5" width="299" height="213" rx="14" fill="{ground}" stroke="{line}"/>'
                   '<rect x="24" y="24" width="44" height="44" rx="11" fill="#1d5bd8"/>'
                   f'<path transform="translate(34 34)" d="{icon}" fill="none" stroke="#fff" stroke-width="2" '
                   'stroke-linecap="round" stroke-linejoin="round"/>'
                   f'<text x="24" y="100" font-size="17" font-weight="600" fill="{title}">{escape(name)}</text>')
        out += [f'<text x="24" y="{130 + 20 * n}" font-size="13.5" fill="{text}">{escape(t)}</text>' for n, t in enumerate(lines)]
        out.append("</g>")
    out.append("</svg>\n")
    Path(__file__).parent.parent.joinpath("docs", f"features-{look}.svg").write_text("\n".join(out))
