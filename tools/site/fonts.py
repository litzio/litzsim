"""Cut the landing page's web fonts down to the characters the page uses.

    python tools/site/fonts.py --sans PretendardVariable.woff2 --mono jetbrains-mono-latin-wght-normal.woff2

Writes into site/fonts/:

- litzsim-site-sans-page.woff2: Pretendard Variable, only the characters found in the page.
- litzsim-site-mono-page.woff2: JetBrains Mono (variable, Latin), only the characters found.
- fonts.css: the two @font-face rules with matching unicode-range.

Both fonts are under the SIL Open Font License 1.1. The files are renamed because the
license reserves the original name for the unmodified font. Rerun after editing the copy:
tools/site/check.mjs fails when the page shows a character the sans file lacks.

Where to get the sources (not kept in this repository):

    npm pack pretendard@1.3.9                           dist/web/variable/woff2/PretendardVariable.woff2
    npm pack @fontsource-variable/jetbrains-mono        files/jetbrains-mono-latin-wght-normal.woff2

Needs Python with fonttools and brotli.
"""
import argparse
import re
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

SITE = Path(__file__).resolve().parent.parent.parent / "site"
SANS = "LitzSim Site Sans"
MONO = "LitzSim Site Mono"


def page_characters() -> set[int]:
    files = [
        SITE / "index.html",
        SITE / "en" / "index.html",
        SITE / "css" / "site.css",
        *sorted((SITE / "js").glob("*.js")),
        *sorted((SITE / "data").glob("*.json")),
    ]
    text = "".join(path.read_text(encoding="utf-8") for path in files if path.exists())
    text = re.sub(r"<!--.*?-->|/\*.*?\*/", "", text, flags=re.S)
    # Printable ASCII is always kept so that numbers and names written by script are covered.
    # Box-drawing rules only appear in source comments.
    return ({ord(char) for char in text if ord(char) > 0x20} | set(range(0x20, 0x7F))) - set(range(0x2500, 0x2580))


def cut(source: Path, wanted: set[int], family: str, name: str) -> set[int]:
    options = subset.Options()
    options.flavor = "woff2"
    options.layout_features = ["*"]
    options.hinting = False
    font = TTFont(source)
    kept = wanted & set(font.getBestCmap())
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=sorted(kept))
    subsetter.subset(font)
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 16):
            record.string = family
        elif record.nameID == 6:
            record.string = family.replace(" ", "")
    font.save(SITE / "fonts" / name)
    return kept


def ranges(codepoints: set[int]) -> str:
    parts, ordered = [], sorted(codepoints)
    start = previous = ordered[0]
    for value in ordered[1:] + [None]:
        if value is not None and value == previous + 1:
            previous = value
            continue
        parts.append(f"U+{start:X}" if start == previous else f"U+{start:X}-{previous:X}")
        if value is not None:
            start = previous = value
    return ", ".join(parts)


def face(family: str, file: str, weight: str, kept: set[int]) -> str:
    return (
        "@font-face {\n"
        f'  font-family: "{family}";\n'
        "  font-style: normal;\n"
        f"  font-weight: {weight};\n"
        "  font-display: swap;\n"
        f'  src: url("{file}") format("woff2");\n'
        f"  unicode-range: {ranges(kept)};\n"
        "}\n"
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sans", type=Path, required=True, help="PretendardVariable.woff2")
    parser.add_argument("--mono", type=Path, required=True, help="JetBrains Mono variable woff2 (Latin)")
    args = parser.parse_args()

    (SITE / "fonts").mkdir(exist_ok=True)
    wanted = page_characters()
    sans = cut(args.sans, wanted, SANS, "litzsim-site-sans-page.woff2")
    mono = cut(args.mono, wanted, MONO, "litzsim-site-mono-page.woff2")
    css = (
        "/* Written by tools/site/fonts.py. Do not edit by hand. */\n"
        + face(SANS, "litzsim-site-sans-page.woff2", "45 920", sans)
        + face(MONO, "litzsim-site-mono-page.woff2", "100 800", mono)
    )
    (SITE / "fonts" / "fonts.css").write_text(css, encoding="utf-8", newline="\n")

    for name in ("litzsim-site-sans-page.woff2", "litzsim-site-mono-page.woff2"):
        print(f"{name}: {(SITE / 'fonts' / name).stat().st_size / 1024:.1f} KiB")
    missing = sorted(wanted - sans)
    if missing:
        print("not in the sans font (the browser falls back):", " ".join(f"U+{c:04X}" for c in missing))


if __name__ == "__main__":
    main()
