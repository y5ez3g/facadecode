#!/usr/bin/env python3
"""Rebuild media/codicons.woff, the Codicons Facade Code draws from a font of its own (VIEW-2, VIEW-11, PICK-5).

Asset maintenance only; neither packaging nor runtime needs Python. In a temporary venv install
fonttools==4.60.1, then run this file with the codicon.ttf from VS Code 1.149.0, its
resources/app/out/media/codicon.ttf. Each icon keeps its glyph, code point and metrics; every
other glyph is removed. An editor whose own Codicons lack one of them, as some forks lack
worktree, still shows it.
"""

import hashlib
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
# Each icon by its Codicons name, with the code point Codicons give it
ICONS = {"new-session": 0xEC84, "folder": 0xEA83, "repo": 0xEA62, "worktree": 0xEC7E, "ellipsis": 0xEA7C}

# Each glyph keeps the box Codicons stores for it, which starts at its zero left bearing: a box taken anew
# from the outline would move the outline left by as much, and the icon off the place VS Code draws it
source = Path(sys.argv[1])
if hashlib.sha256(source.read_bytes()).hexdigest() != "eb104f59722297d3812afccab6ab8d7d935b641799b67b3fec380bb66a200321":
    sys.exit("Use codicon.ttf from VS Code 1.149.0 to preserve the icon outlines (VIEW-2).")
font = TTFont(source, recalcBBoxes=False, recalcTimestamp=False)
cmap = font.getBestCmap()
for name, code in ICONS.items():
    if cmap.get(code) != name:
        sys.exit(f"{sys.argv[1]}: U+{code:04X} is {cmap.get(code)}, not {name}")
subsetter = subset.Subsetter(subset.Options())
subsetter.populate(unicodes=ICONS.values())
subsetter.subset(font)
font.flavor = "woff"
font.save(ROOT / "media" / "codicons.woff")
