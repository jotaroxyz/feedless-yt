"""regenerate bundled logos from the original root SVGs; see README.md."""

from io import BytesIO
from pathlib import Path
from struct import iter_unpack, unpack_from
import subprocess

from PIL import Image, ImageChops


ASSETS = Path(__file__).resolve().parent
HEADER_SIZE = (634, 443)
MASTER_SIZE = (2536, 1772)
ICON_SIZES = (16, 24, 32, 48, 64, 128, 256)


def render(filename):
    source = (ASSETS.parent / filename).read_bytes()
    raw = subprocess.run(
        [
            "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error",
            "-protocol_whitelist", "pipe", "-f", "svg_pipe",
            "-frame_size", str(len(source)), "-c:v", "librsvg",
            "-width", str(MASTER_SIZE[0]), "-height", str(MASTER_SIZE[1]),
            "-keep_ar", "1", "-i", "pipe:0", "-frames:v", "1",
            "-pix_fmt", "rgba", "-c:v", "rawvideo", "-f", "rawvideo", "pipe:1",
        ],
        input=source, stdout=subprocess.PIPE, check=True,
    ).stdout
    assert len(raw) == MASTER_SIZE[0] * MASTER_SIZE[1] * 4
    # librsvg emits premultiplied channels despite ffmpeg's rgba pixel-format name.
    image = Image.frombytes("RGBa", MASTER_SIZE, raw)
    red, green, blue, alpha = image.split()
    assert all(
        ImageChops.subtract(channel, alpha).getbbox() is None
        for channel in (red, green, blue)
    ), "renderer returned non-premultiplied channels"
    return image


def resize(master, size):
    assert master.mode == "RGBa"
    return master.resize(size, Image.Resampling.LANCZOS).convert("RGBA")


def check_transparency(image):
    width, height = image.size
    alpha = image.getchannel("A")
    assert alpha.getextrema() == (0, 255)
    assert sum(alpha.histogram()[1:255]) > 0, "missing antialiasing"
    assert all(
        alpha.getpixel((x, y)) == 0
        for x in (0, width - 1) for y in (0, height - 1)
    ), "opaque corners"


def check_layout(image):
    width, height = image.size
    left, top, right, bottom = image.getchannel("A").point(
        lambda alpha: 255 if alpha > 128 else 0
    ).getbbox()
    assert 0 < left < right < width and 0 < top < bottom < height
    assert abs(left + right - width) <= 1, "artwork is off-center horizontally"
    assert abs(top + bottom - height) <= 1, "artwork is off-center vertically"
    assert abs((right - left) / (bottom - top) - 634 / 443) < 0.02


def check_edge_color(image, color):
    # the outer silhouette is solid charcoal or white; alpha must not darken it.
    edges = [
        (red, green, blue, alpha)
        for red, green, blue, alpha in iter_unpack("4B", image.tobytes())
        if 32 <= alpha < 224
    ]
    assert edges, "missing translucent silhouette edges"
    assert all(
        abs(channel - color) * alpha <= 2 * 255
        for red, green, blue, alpha in edges for channel in (red, green, blue)
    ), "edge halo: check premultiplied alpha conversion"


def check_roundtrip(encoded, expected):
    with Image.open(BytesIO(encoded)) as decoded:
        assert decoded.mode == "RGBA" and decoded.size == expected.size
        assert decoded.tobytes() == expected.tobytes(), "image roundtrip changed pixels"


def main():
    headers = {
        "header-logo.png": resize(render("logo_dark.svg"), HEADER_SIZE),
        "header-logo-dark.png": resize(render("logo_light.svg"), HEADER_SIZE),
    }
    square = Image.new("RGBa", (MASTER_SIZE[0], MASTER_SIZE[0]))
    square.paste(render("logo.svg"), (0, (MASTER_SIZE[0] - MASTER_SIZE[1]) // 2))
    frames = [resize(square, (size, size)) for size in ICON_SIZES]
    images = {**headers, "icon.png": frames[-1]}

    for image in images.values():
        check_layout(image)
    for image in [*headers.values(), *frames]:
        check_transparency(image)
    check_edge_color(headers["header-logo.png"], 20)
    check_edge_color(headers["header-logo-dark.png"], 255)

    outputs = {}
    for name, image in images.items():
        buffer = BytesIO()
        image.save(buffer, "PNG")
        outputs[name] = buffer.getvalue()
        check_roundtrip(outputs[name], image)

    buffer = BytesIO()
    frames[-1].save(
        buffer, "ICO", sizes=[frame.size for frame in frames],
        append_images=frames[:-1],
    )
    ico = buffer.getvalue()
    assert unpack_from("<HHH", ico) == (0, 1, len(ICON_SIZES))
    for index, frame in enumerate(frames):
        entry = unpack_from("<BBBBHHII", ico, 6 + index * 16)
        assert (entry[0] or 256, entry[1] or 256) == frame.size
        length, offset = entry[-2:]
        png = ico[offset:offset + length]
        assert png.startswith(b"\x89PNG\r\n\x1a\n"), "ICO frame is not PNG-compressed"
        check_roundtrip(png, frame)
    outputs["icon.ico"] = ico

    # validate every encoded asset before replacing any checked-in file.
    for name, encoded in outputs.items():
        (ASSETS / name).write_bytes(encoded)
    print("regenerated and checked:", ", ".join(outputs))


if __name__ == "__main__":
    main()
