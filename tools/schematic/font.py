"""Make the font a schematic picture carries and the table the core measures text with.

    python tools/schematic/font.py --source PretendardVariable.woff2

Writes into crates/litzsim-core/src/layout/text/:

- litzsim-schematic-sans.woff2: Pretendard Variable cut to the characters a schematic draws
  and to the weights 400-700, with the `cv08` capital I (serifs) as the default glyph.
- metrics.rs: the advance of every kept character and the kerning of every pair at the weights
  the core uses, measured from that same file, and the file's hash.

and plugin/vendor/litzsim-schematic-sans/font.js, the same file as a data URL for the editor.

The core test `layout::text::tests::table_and_font_come_from_one_run` and the plugin test
"the sheet draws with the font the core measured" fail when one of the three files is replaced
without the others.

Pretendard is under the SIL Open Font License 1.1. The file is renamed because the license
reserves the original name for the unmodified font. The source is not kept in this repository:

    npm pack pretendard@1.3.9        dist/web/variable/woff2/PretendardVariable.woff2

Needs Python with fonttools, brotli and uharfbuzz.
"""
import argparse
import base64
import hashlib
import io
import itertools
import random
from pathlib import Path

import uharfbuzz as hb
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parent.parent.parent
OUT = ROOT / "crates" / "litzsim-core" / "src" / "layout" / "text"
PLUGIN = ROOT / "plugin" / "vendor" / "litzsim-schematic-sans" / "font.js"
FAMILY = "LitzSim Schematic Sans"
SOURCE_SHA256 = "9599f12fd42fc0bce1cd50b47a0c022e108d7aa64dd0d1bb0ed44f3282d900b4"
# Printable ASCII covers part names and formulas. The rest is what the core writes into values
# and terminal names: the degree sign, micro, the middle dot of a polynomial, ohm, the Greek
# terminal names, the en dash of a range, the minus of a polarity mark and the arrow of a step.
CHARACTERS = [chr(code) for code in range(0x20, 0x7F)] + list("°µ·Ωαβθφ–−→")
# Values and terminal names, part names, polarity marks.
WEIGHTS = (400, 600, 700)
# The features a browser applies without being asked, less the contextual ones (`calt`, `clig`):
# they would draw `1x2` as 1×2 and `->` as an arrow, and a name must read as it was typed. Both
# screens turn them off as well. `cv08` is baked into the character map.
FEATURES = ["ccmp", "kern", "locl", "mark", "mkmk", "rlig"]


def bake(font: TTFont, feature: str) -> None:
    """Make the single substitutions of `feature` the glyphs the characters map to."""
    table = font["GSUB"].table
    swaps = {}
    for record in table.FeatureList.FeatureRecord:
        if record.FeatureTag != feature:
            continue
        for index in record.Feature.LookupListIndex:
            for sub in table.LookupList.Lookup[index].SubTable:
                swaps.update(getattr(sub, "ExtSubTable", sub).mapping)
    for cmap in font["cmap"].tables:
        if cmap.isUnicode():
            for code, glyph in cmap.cmap.items():
                cmap.cmap[code] = swaps.get(glyph, glyph)


def cut(source: Path) -> bytes:
    font = TTFont(source)
    bake(font, "cv08")
    font = instancer.instantiateVariableFont(font, {"wght": (WEIGHTS[0], WEIGHTS[-1])})
    options = subset.Options()
    options.layout_features = FEATURES
    options.hinting = False
    # Copyright, names, version and the license with its address.
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=[ord(char) for char in CHARACTERS])
    subsetter.subset(font)
    missing = [char for char in CHARACTERS if ord(char) not in font.getBestCmap()]
    if missing:
        raise SystemExit(f"The source lacks {missing}")
    for record in font["name"].names:
        if record.nameID in (1, 3, 4):
            record.string = FAMILY
        elif record.nameID == 6:
            record.string = FAMILY.replace(" ", "")
    font.flavor = "woff2"
    # The same source gives the same bytes on any day.
    font.recalcTimestamp = False
    packed = io.BytesIO()
    font.save(packed)
    return packed.getvalue()


class Shaper:
    """Text advances in font units, as a browser shapes them with its default features."""

    def __init__(self, woff2: bytes):
        font = TTFont(io.BytesIO(woff2))
        font.flavor = None
        plain = io.BytesIO()
        font.save(plain)
        self.face = hb.Face(plain.getvalue())
        self.fonts = {}
        for weight in WEIGHTS:
            self.fonts[weight] = hb.Font(self.face)
            self.fonts[weight].set_variations({"wght": weight})

    def advance(self, text: str, weight: int) -> int:
        buffer = hb.Buffer()
        buffer.add_str(text)
        buffer.guess_segment_properties()
        hb.shape(self.fonts[weight], buffer)
        return sum(position.x_advance for position in buffer.glyph_positions)


def measure(shaper: Shaper):
    advances = {char: [shaper.advance(char, weight) for weight in WEIGHTS] for char in CHARACTERS}
    pairs = {}
    for first, second in itertools.product(CHARACTERS, repeat=2):
        shift = [
            shaper.advance(first + second, weight) - advances[first][index] - advances[second][index]
            for index, weight in enumerate(WEIGHTS)
        ]
        if any(shift):
            pairs[first, second] = shift
    return advances, pairs


def worst_error(shaper: Shaper, advances, pairs) -> tuple[int, str]:
    """The largest gap, in font units, between the table and shaping whole words.

    Every word of three characters and 20000 longer ones: a shaping rule that looks further
    than a pair would show here.
    """
    rng = random.Random(1037)
    words = [first + second + third for first, second, third in itertools.product(CHARACTERS, repeat=3)]
    words += ["".join(rng.choices(CHARACTERS, k=rng.randint(4, 12))) for _ in range(20000)]
    worst = (0, "")
    for word in words:
        for index, weight in enumerate(WEIGHTS):
            table = sum(advances[char][index] for char in word)
            table += sum(pairs.get(pair, (0, 0, 0))[index] for pair in zip(word, word[1:]))
            worst = max(worst, (abs(table - shaper.advance(word, weight)), word))
    return worst


def rust_char(char: str) -> str:
    return {"'": r"'\''", "\\": r"'\\'"}.get(char, f"'{char}'")


def table(woff2: bytes, units: int, advances, pairs) -> str:
    row = lambda values: ", ".join(str(value) for value in values)
    lines = [
        "//! Written by tools/schematic/font.py. Do not edit by hand.",
        "//!",
        "//! Advances of litzsim-schematic-sans.woff2 in font units: one column for each weight.",
        "",
        f"pub(super) const UNITS_PER_EM: i64 = {units};",
        f"pub(super) const WEIGHTS: [u16; {len(WEIGHTS)}] = [{row(WEIGHTS)}];",
        "/// SHA-256 of the font file these numbers were measured from.",
        "#[cfg(test)]",
        "pub(super) const FONT_SHA256: &str =",
        f'    "{hashlib.sha256(woff2).hexdigest()}";',
        "/// Sorted by character.",
        "#[rustfmt::skip]",
        f"pub(super) const ADVANCES: [(char, [i16; {len(WEIGHTS)}]); {len(advances)}] = [",
        *(f"    ({rust_char(char)}, [{row(advances[char])}])," for char in sorted(advances)),
        "];",
        "/// What a pair adds to the sum of its two advances. Sorted by pair.",
        "#[rustfmt::skip]",
        f"pub(super) const PAIRS: [((char, char), [i16; {len(WEIGHTS)}]); {len(pairs)}] = [",
        *(f"    (({rust_char(a)}, {rust_char(b)}), [{row(pairs[a, b])}])," for a, b in sorted(pairs)),
        "];",
        "",
    ]
    return "\n".join(lines)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--source", type=Path, required=True, help="PretendardVariable.woff2 of Pretendard 1.3.9")
    args = parser.parse_args()
    found = hashlib.sha256(args.source.read_bytes()).hexdigest()
    if found != SOURCE_SHA256:
        raise SystemExit(f"Not the Pretendard 1.3.9 variable font: SHA-256 {found}")

    woff2 = cut(args.source)
    shaper = Shaper(woff2)
    advances, pairs = measure(shaper)
    error, word = worst_error(shaper, advances, pairs)
    if error:
        raise SystemExit(f"The table is {error} font units off the shaped width of {word!r}")
    OUT.mkdir(exist_ok=True)
    (OUT / "litzsim-schematic-sans.woff2").write_bytes(woff2)
    (OUT / "metrics.rs").write_text(table(woff2, shaper.face.upem, advances, pairs), encoding="utf-8", newline="\n")
    PLUGIN.parent.mkdir(parents=True, exist_ok=True)
    PLUGIN.write_text(
        f"// Generated by tools/schematic/font.py. {FAMILY} is a subset of Pretendard Variable 1.3.9\n"
        "// (SIL Open Font License 1.1); its notice is NOTICE.txt beside the font in\n"
        "// crates/litzsim-core/src/layout/text/ and beside this file in the plugin bundle.\n"
        f'export const SCHEMATIC_FONT = "data:font/woff2;base64,{base64.b64encode(woff2).decode()}";\n',
        encoding="utf-8", newline="\n")
    print(f"litzsim-schematic-sans.woff2: {len(woff2)} bytes, {len(advances)} characters, {len(pairs)} pairs")


if __name__ == "__main__":
    main()
