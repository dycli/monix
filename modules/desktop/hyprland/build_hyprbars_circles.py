"""Build the HyprbarsCircles TrueType font for hyprbars window buttons.

Generates three vector circle glyphs centered on the em box with diameter
0.75 * UPM so that hyprbars (size = 19, font_pt = round(size * 0.62 * scale))
renders exact 12px-logical circles at 1x, 1.5x, and 2x scale, matching
Quickshell's 12px geometric workspace indicators:
  - U+E001: solid circle (close)
  - U+E002: thick open circle (maximize)
  - U+E003: thick open circle with centered inner circle (float)
"""

import math
import sys
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

UPM = 1000
ASCENT = 800
DESCENT = -200
CENTER_X = 500
CENTER_Y = (ASCENT + DESCENT) // 2

OUTER_RADIUS = 375
INNER_RADIUS = 245
DOT_RADIUS = 130


def add_circle(pen: TTGlyphPen, cx: float, cy: float, radius: float, clockwise: bool) -> None:
    segments = 8
    control_radius = radius / math.cos(math.pi / segments)
    direction = -1.0 if clockwise else 1.0
    points = []
    for index in range(segments):
        a0 = direction * 2.0 * math.pi * index / segments
        a1 = direction * 2.0 * math.pi * (index + 1) / segments
        amid = (a0 + a1) / 2.0
        on_curve = (round(cx + radius * math.cos(a0)), round(cy + radius * math.sin(a0)))
        control = (round(cx + control_radius * math.cos(amid)), round(cy + control_radius * math.sin(amid)))
        points.append((on_curve, control))

    pen.moveTo(points[0][0])
    for index in range(segments):
        next_on_curve = points[(index + 1) % segments][0]
        pen.qCurveTo(points[index][1], next_on_curve)
    pen.closePath()


def build_font(output_path: str) -> None:
    builder = FontBuilder(UPM, isTTF=True)
    builder.setupGlyphOrder([".notdef", "close", "maximize", "float"])
    builder.setupCharacterMap({0xE001: "close", 0xE002: "maximize", 0xE003: "float"})

    glyphs = {}

    notdef = TTGlyphPen(None)
    glyphs[".notdef"] = notdef.glyph()

    close_pen = TTGlyphPen(None)
    add_circle(close_pen, CENTER_X, CENTER_Y, OUTER_RADIUS, clockwise=True)
    glyphs["close"] = close_pen.glyph()

    maximize_pen = TTGlyphPen(None)
    add_circle(maximize_pen, CENTER_X, CENTER_Y, OUTER_RADIUS, clockwise=True)
    add_circle(maximize_pen, CENTER_X, CENTER_Y, INNER_RADIUS, clockwise=False)
    glyphs["maximize"] = maximize_pen.glyph()

    float_pen = TTGlyphPen(None)
    add_circle(float_pen, CENTER_X, CENTER_Y, OUTER_RADIUS, clockwise=True)
    add_circle(float_pen, CENTER_X, CENTER_Y, INNER_RADIUS, clockwise=False)
    add_circle(float_pen, CENTER_X, CENTER_Y, DOT_RADIUS, clockwise=True)
    glyphs["float"] = float_pen.glyph()

    builder.setupGlyf(glyphs)
    lsb = CENTER_X - OUTER_RADIUS
    builder.setupHorizontalMetrics(
        {
            ".notdef": (UPM, 0),
            "close": (UPM, lsb),
            "maximize": (UPM, lsb),
            "float": (UPM, lsb),
        }
    )
    builder.setupHorizontalHeader(ascent=ASCENT, descent=DESCENT)
    builder.setupNameTable({"familyName": "HyprbarsCircles", "styleName": "Regular"})
    builder.setupOS2(
        sTypoAscender=ASCENT,
        sTypoDescender=DESCENT,
        usWinAscent=ASCENT,
        usWinDescent=-DESCENT,
    )
    builder.setupPost()
    builder.save(output_path)


if __name__ == "__main__":
    build_font(sys.argv[1])
