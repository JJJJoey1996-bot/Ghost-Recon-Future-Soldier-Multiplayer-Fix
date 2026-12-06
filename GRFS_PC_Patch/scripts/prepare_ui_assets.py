"""Prepare portable UI font (SourceHanSansCN Heavy) and 5 portrait left-sidebar BMP banners."""

import argparse
from pathlib import Path
import struct
import subprocess
import tempfile

from PIL import Image
from fontTools.subset import Subsetter, Options
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

PATCH_ROOT = Path(r"D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch")
OUT_ROOT = Path(r"D:\Tom Clancy's Ghost Recon Future Soldier\GRFSFIX_Assets")
FONT_SRC = Path(r"C:\Users\<user>\AppData\Local\Microsoft\Windows\Fonts\SourceHanSansCN-VF.ttf")


def save_bgra_bmp(img: Image.Image, out_path: Path) -> None:
    """Save RGBA image as standard uncompressed 32-bit top-down BGRA Windows BMP."""
    rgba = img.convert("RGBA")
    w, h = rgba.size
    r, g, b, a = rgba.split()
    bgra = Image.merge("RGBA", (b, g, r, a)).tobytes()

    file_header_size = 14
    dib_header_size = 40
    pixel_offset = file_header_size + dib_header_size
    file_size = pixel_offset + len(bgra)

    file_hdr = struct.pack("<2sIHHI", b"BM", file_size, 0, 0, pixel_offset)
    dib_hdr = struct.pack("<IiiHHIIIIII", dib_header_size, w, -h, 1, 32, 0, len(bgra), 2835, 2835, 0, 0)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(file_hdr + dib_hdr + bgra)


def crop_cover(img: Image.Image, target_w: int, target_h: int, x_bias: float = 0.5, y_bias: float = 0.5) -> Image.Image:
    """Scale and crop image to fill target_w x target_h cleanly with Lanczos resampling."""
    src_w, src_h = img.size
    target_ratio = target_w / target_h
    src_ratio = src_w / src_h

    if src_ratio > target_ratio:
        crop_h = src_h
        crop_w = max(1, int(round(src_h * target_ratio)))
        left = int(round((src_w - crop_w) * x_bias))
        top = 0
    else:
        crop_w = src_w
        crop_h = max(1, int(round(src_w / target_ratio)))
        left = 0
        top = int(round((src_h - crop_h) * y_bias))

    left = max(0, min(src_w - crop_w, left))
    top = max(0, min(src_h - crop_h, top))
    cropped = img.crop((left, top, left + crop_w, top + crop_h))
    return cropped.resize((target_w, target_h), Image.Resampling.LANCZOS)


def build_heavy_font(out_path: Path) -> None:
    """Instantiate SourceHanSansCN-VF at wght=900 (Heavy) and subset to ASCII + CJK UI ranges."""
    if not FONT_SRC.exists():
        raise FileNotFoundError(f"Source font missing: {FONT_SRC}")

    out_path.parent.mkdir(parents=True, exist_ok=True)
    font = TTFont(str(FONT_SRC))
    static_font = instantiateVariableFont(font, {"wght": 900.0})

    unicodes = []
    for lo, hi in [
        (0x0020, 0x007E),
        (0x00A0, 0x00FF),
        (0x2000, 0x206F),
        (0x2190, 0x21FF),
        (0x25A0, 0x25FF),
        (0x3000, 0x303F),
        (0x4E00, 0x9FFF),
        (0xFF00, 0xFFEF),
    ]:
        unicodes.extend(range(lo, hi + 1))

    opts = Options()
    opts.layout_features = ["kern", "liga"]
    opts.name_IDs = ["*"]
    subsetter = Subsetter(options=opts)
    subsetter.populate(unicodes=unicodes)
    subsetter.subset(static_font)
    static_font.save(str(out_path))


def convert_avif_with_ffmpeg(src_avif: Path, tmp_png: Path) -> Image.Image:
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-i", str(src_avif), "-frames:v", "1", str(tmp_png)],
        check=True,
    )
    with Image.open(tmp_png) as im:
        return im.convert("RGBA")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--rebuild-font", action="store_true")
    args = parser.parse_args()

    font_out = OUT_ROOT / "fonts" / "SourceHanSansCN-Heavy.ttf"
    if args.rebuild_font or not font_out.exists():
        print(f"[1/2] Building static Heavy font -> {font_out}")
        build_heavy_font(font_out)
    else:
        print(f"[1/2] Keeping existing Heavy font -> {font_out} ({font_out.stat().st_size} bytes)")

    banners_dir = OUT_ROOT / "banners"
    banners_dir.mkdir(parents=True, exist_ok=True)
    for stale in banners_dir.glob("*.bmp"):
        stale.unlink()

    sidebar_specs = [
        ("img.jpg", "sidebar_0.bmp", 0.45, 0.35, 0.85),
        ("56c4948588a7e300458b4768-1.avif", "sidebar_1.bmp", 0.30, 0.45, 1.0),
        ("56c4948588a7e300458b4768-2.avif", "sidebar_2.bmp", 0.28, 0.45, 1.0),
        ("56c4948588a7e300458b4768-3.avif", "sidebar_3.bmp", 0.68, 0.45, 1.0),
        ("56c4948588a7e300458b4768-6.avif", "sidebar_4.bmp", 0.44, 0.45, 1.0),
    ]

    print("[2/2] Converting and subject-cropping 5 portrait left-sidebar banners (280x720)...")
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp_dir = Path(tmpdir)
        for src_name, dst_name, x_bias, y_bias, keep_top_ratio in sidebar_specs:
            src = PATCH_ROOT / src_name
            dst = banners_dir / dst_name
            if src.suffix.lower() == ".avif":
                im = convert_avif_with_ffmpeg(src, tmp_dir / f"{dst_name}.png")
            else:
                im = Image.open(src).convert("RGBA")
            if keep_top_ratio < 1.0:
                im = im.crop((0, 0, im.width, max(1, int(im.height * keep_top_ratio))))
            portrait = crop_cover(im, 280, 720, x_bias=x_bias, y_bias=y_bias)
            save_bgra_bmp(portrait, dst)
            print(f"      {src_name} -> {dst.name} ({dst.stat().st_size} bytes)")

    print("Done!")


if __name__ == "__main__":
    main()
