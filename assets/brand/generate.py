"""Generates every SoundMixir brand asset from one set of shapes.

The mark is a studio microphone whose capsule is a flask: "Mixir" reads as
"elixir", and the liquid's surface is a sound wave, two audio streams poured
into one mic. Geometry lives in a 1024-unit square; every output is drawn from
it, supersampled, then downscaled, so the SVG, PNGs and ICO always agree.

Run from anywhere:  python assets/brand/generate.py
Needs Pillow only. Fonts come from C:/Windows/Fonts.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

OUTPUT_DIR = Path(__file__).resolve().parent
FONT_DIR = Path("C:/Windows/Fonts")

INK_DEEP = (7, 6, 26)
INK_LIGHT = (34, 26, 92)
CYAN = (34, 211, 238)
VIOLET = (139, 92, 246)
MAGENTA = (240, 71, 155)
GLOW = (124, 58, 237)
PAPER = (245, 243, 255)
MUTED = (167, 160, 214)

LIQUID_STOPS = [(0.0, CYAN), (0.55, VIOLET), (1.0, MAGENTA)]
TILE_STOPS = [(0.0, INK_LIGHT), (1.0, INK_DEEP)]
PANEL_STOPS = [(0.0, (20, 15, 56)), (1.0, INK_DEEP)]

ICON_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]


@dataclass(frozen=True)
class MarkGeometry:
    """The mark's shapes in 1024-unit space. Small icons use bolder strokes."""

    stroke: float
    wave_amplitude: float
    show_bubbles: bool
    show_glow: bool
    vertical_offset: float = 36
    tile_inset: float = 48
    tile_radius: float = 224
    capsule_left: float = 362
    capsule_right: float = 662
    capsule_top: float = 150
    capsule_bottom: float = 600
    liquid_level: float = 400
    wave_period: float = 210
    yoke_center_y: float = 420
    yoke_radius: float = 262
    stem_bottom: float = 790
    base_half_width: float = 140

    @property
    def capsule_radius(self) -> float:
        return (self.capsule_right - self.capsule_left) / 2


DETAILED = MarkGeometry(stroke=44, wave_amplitude=24, show_bubbles=True, show_glow=True)
COMPACT = MarkGeometry(
    stroke=70,
    wave_amplitude=34,
    show_bubbles=False,
    show_glow=False,
    tile_inset=24,
    tile_radius=200,
    liquid_level=410,
)


def geometry_for(size: int) -> MarkGeometry:
    return COMPACT if size <= 32 else DETAILED


# ---------------------------------------------------------------- colour helpers


def interpolate_stops(stops: list[tuple[float, tuple[int, int, int]]], t: float) -> tuple[int, int, int]:
    t = min(max(t, 0.0), 1.0)
    for (start, start_colour), (end, end_colour) in zip(stops, stops[1:]):
        if t <= end:
            local = (t - start) / (end - start)
            return tuple(round(a + (b - a) * local) for a, b in zip(start_colour, end_colour))
    return stops[-1][1]


def linear_gradient(size: tuple[int, int], stops, angle_degrees: float) -> Image.Image:
    """An RGBA gradient running along angle_degrees (0 = left to right, 90 = top to bottom)."""
    width, height = size
    diagonal = math.ceil(math.hypot(width, height))
    strip = Image.new("RGBA", (diagonal, 1))
    strip.putdata([(*interpolate_stops(stops, x / (diagonal - 1)), 255) for x in range(diagonal)])
    square = strip.resize((diagonal, diagonal), Image.Resampling.NEAREST)
    rotated = square.rotate(-angle_degrees, resample=Image.Resampling.BICUBIC)
    left = (diagonal - width) // 2
    top = (diagonal - height) // 2
    return rotated.crop((left, top, left + width, top + height))


def fill_through_mask(canvas: Image.Image, paint: Image.Image, mask: Image.Image) -> None:
    layer = paint.copy()
    layer.putalpha(mask)
    canvas.alpha_composite(layer)


def blank_mask(size: int) -> Image.Image:
    return Image.new("L", (size, size), 0)


# ---------------------------------------------------------------- the mark


def wave_y(geometry: MarkGeometry, x: float) -> float:
    centre = (geometry.capsule_left + geometry.capsule_right) / 2
    phase = 2 * math.pi * (x - centre) / geometry.wave_period
    return geometry.liquid_level + geometry.wave_amplitude * math.sin(phase + 0.6)


def wave_points(geometry: MarkGeometry, samples: int = 64) -> list[tuple[float, float]]:
    left, right = geometry.capsule_left, geometry.capsule_right
    return [(left + (right - left) * i / samples, wave_y(geometry, left + (right - left) * i / samples)) for i in range(samples + 1)]


def draw_mark(pixel_size: int, geometry: MarkGeometry, with_tile: bool = True) -> Image.Image:
    """Renders the mark at pixel_size, supersampled for clean edges."""
    supersample = 8 if pixel_size <= 64 else 4 if pixel_size <= 512 else 2
    canvas_size = pixel_size * supersample
    unit = canvas_size / 1024
    dy = geometry.vertical_offset

    def box(left, top, right, bottom):
        return [left * unit, (top + dy) * unit, right * unit, (bottom + dy) * unit]

    canvas = Image.new("RGBA", (canvas_size, canvas_size), (0, 0, 0, 0))

    if with_tile:
        inset = geometry.tile_inset
        tile_mask = blank_mask(canvas_size)
        ImageDraw.Draw(tile_mask).rounded_rectangle(
            [inset * unit, inset * unit, (1024 - inset) * unit, (1024 - inset) * unit],
            radius=geometry.tile_radius * unit,
            fill=255,
        )
        fill_through_mask(canvas, linear_gradient(canvas.size, TILE_STOPS, 55), tile_mask)
        if geometry.show_glow:
            glow = Image.new("RGBA", canvas.size, (*GLOW, 0))
            glow_mask = blank_mask(canvas_size)
            ImageDraw.Draw(glow_mask).ellipse(box(232, 300, 792, 760), fill=150)
            glow_mask = glow_mask.filter(ImageFilter.GaussianBlur(110 * unit))
            glow_mask = Image.composite(glow_mask, blank_mask(canvas_size), tile_mask)
            fill_through_mask(canvas, glow, glow_mask)
            rim = blank_mask(canvas_size)
            ImageDraw.Draw(rim).rounded_rectangle(
                [inset * unit, inset * unit, (1024 - inset) * unit, (1024 - inset) * unit],
                radius=geometry.tile_radius * unit,
                outline=40,
                width=max(1, round(6 * unit)),
            )
            fill_through_mask(canvas, Image.new("RGBA", canvas.size, (*PAPER, 255)), rim)

    half_stroke = geometry.stroke / 2
    capsule_box = box(geometry.capsule_left, geometry.capsule_top, geometry.capsule_right, geometry.capsule_bottom)

    liquid_mask = blank_mask(canvas_size)
    liquid_draw = ImageDraw.Draw(liquid_mask)
    surface = [(x * unit, (y + dy) * unit) for x, y in wave_points(geometry)]
    bottom = (geometry.capsule_bottom + dy) * unit
    liquid_draw.polygon(surface + [(capsule_box[2], bottom), (capsule_box[0], bottom)], fill=255)
    capsule_inside = blank_mask(canvas_size)
    ImageDraw.Draw(capsule_inside).rounded_rectangle(capsule_box, radius=geometry.capsule_radius * unit, fill=255)
    liquid_mask = Image.composite(liquid_mask, blank_mask(canvas_size), capsule_inside)
    liquid_paint = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    liquid_box = [round(v) for v in capsule_box]
    liquid_box[1] = round((geometry.liquid_level - geometry.wave_amplitude + dy) * unit)
    liquid_paint.paste(
        linear_gradient((liquid_box[2] - liquid_box[0], liquid_box[3] - liquid_box[1]), LIQUID_STOPS, 80),
        (liquid_box[0], liquid_box[1]),
    )
    fill_through_mask(canvas, liquid_paint, liquid_mask)

    if geometry.show_bubbles:
        bubbles = blank_mask(canvas_size)
        bubble_draw = ImageDraw.Draw(bubbles)
        for cx, cy, r in [(468, 322, 17), (548, 262, 12), (494, 214, 8)]:
            bubble_draw.ellipse(box(cx - r, cy - r, cx + r, cy + r), fill=235)
        fill_through_mask(canvas, Image.new("RGBA", canvas.size, (*CYAN, 255)), bubbles)

    strokes = blank_mask(canvas_size)
    stroke_draw = ImageDraw.Draw(strokes)
    stroke_width = round(geometry.stroke * unit)
    stroke_draw.rounded_rectangle(
        box(
            geometry.capsule_left - half_stroke,
            geometry.capsule_top - half_stroke,
            geometry.capsule_right + half_stroke,
            geometry.capsule_bottom + half_stroke,
        ),
        radius=(geometry.capsule_radius + half_stroke) * unit,
        outline=255,
        width=stroke_width,
    )
    outer = geometry.yoke_radius + half_stroke
    stroke_draw.arc(
        box(512 - outer, geometry.yoke_center_y - outer, 512 + outer, geometry.yoke_center_y + outer),
        start=0,
        end=180,
        fill=255,
        width=stroke_width,
    )
    for end_x in (512 - geometry.yoke_radius, 512 + geometry.yoke_radius):
        stroke_draw.ellipse(
            box(end_x - half_stroke, geometry.yoke_center_y - half_stroke, end_x + half_stroke, geometry.yoke_center_y + half_stroke),
            fill=255,
        )
    yoke_bottom = geometry.yoke_center_y + geometry.yoke_radius
    stroke_draw.rectangle(box(512 - half_stroke, yoke_bottom, 512 + half_stroke, geometry.stem_bottom), fill=255)
    stroke_draw.rounded_rectangle(
        box(
            512 - geometry.base_half_width,
            geometry.stem_bottom - half_stroke,
            512 + geometry.base_half_width,
            geometry.stem_bottom + half_stroke,
        ),
        radius=half_stroke * unit,
        fill=255,
    )
    fill_through_mask(canvas, Image.new("RGBA", canvas.size, (*PAPER, 255)), strokes)

    return canvas.resize((pixel_size, pixel_size), Image.Resampling.LANCZOS)


def mark_svg(geometry: MarkGeometry) -> str:
    """The detailed mark as a resolution-independent SVG, drawn from the same numbers."""
    g = geometry
    dy = g.vertical_offset
    s = g.stroke
    h = s / 2

    def hex_colour(rgb):
        return "#%02X%02X%02X" % rgb

    surface = " ".join(f"L{x:.1f},{y + dy:.1f}" for x, y in wave_points(g)[1:])
    first_x, first_y = wave_points(g)[0]
    bottom = g.capsule_bottom + dy
    liquid_path = f"M{first_x:.1f},{first_y + dy:.1f} {surface} L{g.capsule_right},{bottom} L{g.capsule_left},{bottom} Z"
    yoke_left = 512 - g.yoke_radius
    yoke_right = 512 + g.yoke_radius
    yoke_y = g.yoke_center_y + dy
    yoke_bottom = g.yoke_center_y + g.yoke_radius + dy
    bubbles = "".join(
        f'<circle cx="{cx}" cy="{cy + dy}" r="{r}" fill="{hex_colour(CYAN)}" opacity="0.92"/>'
        for cx, cy, r in [(468, 322, 17), (548, 262, 12), (494, 214, 8)]
    )
    inset = g.tile_inset
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <title>SoundMixir</title>
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="{hex_colour(INK_LIGHT)}"/>
      <stop offset="1" stop-color="{hex_colour(INK_DEEP)}"/>
    </linearGradient>
    <linearGradient id="liquid" x1="0.35" y1="0" x2="0.65" y2="1" gradientUnits="objectBoundingBox">
      <stop offset="0" stop-color="{hex_colour(CYAN)}"/>
      <stop offset="0.55" stop-color="{hex_colour(VIOLET)}"/>
      <stop offset="1" stop-color="{hex_colour(MAGENTA)}"/>
    </linearGradient>
    <radialGradient id="glow" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="{hex_colour(GLOW)}" stop-opacity="0.55"/>
      <stop offset="1" stop-color="{hex_colour(GLOW)}" stop-opacity="0"/>
    </radialGradient>
    <clipPath id="capsule">
      <rect x="{g.capsule_left}" y="{g.capsule_top + dy}" width="{g.capsule_right - g.capsule_left}" height="{g.capsule_bottom - g.capsule_top}" rx="{g.capsule_radius}"/>
    </clipPath>
  </defs>
  <rect x="{inset}" y="{inset}" width="{1024 - 2 * inset}" height="{1024 - 2 * inset}" rx="{g.tile_radius}" fill="url(#tile)"/>
  <ellipse cx="512" cy="{530 + dy}" rx="330" ry="330" fill="url(#glow)"/>
  <rect x="{inset + 3}" y="{inset + 3}" width="{1024 - 2 * inset - 6}" height="{1024 - 2 * inset - 6}" rx="{g.tile_radius - 3}" fill="none" stroke="{hex_colour(PAPER)}" stroke-opacity="0.16" stroke-width="6"/>
  <g clip-path="url(#capsule)">
    <path d="{liquid_path}" fill="url(#liquid)"/>
  </g>
  {bubbles}
  <g fill="none" stroke="{hex_colour(PAPER)}" stroke-width="{s}" stroke-linecap="round">
    <rect x="{g.capsule_left - h}" y="{g.capsule_top - h + dy}" width="{g.capsule_right - g.capsule_left + s}" height="{g.capsule_bottom - g.capsule_top + s}" rx="{g.capsule_radius + h}"/>
    <path d="M{yoke_left},{yoke_y} A{g.yoke_radius},{g.yoke_radius} 0 0 0 {yoke_right},{yoke_y}"/>
    <path d="M512,{yoke_bottom} V{g.stem_bottom + dy}" stroke-linecap="butt"/>
    <path d="M{512 - g.base_half_width + h},{g.stem_bottom + dy} H{512 + g.base_half_width - h}"/>
  </g>
</svg>
"""


# ---------------------------------------------------------------- wordmark artwork


def font(file_name: str, size: int, variation: str | None = None) -> ImageFont.FreeTypeFont:
    loaded = ImageFont.truetype(str(FONT_DIR / file_name), size)
    if variation:
        loaded.set_variation_by_name(variation)
    return loaded


def gradient_text(canvas: Image.Image, origin: tuple[float, float], text: str, typeface, stops) -> None:
    mask = Image.new("L", canvas.size, 0)
    ImageDraw.Draw(mask).text(origin, text, font=typeface, fill=255, anchor="ls")
    left, top, right, bottom = mask.getbbox()
    paint = linear_gradient((right - left, bottom - top), stops, 20)
    layer = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    layer.paste(paint, (left, top))
    layer.putalpha(mask)
    canvas.alpha_composite(layer)


def draw_wave_field(canvas: Image.Image, scale: float, from_x: float) -> None:
    """Faint sound waves flowing out of the mark across the banner."""
    width, height = canvas.size
    field = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(field)
    centre_y = height * 0.5
    for index, (colour, amplitude, period, phase, alpha) in enumerate(
        [
            (CYAN, 46, 420, 0.0, 70),
            (VIOLET, 70, 610, 1.4, 60),
            (MAGENTA, 30, 300, 2.6, 50),
        ]
    ):
        points = []
        x = from_x
        while x <= width:
            fade_in = min(1.0, (x - from_x) / (420 * scale))
            y = centre_y + fade_in * amplitude * scale * math.sin(2 * math.pi * (x / scale) / period + phase)
            points.append((x, y))
            x += 3
        draw.line(points, fill=(*colour, alpha), width=round((4 - index) * scale), joint="curve")
    canvas.alpha_composite(field.filter(ImageFilter.GaussianBlur(1.2 * scale)))


def rounded_panel(size: tuple[int, int], radius: float) -> tuple[Image.Image, Image.Image]:
    panel = linear_gradient(size, PANEL_STOPS, 20)
    mask = Image.new("L", size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, size[0] - 1, size[1] - 1], radius=radius, fill=255)
    return panel, mask


@dataclass(frozen=True)
class LockupLayout:
    """Where a lockup is used decides its frame: README banners float, social cards bleed."""

    width: int
    height: int
    corner_radius: float
    show_waves: bool


TAGLINE = "Play any app through your microphone."
CHIPS = ["No sound files", "No virtual cable", "Windows 10 & 11"]
BANNER = LockupLayout(width=1600, height=440, corner_radius=36, show_waves=True)
SOCIAL_CARD = LockupLayout(width=1280, height=640, corner_radius=0, show_waves=False)


def draw_lockup(layout: LockupLayout, supersample: int) -> Image.Image:
    """Mark, wordmark, tagline and feature chips on the brand's dark panel."""
    width, height = layout.width * supersample, layout.height * supersample
    scale = supersample * layout.width / 1600
    tagline, chips = TAGLINE, CHIPS
    panel, mask = rounded_panel((width, height), layout.corner_radius * scale)
    canvas = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    fill_through_mask(canvas, panel, mask)

    glow = Image.new("L", canvas.size, 0)
    ImageDraw.Draw(glow).ellipse([-0.10 * width, -0.4 * height, 0.45 * width, 1.4 * height], fill=110)
    glow = glow.filter(ImageFilter.GaussianBlur(160 * scale))
    fill_through_mask(canvas, Image.new("RGBA", canvas.size, (*GLOW, 255)), Image.composite(glow, Image.new("L", canvas.size, 0), mask))

    mark_size = round(height * 0.62)
    mark_left = round(height * 0.19)
    wordmark = font("bahnschrift.ttf", round(132 * scale), "Bold")
    text_left = mark_left + mark_size + 56 * scale
    wordmark_right = text_left + ImageDraw.Draw(canvas).textlength("SoundMixir", font=wordmark)
    if layout.show_waves:
        draw_wave_field(canvas, scale, from_x=wordmark_right - 60 * scale)
    mark = draw_mark(mark_size, DETAILED)
    canvas.alpha_composite(mark, (mark_left, (height - mark_size) // 2))

    baseline = height * 0.47
    draw = ImageDraw.Draw(canvas)
    draw.text((text_left, baseline), "Sound", font=wordmark, fill=(*PAPER, 255), anchor="ls")
    sound_width = draw.textlength("Sound", font=wordmark)
    gradient_text(canvas, (text_left + sound_width, baseline), "Mixir", wordmark, LIQUID_STOPS)

    tagline_font = font("segoeuisl.ttf", round(40 * scale))
    draw.text((text_left + 4 * scale, baseline + 66 * scale), tagline, font=tagline_font, fill=(*PAPER, 230), anchor="ls")

    chip_layer = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    chip_draw = ImageDraw.Draw(chip_layer)
    chip_font = font("seguisb.ttf", round(23 * scale))
    chip_x = text_left + 4 * scale
    chip_top = baseline + 108 * scale
    chip_height = 46 * scale
    for chip in chips:
        text_width = draw.textlength(chip, font=chip_font)
        chip_width = text_width + 40 * scale
        chip_draw.rounded_rectangle(
            [chip_x, chip_top, chip_x + chip_width, chip_top + chip_height],
            radius=chip_height / 2,
            fill=(*PAPER, 18),
            outline=(*MUTED, 90),
            width=max(1, round(1.5 * scale)),
        )
        chip_draw.text((chip_x + chip_width / 2, chip_top + chip_height / 2), chip, font=chip_font, fill=(*PAPER, 235), anchor="mm")
        chip_x += chip_width + 14 * scale
    canvas.alpha_composite(chip_layer)

    canvas.putalpha(Image.composite(canvas.getchannel("A"), Image.new("L", canvas.size, 0), mask))
    return canvas


def render_lockup(layout: LockupLayout) -> Image.Image:
    big = draw_lockup(layout, supersample=2)
    return big.resize((layout.width, layout.height), Image.Resampling.LANCZOS)


# ---------------------------------------------------------------- outputs


def write_icon(path: Path) -> None:
    frames = [draw_mark(size, geometry_for(size)) for size in ICON_SIZES]
    largest = frames[-1]
    largest.save(path, format="ICO", sizes=[(s, s) for s in ICON_SIZES], append_images=frames[:-1])


def main() -> None:
    (OUTPUT_DIR / "soundmixir-mark.svg").write_text(mark_svg(DETAILED), encoding="utf-8")
    draw_mark(1024, DETAILED).save(OUTPUT_DIR / "soundmixir-mark-1024.png", optimize=True)
    draw_mark(256, DETAILED).save(OUTPUT_DIR / "soundmixir-mark-256.png", optimize=True)
    write_icon(OUTPUT_DIR / "soundmixir.ico")

    render_lockup(BANNER).save(OUTPUT_DIR / "banner.png", optimize=True)
    render_lockup(SOCIAL_CARD).save(OUTPUT_DIR / "social-preview.png", optimize=True)

    sheet = Image.new("RGBA", (sum(ICON_SIZES) + 16 * (len(ICON_SIZES) + 1), 256 + 32), (240, 240, 244, 255))
    x = 16
    for size in ICON_SIZES:
        sheet.alpha_composite(draw_mark(size, geometry_for(size)), (x, 16 + 256 - size))
        x += size + 16
    sheet.save(OUTPUT_DIR / "icon-sizes.png", optimize=True)


if __name__ == "__main__":
    main()
