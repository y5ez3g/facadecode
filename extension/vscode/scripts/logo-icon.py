#!/usr/bin/env python3
"""Rebuild media/facade-logo.woff, the Facade Code logo the activity bar draws as a font icon (VIEW-1).

Asset maintenance only; neither packaging nor runtime needs Python. In a temporary venv install
fonttools==4.60.1 and skia-pathops==0.9.2, then run this file. The glyph is ../media/facade.svg's paths,
each drawn whole: a font icon takes one color, so where the logo shades a card behind another lighter,
the glyph keeps a gap between them instead. An editor colors it as it colors its own icons.
"""

from pathlib import Path
import xml.etree.ElementTree as ET

import pathops
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT.parent / "media" / "facade.svg"
# The gap between a card and what is in front of it, in the logo's own units: about a pixel where the
# activity bar draws the logo at 16 pixels, which the 558 units of its view box fill
GAP = 32
EM = 1024
CODE_POINT = 0xE100


def shape(d, fill_type=pathops.FillType.WINDING):
    path = pathops.Path()
    parse_path(d, path.getPen())
    path.fillType = fill_type
    return path


def union(paths):
    whole = paths[0]
    for path in paths[1:]:
        whole = pathops.op(whole, path, pathops.PathOp.UNION)
    return whole


def grown(path):
    """`path` with GAP more around it."""
    edge = pathops.Path()
    path.draw(edge.getPen())
    edge.stroke(GAP * 2, pathops.LineCap.ROUND_CAP, pathops.LineJoin.ROUND_JOIN, 4)
    edge.convertConicsToQuads()
    return pathops.op(path, edge, pathops.PathOp.UNION)


svg = ET.parse(SOURCE).getroot()
left, top, width, height = (float(value) for value in svg.attrib["viewBox"].split())
# Back to front, as the logo draws them
nodes = [node for node in svg.iter() if node.tag.rsplit("}", 1)[-1] == "path"]
layers, outlines = [], []
for node in nodes:
    d = node.attrib["d"]
    even_odd = node.attrib.get("fill-rule") == "evenodd"
    layers.append(shape(d, pathops.FillType.EVEN_ODD if even_odd else pathops.FillType.WINDING))
    # What a layer covers of those behind it: its outline, its holes too
    outlines.append(shape("M" + d.split("M")[1]))

drawn = []
for index, layer in enumerate(layers):
    front = outlines[index + 1:]
    if front:
        layer = pathops.op(layer, grown(union(front)), pathops.PathOp.DIFFERENCE)
    drawn.append(layer)
glyph = union(drawn)

pen = TTGlyphPen(None)
scale = EM / width
transform = (scale, 0, 0, -scale, -left * scale, (top + height) * scale)
glyph.draw(TransformPen(Cu2QuPen(pen, 0.5, reverse_direction=True), transform))
outline = pen.glyph()

font = FontBuilder(EM, isTTF=True)
font.setupGlyphOrder([".notdef", "logo"])
font.setupCharacterMap({CODE_POINT: "logo"})
font.setupGlyf({".notdef": TTGlyphPen(None).glyph(), "logo": outline})
outline.recalcBounds(font.font["glyf"])
# As Codicons: the em box is the icon's box, from the baseline up
font.setupHorizontalMetrics({".notdef": (EM, 0), "logo": (EM, outline.xMin)})
font.setupHorizontalHeader(ascent=EM, descent=0)
font.setupNameTable({"familyName": "Facade Logo", "styleName": "Regular", "uniqueFontIdentifier": "FacadeLogo-1", "fullName": "Facade Logo", "psName": "FacadeLogo"})
font.setupOS2(sTypoAscender=EM, sTypoDescender=0, usWinAscent=EM, usWinDescent=0)
font.setupPost()
font.font.flavor = "woff"
font.save(ROOT / "media" / "facade-logo.woff")
