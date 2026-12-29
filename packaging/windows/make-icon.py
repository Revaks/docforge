"""Generate DocForge application icons (PNG + ICO) with Pillow."""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[2]
ICON_DIR = ROOT / "rust" / "docforge-desktop" / "icons"
PACKAGING_DIR = ROOT / "packaging" / "windows"
SIZE = 1024

TEAL_TOP = (18, 122, 115)
TEAL_BOTTOM = (42, 179, 168)
WHITE = (255, 255, 255, 255)


def gradient(size: int):
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    pixels = image.load()
    for y in range(size):
        for x in range(size):
            t = (x + y) / (2 * (size - 1))
            pixels[x, y] = (
                round(TEAL_TOP[0] + (TEAL_BOTTOM[0] - TEAL_TOP[0]) * t),
                round(TEAL_TOP[1] + (TEAL_BOTTOM[1] - TEAL_TOP[1]) * t),
                round(TEAL_TOP[2] + (TEAL_BOTTOM[2] - TEAL_TOP[2]) * t),
                255,
            )
    return image


def make_icon() -> Image.Image:
    scale = 2
    canvas_size = SIZE * scale
    tile_padding = int(SIZE * 0.055) * scale
    tile_radius = int(SIZE * 0.215) * scale

    # Rounded tile with a soft shadow.
    mask = Image.new("L", (canvas_size, canvas_size), 0)
    mask_draw = ImageDraw.Draw(mask)
    mask_draw.rounded_rectangle(
        (
            tile_padding,
            tile_padding,
            canvas_size - tile_padding,
            canvas_size - tile_padding,
        ),
        radius=tile_radius,
        fill=255,
    )

    shadow = Image.new("RGBA", (canvas_size, canvas_size), (7, 46, 44, 0))
    shadow.putalpha(mask.filter(ImageFilter.GaussianBlur(28 * scale)))
    shadow = shadow.point(lambda value: int(value * 0.28))
    canvas = Image.new("RGBA", (canvas_size, canvas_size), (0, 0, 0, 0))
    canvas.alpha_composite(shadow, (0, 18 * scale))

    tile = gradient(canvas_size)
    tile.putalpha(mask)
    canvas.alpha_composite(tile)

    # Subtle top-left highlight for a polished, app-icon feel.
    highlight = Image.new("RGBA", (canvas_size, canvas_size), (255, 255, 255, 0))
    highlight_draw = ImageDraw.Draw(highlight)
    inset = int(SIZE * 0.075) * scale
    highlight_draw.rounded_rectangle(
        (inset, inset, canvas_size - inset, canvas_size - inset),
        radius=int(tile_radius * 0.92),
        outline=(255, 255, 255, 40),
        width=int(4 * scale),
    )
    canvas.alpha_composite(highlight)

    # White "D", matching the in-app brand mark.
    font_path = Path(r"C:\Windows\Fonts\segoeuib.ttf")
    if not font_path.is_file():
        font_path = Path(r"C:\Windows\Fonts\arialbd.ttf")
    font = ImageFont.truetype(str(font_path), int(SIZE * 0.70) * scale)
    draw = ImageDraw.Draw(canvas)
    bbox = draw.textbbox((0, 0), "D", font=font)
    text_width = bbox[2] - bbox[0]
    text_height = bbox[3] - bbox[1]
    text_x = (canvas_size - text_width) // 2 - bbox[0]
    text_y = (canvas_size - text_height) // 2 - bbox[1] - int(SIZE * 0.005) * scale

    # Slight letter shadow.
    shadow_layer = Image.new("RGBA", (canvas_size, canvas_size), (0, 0, 0, 0))
    shadow_draw = ImageDraw.Draw(shadow_layer)
    shadow_draw.text(
        (text_x, text_y + int(10 * scale)),
        "D",
        font=font,
        fill=(4, 45, 42, 70),
    )
    shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(10 * scale))
    canvas.alpha_composite(shadow_layer)
    draw = ImageDraw.Draw(canvas)
    draw.text((text_x, text_y), "D", font=font, fill=WHITE)

    return canvas.resize((SIZE, SIZE), Image.LANCZOS)


def main():
    ICON_DIR.mkdir(parents=True, exist_ok=True)
    PACKAGING_DIR.mkdir(parents=True, exist_ok=True)

    icon = make_icon()
    icon.save(PACKAGING_DIR / "docforge.ico", format="ICO", sizes=[
        (16, 16),
        (20, 20),
        (24, 24),
        (32, 32),
        (40, 40),
        (48, 48),
        (64, 64),
        (128, 128),
        (256, 256),
    ])
    icon.save(ICON_DIR / "icon.ico", format="ICO", sizes=[
        (16, 16),
        (20, 20),
        (24, 24),
        (32, 32),
        (40, 40),
        (48, 48),
        (64, 64),
        (128, 128),
        (256, 256),
    ])

    for name, size in {
        "32x32.png": 32,
        "64x64.png": 64,
        "128x128.png": 128,
        "128x128@2x.png": 256,
        "icon.png": 512,
    }.items():
        icon.resize((size, size), Image.LANCZOS).save(ICON_DIR / name)

    print("icons written to", ICON_DIR, "and", PACKAGING_DIR)


if __name__ == "__main__":
    main()
