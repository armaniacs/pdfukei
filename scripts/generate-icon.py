#!/usr/bin/env python3
"""Generate a crisp 1024x1024 macOS app icon PNG for pdfukei using only the Python stdlib."""

import os
import struct
import zlib

SIZE = 1024
OUT_DIR = os.path.join(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
    "gui",
    "src-tauri",
    "icons",
)
OUT_PNG = os.path.join(OUT_DIR, "icon.png")
OUT_ICNS = os.path.join(OUT_DIR, "icon.icns")
OUT_ICO = os.path.join(OUT_DIR, "icon.ico")


def encode_png(width: int, height: int, rgba: bytes) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)  # Filter type 0 (None)
        start = y * stride
        raw.extend(rgba[start : start + stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    compressed = zlib.compress(bytes(raw), level=9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", compressed) + chunk(b"IEND", b"")


def downsample_half(width: int, height: int, rgba: bytes) -> tuple[int, int, bytes]:
    nw, nh = width // 2, height // 2
    out = bytearray(nw * nh * 4)
    for y in range(nh):
        y0 = y * 2
        row0 = y0 * width * 4
        row1 = (y0 + 1) * width * 4
        for x in range(nw):
            x0 = x * 8
            dst = (y * nw + x) * 4
            for c in range(4):
                v = (
                    rgba[row0 + x0 + c]
                    + rgba[row0 + x0 + 4 + c]
                    + rgba[row1 + x0 + c]
                    + rgba[row1 + x0 + 4 + c]
                ) // 4
                out[dst + c] = v
    return nw, nh, bytes(out)


def write_icns(path: str, entries: list[tuple[bytes, bytes]]) -> None:
    body = bytearray()
    for tag, png_bytes in entries:
        body.extend(tag)
        body.extend(struct.pack(">I", len(png_bytes) + 8))
        body.extend(png_bytes)
    header = b"icns" + struct.pack(">I", len(body) + 8)
    with open(path, "wb") as f:
        f.write(header)
        f.write(body)


def write_ico(path: str, entries: list[tuple[int, bytes]]) -> None:
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    directory = bytearray()
    payload = bytearray()
    for size, png_bytes in entries:
        w_byte = 0 if size >= 256 else size
        directory.extend(
            struct.pack("<BBBBHHII", w_byte, w_byte, 0, 0, 1, 32, len(png_bytes), offset)
        )
        payload.extend(png_bytes)
        offset += len(png_bytes)
    with open(path, "wb") as f:
        f.write(header)
        f.write(directory)
        f.write(payload)


def rounded_rect_alpha(x: float, y: float, x0: float, y0: float, x1: float, y1: float, r: float) -> float:
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    dx = x - cx
    dy = y - cy
    dist = (dx * dx + dy * dy) ** 0.5 - r
    if dist <= -1.0:
        return 1.0
    if dist >= 1.0:
        return 0.0
    return 0.5 - dist * 0.5


def blend(dst, src, a: float):
    if a <= 0.0:
        return dst
    if a >= 1.0:
        return src
    inv = 1.0 - a
    return (
        dst[0] * inv + src[0] * a,
        dst[1] * inv + src[1] * a,
        dst[2] * inv + src[2] * a,
        min(255.0, dst[3] + src[3] * a * (1.0 - dst[3] / 255.0)),
    )


def main() -> None:
    buf = bytearray(SIZE * SIZE * 4)
    # Icon bounds (macOS squircle-like rounded rect inset)
    pad = 88.0
    x0, y0, x1, y1 = pad, pad, SIZE - pad, SIZE - pad
    radius = 190.0

    # Open book spread geometry
    bx0, by0, bx1, by1 = 196.0, 276.0, 828.0, 748.0
    gutter_x = SIZE / 2.0

    for y in range(SIZE):
        t = y / (SIZE - 1)
        # Indigo vertical gradient
        bg = (
            26.0 + t * 18.0,
            56.0 + t * 34.0,
            152.0 + t * 48.0,
            255.0,
        )
        for x in range(SIZE):
            a_bg = rounded_rect_alpha(x, y, x0, y0, x1, y1, radius)
            if a_bg <= 0.0:
                continue

            px = (bg[0], bg[1], bg[2], 255.0 * a_bg)

            # Subtle shadow under book
            a_sh = rounded_rect_alpha(x, y, bx0 + 8, by0 + 18, bx1 + 8, by1 + 18, 28.0)
            if a_sh > 0.0:
                px = blend(px, (10.0, 20.0, 60.0, 255.0), a_sh * 0.35 * a_bg)

            # Left page sheet
            a_left = rounded_rect_alpha(x, y, bx0, by0, gutter_x - 16.0, by1, 24.0)
            if a_left > 0.0:
                px = blend(px, (248.0, 250.0, 254.0, 255.0), a_left * a_bg)

            # Right page sheet
            a_right = rounded_rect_alpha(x, y, gutter_x + 16.0, by0, bx1, by1, 24.0)
            if a_right > 0.0:
                px = blend(px, (248.0, 250.0, 254.0, 255.0), a_right * a_bg)

            # Simulated text lines on left and right pages
            for row in range(6):
                ly = by0 + 78.0 + row * 56.0
                lw = 205.0 if row != 5 else 130.0
                a_l1 = rounded_rect_alpha(x, y, bx0 + 44.0, ly, bx0 + 44.0 + lw, ly + 18.0, 8.0)
                if a_l1 > 0.0:
                    px = blend(px, (175.0, 188.0, 214.0, 255.0), a_l1 * a_bg)
                a_l2 = rounded_rect_alpha(x, y, gutter_x + 56.0, ly, gutter_x + 56.0 + lw, ly + 18.0, 8.0)
                if a_l2 > 0.0:
                    px = blend(px, (175.0, 188.0, 214.0, 255.0), a_l2 * a_bg)

            # Vermilion vertical split line (dashed) through center gutter
            if abs(x - gutter_x) <= 9.0 and 190 <= y <= 834:
                if ((y - 190) // 36) % 2 == 0:
                    a_dash = rounded_rect_alpha(
                        x,
                        y,
                        gutter_x - 7.5,
                        190 + ((y - 190) // 36) * 36,
                        gutter_x + 7.5,
                        190 + ((y - 190) // 36) * 36 + 24,
                        6.0,
                    )
                    if a_dash > 0.0:
                        px = blend(px, (238.0, 78.0, 78.0, 255.0), a_dash * a_bg)

            idx = (y * SIZE + x) * 4
            buf[idx] = int(round(px[0]))
            buf[idx + 1] = int(round(px[1]))
            buf[idx + 2] = int(round(px[2]))
            buf[idx + 3] = int(round(px[3]))

    os.makedirs(OUT_DIR, exist_ok=True)
    rgba_1024 = bytes(buf)
    png_1024 = encode_png(SIZE, SIZE, rgba_1024)
    with open(OUT_PNG, "wb") as f:
        f.write(png_1024)
    print(f"Generated {OUT_PNG}")

    w512, h512, rgba_512 = downsample_half(SIZE, SIZE, rgba_1024)
    w256, h256, rgba_256 = downsample_half(w512, h512, rgba_512)
    w128, h128, rgba_128 = downsample_half(w256, h256, rgba_256)
    w64, h64, rgba_64 = downsample_half(w128, h128, rgba_128)
    w32, h32, rgba_32 = downsample_half(w64, h64, rgba_64)
    w16, h16, rgba_16 = downsample_half(w32, h32, rgba_32)

    png_256 = encode_png(w256, h256, rgba_256)
    png_128 = encode_png(w128, h128, rgba_128)

    write_icns(
        OUT_ICNS,
        [
            (b"ic07", png_128),
            (b"ic08", png_256),
            (b"ic09", encode_png(w512, h512, rgba_512)),
            (b"ic10", png_1024),
        ],
    )
    print(f"Generated {OUT_ICNS}")

    write_ico(
        OUT_ICO,
        [
            (16, encode_png(w16, h16, rgba_16)),
            (32, encode_png(w32, h32, rgba_32)),
            (64, encode_png(w64, h64, rgba_64)),
            (128, png_128),
            (256, png_256),
        ],
    )
    print(f"Generated {OUT_ICO}")


if __name__ == "__main__":
    main()
