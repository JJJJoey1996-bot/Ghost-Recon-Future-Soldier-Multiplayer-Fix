#!/usr/bin/env python3
"""Build 2K-sharp, anti-glare Simplified Chinese font atlases (LG_Dat.d02 & LG_Dat.d03)
for Interwise localization while preserving exact LG_Dat 190x126 GBK + 0xAA ASCII slot layout."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import pathlib
import struct
import time
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy.ndimage import distance_transform_edt

COLS = 190
ROWS = 126

IW_ORIG_DIR = pathlib.Path(r"D:\幽灵行动未来战士重编译项目\英特卫汉化绿色包(含DLC)\英特卫汉化绿色包\LG_Dat")
OUT_DIR = pathlib.Path(r"D:\Tom Clancy's Ghost Recon Future Soldier\LG_Dat")
FONT_REGULAR = r"C:\Windows\Fonts\msyh.ttc"
SCRATCH_PREVIEW = pathlib.Path(
    r"C:\Users\<user>\.gemini\antigravity\brain\354acea9-7b81-44fb-884f-c524e515337c\scratch\preview_new_d02_d03.png"
)


def write_tga_32bpp_bottom_up(path: pathlib.Path, rgba: np.ndarray) -> None:
    """Write uncompressed 32-bit BGRA bottom-up TGA matching original LG_Dat descriptor (0x08)."""
    h, w, c = rgba.shape
    assert c == 4
    header = struct.pack("<BBBHHBHHHHBB", 0, 0, 2, 0, 0, 0, 0, 0, w, h, 32, 0x08)
    # Flip vertically (bottom-up) and convert RGBA -> BGRA
    bgra_bytes = np.ascontiguousarray(rgba[::-1, :, [2, 1, 0, 3]]).tobytes()
    with path.open("wb") as f:
        f.write(header)
        f.write(bgra_bytes)


def collect_target_cells() -> tuple[list[tuple[int, int, str]], list[tuple[int, int, str]]]:
    """Return (gbk_cjk_punct_cells, halfwidth_ascii_cells) as (row, col, char)."""
    gbk_cells: list[tuple[int, int, str]] = []
    for row in range(ROWS):
        b1 = 0x81 + row
        for col in range(COLS):
            b2 = 0x40 + col + (1 if col >= 0x3F else 0)
            # Skip User-Defined Areas except valid GBK chars
            try:
                ch = bytes([b1, b2]).decode("gbk")
            except UnicodeDecodeError:
                continue
            if len(ch) != 1:
                continue
            cp = ord(ch)
            # Skip private-use placeholders so we only render real GBK characters/punctuation
            if 0xE000 <= cp <= 0xF8FF:
                continue
            # Re-render CJK ideographs, CJK symbols & punctuation, fullwidth ASCII, and common symbols
            if (
                (0x3000 <= cp <= 0x303F)
                or (0x3400 <= cp <= 0x4DBF)
                or (0x4E00 <= cp <= 0x9FFF)
                or (0xF900 <= cp <= 0xFAFF)
                or (0xFF01 <= cp <= 0xFFEF)
                or ch in "·—…“”‘’′″°±×÷℃‰※★☆○●◎◇◆□■△▲"
            ):
                gbk_cells.append((row, col, ch))

    ascii_cells: list[tuple[int, int, str]] = []
    for code in range(0x21, 0x7F):
        col = 96 + (code - 0x21)
        ascii_cells.append((41, col, chr(code)))

    return gbk_cells, ascii_cells


def measure_baseline(font: ImageFont.FreeTypeFont, target_center_y: float) -> float:
    tmp = Image.new("L", (40, 40), 0)
    d = ImageDraw.Draw(tmp)
    l, t, r, b = d.textbbox((0, 0), "国", font=font, anchor="ls")
    mid_offset = (t + b) * 0.5
    return target_center_y - mid_offset


def build_d02(gbk_cells: list[tuple[int, int, str]], ascii_cells: list[tuple[int, int, str]]) -> np.ndarray:
    t0 = time.time()
    cell_sz = 40
    ss = 4  # 160x160 supersampled canvas -> 40x40
    canvas_sz = cell_sz * ss  # 160

    print("[d02] Resizing original base (6080x4032 -> 7600x5040) for obscure symbol fallback...")
    orig = Image.open(IW_ORIG_DIR / "LG_Dat.d02").convert("RGBA")
    atlas_img = orig.resize((COLS * cell_sz, ROWS * cell_sz), Image.Resampling.LANCZOS)
    atlas = np.array(atlas_img, dtype=np.uint8)

    font_cjk = ImageFont.truetype(FONT_REGULAR, size=118)
    font_asc = ImageFont.truetype(FONT_REGULAR, size=106)
    base_y_cjk = measure_baseline(font_cjk, canvas_sz * 0.50)
    base_y_asc = measure_baseline(font_asc, canvas_sz * 0.48)

    # Clear target cells before rendering cleanly
    for r, c, _ in gbk_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = 0
    for r, c, _ in ascii_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = 0

    def render_mask_d02(ch: str, font: ImageFont.FreeTypeFont, base_y: float, is_ascii: bool) -> np.ndarray:
        im = Image.new("L", (canvas_sz, canvas_sz), 0)
        d = ImageDraw.Draw(im)
        bbox = d.textbbox((0, base_y), ch, font=font, anchor="ls")
        gw = max(1, bbox[2] - bbox[0])
        if is_ascii:
            # Left-aligned with clean 8px supersampled padding (2px at 40px)
            x = 8 - bbox[0]
        else:
            x = (canvas_sz - gw) * 0.5 - bbox[0]
        if bbox[0] + x < 4:
            x = 4 - bbox[0]
        d.text((x, base_y), ch, font=font, fill=255, anchor="ls")
        small = im.resize((cell_sz, cell_sz), Image.Resampling.LANCZOS)
        # Linear alpha (gamma=1.0) so regular strokes remain razor-sharp without fattening
        a = np.asarray(small, dtype=np.uint8)
        cell = np.zeros((cell_sz, cell_sz, 4), dtype=np.uint8)
        cell[:, :, 0:3] = 255
        cell[:, :, 3] = a
        return cell

    print(f"[d02] Rendering {len(gbk_cells)} CJK/punct + {len(ascii_cells)} ASCII glyphs at 160->40...")
    for r, c, ch in gbk_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = render_mask_d02(
            ch, font_cjk, base_y_cjk, is_ascii=False
        )
    for r, c, ch in ascii_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = render_mask_d02(
            ch, font_asc, base_y_asc, is_ascii=True
        )

    out_path = OUT_DIR / "LG_Dat.d02"
    write_tga_32bpp_bottom_up(out_path, atlas)
    print(f"[d02] Wrote {out_path} ({atlas.shape[1]}x{atlas.shape[0]}) in {time.time()-t0:.1f}s")
    return atlas


def build_d03(gbk_cells: list[tuple[int, int, str]], ascii_cells: list[tuple[int, int, str]]) -> np.ndarray:
    t0 = time.time()
    cell_sz = 44
    ss = 4  # 176x176 supersampled binary mask -> exact EDT -> 44x44
    canvas_sz = cell_sz * ss  # 176

    print("[d03] Loading original base (8360x5544) for obscure symbol fallback...")
    orig = Image.open(IW_ORIG_DIR / "LG_Dat.d03").convert("RGBA")
    atlas = np.array(orig, dtype=np.uint8)

    # Regular weight + wider margins (~9px per side at 44px) for slim crisp strokes & clean spacing
    font_cjk = ImageFont.truetype(FONT_REGULAR, size=116)
    font_asc = ImageFont.truetype(FONT_REGULAR, size=104)
    base_y_cjk = measure_baseline(font_cjk, canvas_sz * 0.50)
    base_y_asc = measure_baseline(font_asc, canvas_sz * 0.52)

    for r, c, _ in gbk_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = 0
    for r, c, _ in ascii_cells:
        atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = 0

    def render_sdf_d03(item: tuple[int, int, str, bool]) -> tuple[int, int, np.ndarray]:
        r, c, ch, is_ascii = item
        font = font_asc if is_ascii else font_cjk
        base_y = base_y_asc if is_ascii else base_y_cjk

        im = Image.new("L", (canvas_sz, canvas_sz), 0)
        d = ImageDraw.Draw(im)
        bbox = d.textbbox((0, base_y), ch, font=font, anchor="ls")
        gw = max(1, bbox[2] - bbox[0])
        if is_ascii:
            x = 18 - bbox[0]
        else:
            x = (canvas_sz - gw) * 0.5 - bbox[0]
        if bbox[0] + x < 12:
            x = 12 - bbox[0]
        d.text((x, base_y), ch, font=font, fill=255, anchor="ls")

        gray = np.asarray(im, dtype=np.float32)
        if gray.max() == 0:
            return r, c, np.zeros((cell_sz, cell_sz, 4), dtype=np.uint8)

        inside = gray >= 128.0
        dist_in = distance_transform_edt(inside) / float(ss)
        dist_out = distance_transform_edt(~inside) / float(ss)
        sd = np.where(inside, dist_in - 0.5, -(dist_out - 0.5))
        sd44 = sd.reshape(cell_sz, ss, cell_sz, ss).mean(axis=(1, 3))

        # Calibrated anti-glare Fire UI SDF matching original peak (~151..162) and zero-crossing (~112)
        alpha = np.where(
            sd44 >= 0.0,
            np.clip(112.0 + sd44 * 75.0, 112.0, 162.0),
            np.clip(112.0 + sd44 * 54.0, 0.0, 112.0),
        )
        alpha[:2, :] = 0.0
        alpha[-2:, :] = 0.0
        alpha[:, :2] = 0.0
        alpha[:, -2:] = 0.0

        a_u8 = alpha.astype(np.uint8)
        rgb_u8 = np.where(a_u8 > 0, np.clip(alpha + 19.0, 0.0, 181.0).astype(np.uint8), 0)

        cell = np.zeros((cell_sz, cell_sz, 4), dtype=np.uint8)
        cell[:, :, 0] = rgb_u8
        cell[:, :, 1] = rgb_u8
        cell[:, :, 2] = rgb_u8
        cell[:, :, 3] = a_u8
        return r, c, cell

    jobs = [(r, c, ch, False) for r, c, ch in gbk_cells] + [(r, c, ch, True) for r, c, ch in ascii_cells]
    print(f"[d03] Rendering {len(gbk_cells)} CJK/punct + {len(ascii_cells)} ASCII SDF glyphs (4x SS crisp 2K)...")
    with ThreadPoolExecutor(max_workers=8) as pool:
        for idx, (r, c, cell) in enumerate(pool.map(render_sdf_d03, jobs, chunksize=64)):
            atlas[r * cell_sz : (r + 1) * cell_sz, c * cell_sz : (c + 1) * cell_sz] = cell
            if (idx + 1) % 5000 == 0:
                print(f"  [d03] progress {idx + 1}/{len(jobs)} ({time.time()-t0:.1f}s)")

    out_path = OUT_DIR / "LG_Dat.d03"
    write_tga_32bpp_bottom_up(out_path, atlas)
    print(f"[d03] Wrote {out_path} ({atlas.shape[1]}x{atlas.shape[0]}) in {time.time()-t0:.1f}s")
    return atlas


def save_preview(d02: np.ndarray, d03: np.ndarray) -> None:
    text = "多人游戏对抗模式幽灵补给社群信息"
    w = len(text) * 44 * 2 + 24
    h = 44 * 2 + 40 + 24
    canvas = np.full((h, w, 3), 24, dtype=np.uint8)

    def cell_of(ch: str) -> tuple[int, int]:
        if 0x21 <= ord(ch) <= 0x7E:
            return 41, 96 + (ord(ch) - 0x21)
        b = ch.encode("gbk")
        return b[0] - 0x81, b[1] - 0x40 - (1 if b[1] > 0x7F else 0)

    def sim_dark(a: np.ndarray, bg: tuple[int, int, int] = (22, 34, 42)) -> np.ndarray:
        core = np.clip((a - 98.0) / 16.0, 0.0, 1.0)
        glow = np.clip((a - 35.0) / 65.0, 0.0, 1.0) * 0.20
        out = np.zeros((44, 44, 3), dtype=np.float32)
        out[:, :, 0] = bg[0] * (1 - core) + 245 * core + 130 * glow * (1 - core)
        out[:, :, 1] = bg[1] * (1 - core) + 250 * core + 195 * glow * (1 - core)
        out[:, :, 2] = bg[2] * (1 - core) + 255 * core + 225 * glow * (1 - core)
        return np.clip(out, 0, 255).astype(np.uint8)

    def sim_white(a: np.ndarray) -> np.ndarray:
        core = np.clip((a - 98.0) / 16.0, 0.0, 1.0)
        halo = np.clip((a - 40.0) / 58.0, 0.0, 1.0) * 0.35
        out = np.full((44, 44, 3), 248.0, dtype=np.float32)
        out[:, :, 0] = (248 - 70 * halo) * (1 - core) + 15 * core
        out[:, :, 1] = (248 - 135 * halo) * (1 - core) + 15 * core
        out[:, :, 2] = (248 - 175 * halo) * (1 - core) + 15 * core
        return np.clip(out, 0, 255).astype(np.uint8)

    # Top row: d02 bitmap preview on dark UI background
    for ci, ch in enumerate(text):
        r, c = cell_of(ch)
        tile = d02[r * 40 : (r + 1) * 40, c * 40 : (c + 1) * 40].astype(np.float32)
        a = tile[:, :, 3:4] / 255.0
        bg = np.array([22.0, 34.0, 42.0])[None, None, :]
        canvas[8:48, 8 + ci * 40 : 8 + (ci + 1) * 40] = np.clip(bg * (1.0 - a) + tile[:, :, :3] * a, 0, 255).astype(np.uint8)

    # Bottom row: d03 simulated Fire UI dark menu (left) + white selection bar (right)
    for ci, ch in enumerate(text):
        r, c = cell_of(ch)
        a = d03[r * 44 : (r + 1) * 44, c * 44 : (c + 1) * 44, 3].astype(np.float32)
        canvas[56:100, 8 + ci * 44 : 8 + (ci + 1) * 44] = sim_dark(a)
        x2 = len(text) * 44 + 16 + ci * 44
        canvas[56:100, x2 : x2 + 44] = sim_white(a)

    SCRATCH_PREVIEW.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(canvas, "RGB").save(SCRATCH_PREVIEW)
    print(f"[preview] Saved {SCRATCH_PREVIEW}")


def main() -> None:
    gbk_cells, ascii_cells = collect_target_cells()
    print(f"Collected {len(gbk_cells)} GBK CJK/punct cells + {len(ascii_cells)} ASCII cells")
    d02 = build_d02(gbk_cells, ascii_cells)
    d03 = build_d03(gbk_cells, ascii_cells)
    save_preview(d02, d03)


if __name__ == "__main__":
    main()
