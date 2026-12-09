"""Turn Litzio Host captures into the landing page's images.

    python tools/site/images.py <captures-dir>

<captures-dir> holds six 2880x1800 PNG captures taken from a real Litzio Host
(1440x900 viewport at 2x), named shot-{editor,popover,wave}-{dark,light}.png.
site/README.md says how they are taken. Writes into site/assets/:

- shot-*-{1440,2880}.{avif,webp}: the screens at two widths.
- og.jpg, og-en.jpg: the share images (Korean and English), built from the dark waveform capture.
- favicon-48.png, icon-180.png: raster copies of the mark in favicon.svg.

Needs Python with Pillow (AVIF and WebP support) and the fonts made by tools/site/fonts.py.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

SITE = Path(__file__).resolve().parent.parent.parent / "site"
ASSETS = SITE / "assets"
SHOTS = ("editor", "popover", "wave")
THEMES = ("dark", "light")
BACKGROUND = (8, 9, 12)
AMBER, ORANGE = (255, 192, 110), (255, 111, 60)


def screens(captures: Path) -> None:
    for shot in SHOTS:
        for theme in THEMES:
            source = captures / f"shot-{shot}-{theme}.png"
            image = Image.open(source).convert("RGB")
            if image.size != (2880, 1800):
                raise SystemExit(f"shot-{shot}-{theme}.png is {image.size}, expected 2880x1800")
            for width in (2880, 1440):
                stem = ASSETS / f"shot-{shot}-{theme}-{width}"
                made = [stem.with_suffix(suffix) for suffix in (".avif", ".webp")]
                if all(path.exists() and path.stat().st_mtime > source.stat().st_mtime for path in made):
                    continue  # the slow AVIF encode is skipped when the capture has not changed
                sized = image if width == 2880 else image.resize((1440, 900), Image.LANCZOS)
                sized.save(stem.with_suffix(".avif"), quality=62 if width == 1440 else 52, speed=2)
                sized.save(stem.with_suffix(".webp"), quality=84 if width == 1440 else 74, method=6)


def gradient(size: tuple[int, int]) -> Image.Image:
    width, height = size
    ramp = Image.linear_gradient("L").rotate(-45, expand=True).resize(size)
    return Image.composite(Image.new("RGB", size, ORANGE), Image.new("RGB", size, AMBER), ramp)


def mark(size: int) -> Image.Image:
    """The mark from favicon.svg: a rounded dark tile with a PWM pulse."""
    scale = 8
    side = size * scale
    unit = side / 64
    tile = Image.new("L", (side, side), 0)
    ImageDraw.Draw(tile).rounded_rectangle((0, 0, side - 1, side - 1), radius=15 * unit, fill=255)
    pulse = Image.new("L", (side, side), 0)
    draw = ImageDraw.Draw(pulse)
    points = [(11, 42), (20, 42), (20, 22), (31, 22), (31, 42), (42, 42), (42, 22), (53, 22)]
    points = [(x * unit, y * unit) for x, y in points]
    stroke = 5.5 * unit
    draw.line(points, fill=255, width=round(stroke), joint="curve")
    for x, y in points:
        draw.ellipse((x - stroke / 2, y - stroke / 2, x + stroke / 2, y + stroke / 2), fill=255)
    image = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    image.paste(Image.new("RGB", (side, side), (11, 13, 17)), mask=tile)
    image.paste(gradient((side, side)), mask=pulse)
    return image.resize((size, size), Image.LANCZOS)


def font(size: int, weight: int) -> ImageFont.FreeTypeFont:
    face = ImageFont.truetype(str(SITE / "fonts" / "litzsim-site-sans-page.woff2"), size)
    face.set_variation_by_axes([weight])
    return face


SHARE = {
    "og.jpg": (("사람과 AI가", "같은 회로를", "다룹니다."), "전력전자 회로 시뮬레이터 · Litzio 플러그인", 68),
    "og-en.jpg": (("People and AI,", "on the same", "circuit."), "Power electronics simulator · Litzio plugin", 62),
}


def share_image(captures: Path, name: str) -> None:
    (first, second, third), tagline, size = SHARE[name]
    width, height = 1200, 630
    canvas = Image.new("RGB", (width, height), BACKGROUND)

    glow = Image.new("RGB", (width, height), BACKGROUND)
    draw = ImageDraw.Draw(glow)
    draw.ellipse((620, -260, 1320, 360), fill=(74, 44, 22))
    draw.ellipse((-260, 330, 420, 900), fill=(20, 34, 66))
    canvas = Image.blend(canvas, glow.filter(ImageFilter.GaussianBlur(140)), 0.9)

    # The graphs and the cursor table of the real waveform screen, bleeding off the right edge.
    capture = Image.open(captures / "shot-wave-dark.png").convert("RGB")
    crop = capture.crop((150, 290, 2850, 1760))
    shot_width = 760
    shot = crop.resize((shot_width, round(crop.height * shot_width / crop.width)), Image.LANCZOS)
    mask = Image.new("L", shot.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, shot.width + 40, shot.height - 1), radius=18, fill=255)
    left, top = 520, 132
    shadow = Image.new("L", (width, height), 0)
    ImageDraw.Draw(shadow).rounded_rectangle((left, top + 24, width + 40, top + shot.height + 24), radius=18, fill=190)
    canvas.paste(Image.new("RGB", (width, height), (0, 0, 0)), mask=shadow.filter(ImageFilter.GaussianBlur(34)))
    canvas.paste(shot, (left, top), mask)
    ImageDraw.Draw(canvas).rounded_rectangle(
        (left, top, width + 40, top + shot.height), radius=18, outline=(58, 63, 74), width=1
    )

    # A dark veil under the words keeps them readable over the screen's left edge.
    veil = Image.new("L", (width, height), 0)
    ImageDraw.Draw(veil).rectangle((0, 0, 560, height), fill=255)
    veil = veil.filter(ImageFilter.GaussianBlur(60))
    canvas.paste(Image.new("RGB", (width, height), BACKGROUND), mask=veil.point(lambda value: value * 0.82))

    draw = ImageDraw.Draw(canvas)
    canvas.paste(mark(56), (72, 84), mark(56))
    draw.text((142, 88), "LitzSim", font=font(40, 700), fill=(242, 244, 247))
    draw.text((72, 226), first, font=font(size, 760), fill=(242, 244, 247))
    words = Image.new("L", (width, height), 0)
    ImageDraw.Draw(words).text((72, 310), second, font=font(size, 760), fill=255)
    canvas.paste(gradient((width, height)), mask=words)
    draw.text((72, 394), third, font=font(size, 760), fill=(242, 244, 247))
    draw.text((72, 512), tagline, font=font(24, 500), fill=(167, 176, 189))
    canvas.save(ASSETS / name, quality=86, optimize=True, progressive=True)


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    captures = Path(sys.argv[1])
    screens(captures)
    mark(48).save(ASSETS / "favicon-48.png", optimize=True)
    solid = Image.new("RGB", (180, 180), (11, 13, 17))
    solid.paste(mark(180), mask=mark(180))
    solid.save(ASSETS / "icon-180.png", optimize=True)
    for name in SHARE:
        share_image(captures, name)
    for path in sorted(ASSETS.glob("*")):
        if path.suffix in (".avif", ".webp", ".jpg", ".png"):
            print(f"{path.name}: {path.stat().st_size / 1024:.1f} KiB")


if __name__ == "__main__":
    main()
