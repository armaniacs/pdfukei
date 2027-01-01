#!/usr/bin/env python3
"""Deterministic synthetic scan-like PDF dataset for perf round 2 (v0.11.1).

Regenerated replacement for the round-1 dataset (the original generator lived
only in an OS temp directory and was lost). Text content is generated first
from an inline LCG and written out as ground truth; rendering then consumes a
separate RNG stream, so rendered text and ground truth can never diverge.
Output bytes depend only on: this script, Pillow/PyMuPDF versions, and the
font file. Every artifact's SHA-256 is printed and written to meta.json.

Only Pillow + PyMuPDF are used. Japanese text uses a local font
(default: ~/Library/Fonts/BIZUDPGothic-Regular.ttf).
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import platform
import sys
from pathlib import Path

import pymupdf
from PIL import Image, ImageDraw, ImageFont, __version__ as PIL_VERSION

FONT_PATH = Path.home() / "Library/Fonts/BIZUDPGothic-Regular.ttf"
FONT_SIZE = 28
RUBY_SIZE = 16
LINE_STEP = 48
MARGIN_X = 60
MARGIN_TOP = 70
JPEG_QUALITY = 85

PAGE_W, PAGE_H = 1240, 1754  # A4 @150dpi, single page
SPREAD_W = PAGE_W * 2  # 2480 x 1754 spread -> two output pages

SINGLE_LINES = 33          # 33 * 48 + 2*70 = 1724 <= 1754
HALF_LINES = 30            # 30 * 48 + 70 = 1510 <= 1684
OVERSIZE_W, OVERSIZE_H = 2480, 3508
OVERSIZE_LINES = 70        # 70 * 48 + 70 = 3430 <= 3438

TOKENS = [
    "本日は晴天なり", "資料を整理して読み込む", "記録用紙に日付を記入する",
    "図書室で新刊を借りる", "会議の議事録を配布する", "郵便物を確認して返信する",
    "工場見学の日程を決める", "年間予算の配分を見直す", "出張報告書を提出する",
    "図面の寸法を検証する", "保険の手続きを進める", "図書館の閲覧室が混む",
    "荷物の到着を待っている", "打ち合わせの時間を変更する", "申請書に記入漏れがある",
    "新しい設備を導入する", "点検結果をまとめて報告", "宅配便の追跡番号を調べる",
    "試験結果をグラフにする", "資源ごみの回収日は水曜日", "地域の祭りで露店を出す",
    "観光案内所で地図をもらう", "農産物の収穫量が増えた", "社内報の原稿を校閲する",
    "得意先へ挨拶回りをする", "商品の梱包作業を手伝う", "交通量の調査を行う",
    "研修会の受付を始める", "書類に押印して提出する", "倉庫在庫の棚卸しを実施",
    "電力使用量を記録する", "携帯電話の充電器を探す", "飛行機の搭乗口を確認する",
    "美術館で企画展を見る", "賃貸契約を更新する", "廃棄物の分別を徹底する",
    "週報に進捗を記載する", "商品券の有効期限に注意", "連絡先の変更を登録する",
    "会計監査の資料を準備", "部品の在庫数を照合する", "電話番号を名簿に書き足す",
    "列車の遅延情報を確認", "購買部で文具を購入する", "健康診断の結果が出る",
    "カタログの新版が届く", "工事の進捗を点検する", "見本誌を製本会社へ送る",
    "倉庫の鍵を再発行する", "統計資料を図書館へ寄贈", "用紙の余白に注記する",
    "職員旅行の計画を立てる", "銀行口座の名義を変更", "広告の校正刷りを確認する",
]

RUBI = ["ふりがな", "かんじ", "せいとん", "よみかた", "へんしゅう"]


class Lcg:
    """Small deterministic PRNG (Numerical Recipes constants)."""

    def __init__(self, seed: int) -> None:
        self.state = seed & 0xFFFFFFFF

    def next(self) -> int:
        self.state = (self.state * 1664525 + 1013904223) & 0xFFFFFFFF
        return self.state

    def below(self, n: int) -> int:
        return self.next() % n


def make_line(rng: Lcg, target_chars: int) -> str:
    parts: list[str] = []
    length = 0
    while length < target_chars:
        token = TOKENS[rng.below(len(TOKENS))]
        parts.append(token)
        length += len(token)
    return "".join(parts)


def gen_pages(rng: Lcg, page_count: int, lines_per_page: int) -> list[list[str]]:
    return [[make_line(rng, 30) for _ in range(lines_per_page)]
            for _ in range(page_count)]


def draw_page(
    width: int,
    height: int,
    lines: list[str],
    render_rng: Lcg,
    *,
    faded: bool,
    color: bool,
    gradient: bool,
    dust: bool,
) -> Image.Image:
    img = Image.new("RGB", (width, height), (255, 255, 255))
    draw = ImageDraw.Draw(img)
    ink = (196, 196, 200) if faded else (28, 28, 32)
    if color:
        # colored page furniture: hue retention and auto gray/rgb selection
        # need something colored to work with
        draw.rectangle([0, 0, width, 8], fill=(30, 90, 180))
        draw.rectangle([0, height - 8, width, height], fill=(30, 90, 180))
        draw.ellipse([width - 90, 40, width - 40, 90], fill=(200, 60, 60))
    y = MARGIN_TOP
    for line in lines:
        if y > MARGIN_TOP and render_rng.below(5) == 0:
            # ruby goes into the extra gap above this line (see step logic)
            word = RUBI[render_rng.below(len(RUBI))]
            draw.text((MARGIN_X + 40, y - 26), word,
                      font=FONT_RUBY, fill=ink)
            y += 26
            if y + LINE_STEP > height - MARGIN_TOP:
                break
        draw.text((MARGIN_X, y), line, font=FONT, fill=ink)
        y += LINE_STEP * (2 if render_rng.below(6) == 0 else 1)
        if y > height - MARGIN_TOP:
            break
    if gradient:
        # vertical illumination falloff: ink and paper get lighter toward
        # the bottom (composite toward a light base via a gradient mask)
        grad = Image.new("L", (1, height))
        gp = grad.load()
        for yy in range(height):
            gp[0, yy] = int(255 * (1.0 - 0.22 * (yy / height) ** 2))
        grad = grad.resize((width, height))
        base = Image.new("RGB", (width, height), (244, 244, 248))
        img = Image.composite(img, base, grad)
    if dust:
        # isolated 2x2/3x3 dark specks in the right margin strip, away from
        # glyphs, so the despeckle component scan has real targets
        for _ in range(24):
            x = width - 40 + render_rng.below(20)
            yy = MARGIN_TOP + render_rng.below(height - MARGIN_TOP * 2)
            size = 2 + render_rng.below(2)
            for dx in range(size):
                for dy in range(size):
                    img.putpixel((min(x + dx, width - 1), min(yy + dy, height - 1)),
                                 (20, 20, 20))
    return img


def jpeg_bytes(img: Image.Image) -> bytes:
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=JPEG_QUALITY)
    return buf.getvalue()


def build_pdf(pages_jpeg: list[bytes], out: Path) -> None:
    doc = pymupdf.open()
    for jpeg in pages_jpeg:
        img = Image.open(io.BytesIO(jpeg))
        w, h = img.size
        page = doc.new_page(width=w, height=h)
        page.insert_image(pymupdf.Rect(0, 0, w, h), stream=jpeg)
    # pin the Info dict, otherwise creation/modDate timestamps make the
    # output bytes differ between runs
    doc.set_metadata({
        "format": "PDF",
        "creator": "gen_dataset.py (perf round 2)",
        "producer": "pymupdf determinstic dataset",
        "creationDate": "D:20270101000000Z",
        "modDate": "D:20270101000000Z",
    })
    doc.save(out)
    doc.close()
    # PyMuPDF writes a random /ID into the trailer on every save; pin it so
    # two runs of this script produce byte-identical PDFs
    data = out.read_bytes()
    import re

    data = re.sub(
        rb"/ID\[<[0-9A-Fa-f]+><[0-9A-Fa-f]+>\]",
        b"/ID[<504546524F554E44325044415441534554><504546524F554E44325044415441534554>]",
        data,
    )
    out.write_bytes(data)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def add_sample(meta: dict, out: Path, name: str, jpegs: list[bytes],
               pages_text: list[list[str]], gt_dir: Path) -> None:
    path = out / name
    build_pdf(jpegs, path)
    stem = Path(name).stem
    page_dir = gt_dir / stem
    page_dir.mkdir(parents=True, exist_ok=True)
    for idx, lines in enumerate(pages_text, start=1):
        (page_dir / f"{idx:04d}.txt").write_text(
            "\n".join(lines) + "\n", encoding="utf-8"
        )
    meta["samples"][name] = {
        "sha256": sha256_file(path),
        "bytes": path.stat().st_size,
        "gt_pages": len(pages_text),
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    out = args.out
    out.mkdir(parents=True, exist_ok=True)

    global FONT, FONT_RUBY
    if not FONT_PATH.is_file():
        print(f"ERROR: font not found: {FONT_PATH}", file=sys.stderr)
        return 2
    FONT = ImageFont.truetype(str(FONT_PATH), FONT_SIZE)
    FONT_RUBY = ImageFont.truetype(str(FONT_PATH), RUBY_SIZE)

    meta = {
        "generator": "gen_dataset.py (perf round 2 regeneration)",
        "python": sys.version.split()[0],
        "platform": platform.platform(),
        "pillow": PIL_VERSION,
        "pymupdf": pymupdf.__version__ if hasattr(pymupdf, "__version__") else "unknown",
        "font": str(FONT_PATH),
        "font_sha256": sha256_file(FONT_PATH),
        "font_size": FONT_SIZE,
        "jpeg_quality": JPEG_QUALITY,
        "page_px": [PAGE_W, PAGE_H],
        "lines_per_page": [SINGLE_LINES, HALF_LINES],
        "samples": {},
    }
    gt_dir = out / "ground_truth"

    text_rng = Lcg(0x11F2_2027)

    # 1p dense
    pages = gen_pages(text_rng, 1, SINGLE_LINES)
    jpegs = [jpeg_bytes(draw_page(PAGE_W, PAGE_H, pages[0], Lcg(1001),
                                  faded=False, color=False, gradient=False,
                                  dust=False))]
    add_sample(meta, out, "synth_single_dense.pdf", jpegs, pages, gt_dir)

    # 16p: 8 spreads x (left, right)
    for name, spreads in (("synth_spread_16p.pdf", 8), ("synth_large_32p.pdf", 16)):
        pages = []
        jpegs = []
        for s in range(spreads):
            halves = [gen_pages(text_rng, 1, HALF_LINES)[0] for _ in range(2)]
            left = draw_page(PAGE_W, PAGE_H, halves[0], Lcg(2001 + s * 10),
                             faded=False, color=False, gradient=False, dust=False)
            right = draw_page(PAGE_W, PAGE_H, halves[1], Lcg(2001 + s * 10 + 1),
                              faded=False, color=False, gradient=False, dust=False)
            spread = Image.new("RGB", (SPREAD_W, PAGE_H), (255, 255, 255))
            spread.paste(left, (0, 0))
            spread.paste(right, (PAGE_W, 0))
            jpegs.append(jpeg_bytes(spread))
            pages.extend(halves)
        add_sample(meta, out, name, jpegs, pages, gt_dir)

    # faded 16p: light ink + vertical illumination falloff + dust specks
    pages = []
    jpegs = []
    for s in range(8):
        halves = [gen_pages(text_rng, 1, HALF_LINES)[0] for _ in range(2)]
        for side, half in enumerate(halves):
            img = draw_page(PAGE_W, PAGE_H, half, Lcg(3001 + s * 10 + side),
                            faded=True, color=False, gradient=True, dust=True)
            if s == 0 and side == 0:
                img.save(out / "_faded_preview.png")
            pages.append(half)
        left = draw_page(PAGE_W, PAGE_H, halves[0], Lcg(3001 + s * 10),
                         faded=True, color=False, gradient=True, dust=True)
        right = draw_page(PAGE_W, PAGE_H, halves[1], Lcg(3001 + s * 10 + 1),
                          faded=True, color=False, gradient=True, dust=True)
        spread = Image.new("RGB", (SPREAD_W, PAGE_H), (255, 255, 255))
        spread.paste(left, (0, 0))
        spread.paste(right, (PAGE_W, 0))
        jpegs.append(jpeg_bytes(spread))
    add_sample(meta, out, "synth_faded_16p.pdf", jpegs, pages, gt_dir)

    # oversized 6p (2480x3508) for the RSS budget check
    pages = gen_pages(text_rng, 6, OVERSIZE_LINES)
    jpegs = [jpeg_bytes(draw_page(OVERSIZE_W, OVERSIZE_H, p, Lcg(4001 + i),
                                  faded=False, color=False, gradient=False,
                                  dust=False))
             for i, p in enumerate(pages)]
    add_sample(meta, out, "synth_oversized_6p.pdf", jpegs, pages, gt_dir)

    # color 1p
    pages = gen_pages(text_rng, 1, 24)
    jpegs = [jpeg_bytes(draw_page(PAGE_W, PAGE_H, pages[0], Lcg(5001),
                                  faded=False, color=True, gradient=False,
                                  dust=False))]
    add_sample(meta, out, "synth_color_1p.pdf", jpegs, pages, gt_dir)

    (out / "meta.json").write_text(
        json.dumps(meta, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    (out / "_faded_preview.png").unlink(missing_ok=True)

    print(json.dumps({k: v["sha256"] for k, v in meta["samples"].items()}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
