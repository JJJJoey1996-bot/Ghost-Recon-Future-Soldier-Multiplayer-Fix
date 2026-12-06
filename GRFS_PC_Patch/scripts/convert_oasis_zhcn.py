#!/usr/bin/env python3
"""Convert Interwise Traditional Chinese Oasis_English.inf (Main + DLC2) to Simplified Chinese,
localize terminology for Mainland China, keep Guerrilla 'WAVE' untranslated, and verify GBK support."""

from __future__ import annotations

import ctypes
import pathlib
import re

LCMAP_SIMPLIFIED_CHINESE = 0x02000000
LCID_ZH_CN = 0x0804

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
LCMapStringW = kernel32.LCMapStringW
LCMapStringW.argtypes = [
    ctypes.c_uint32,
    ctypes.c_uint32,
    ctypes.c_wchar_p,
    ctypes.c_int,
    ctypes.c_wchar_p,
    ctypes.c_int,
]
LCMapStringW.restype = ctypes.c_int


def to_simplified_win32(text: str) -> str:
    if not text:
        return text
    n = LCMapStringW(LCID_ZH_CN, LCMAP_SIMPLIFIED_CHINESE, text, len(text), None, 0)
    if n <= 0:
        return text
    buf = ctypes.create_unicode_buffer(n + 1)
    LCMapStringW(LCID_ZH_CN, LCMAP_SIMPLIFIED_CHINESE, text, len(text), buf, n)
    return buf.value[:n]


# Applied BEFORE Windows LCMapStringW (longest match first order preserved)
GLOSSARY_TW_TO_CN: list[tuple[str, str]] = [
    ("預設值", "默认值"),
    ("預設", "默认"),
    ("介面", "界面"),
    ("選單", "菜单"),
    ("清單", "列表"),
    ("設定", "设置"),
    ("滑鼠", "鼠标"),
    ("解析度", "分辨率"),
    ("伺服器", "服务器"),
    ("網路", "网络"),
    ("連線", "联机"),
    ("記憶體", "内存"),
    ("顯示卡", "显卡"),
    ("螢幕", "屏幕"),
    ("載入", "加载"),
    ("儲存", "保存"),
    ("資料", "数据"),
    ("帳號", "账号"),
    ("訊息", "消息"),
    ("資訊", "信息"),
    ("品質", "画质"),
    ("畫質", "画质"),
    ("準星", "准星"),
    ("後座力", "后坐力"),
    ("雷射", "激光"),
    ("煙霧彈", "烟雾弹"),
    ("閃光彈", "闪光弹"),
    ("散彈槍", "霰弹枪"),
    ("飛彈", "导弹"),
    ("砲塔", "炮塔"),
    ("光學鏡", "光学镜"),
    ("著色", "着色"),
    ("匿蹤", "潜行"),
    ("連勝", "连胜"),
    ("重新啟動", "重启"),
    ("游擊隊", "游击"),
    ("游擊", "游击"),
    ("裡", "里"),
    ("裏", "里"),
    ("臺", "台"),
    ("檯", "台"),
    ("儘", "尽"),
    ("砲", "炮"),
    ("硬碟", "硬盘"),
    ("釋出", "释放"),
    ("遺失", "丢失"),
    ("然後", "然后"),
    ("之後", "之后"),
    ("以後", "以后"),
    ("最後", "最后"),
    ("背後", "背后"),
    ("前後", "前后"),
    ("後", "后"),
]

# Explicit clean overrides where WAVE replaces clunky Chinese translations
EXPLICIT_OVERRIDES: dict[str, str] = {
    "101931": "WAVE",
    "101934": "团队 WAVE 得分",
    "101941": "WAVE 已完成",
    "112916": "WAVE STREAKS",
    "114442": "重新开始上一 WAVE",
    "114669": "// 选择 WAVE",
    "117516": "WAVE 刷新倒计时：{0}",
    "118136": "你即将回到上一 WAVE。你在地图上的当前进度都会丢失。确定返回上一 WAVE 吗？",
    "118137": "你即将回到上一 WAVE。所有未保存的进度都会丢失。确定返回上一 WAVE 吗？",
    "118196": "该区域已全面占领。干得好，你击败了全部 50 WAVE 敌人！",
    "118336": "1416:112916:WAVE STREAKS",
    "118871": "跳过 WAVE 间歇",
    "118873": "正在跳过 WAVE 间歇",
    "118941": "按住：打开 WAVE STREAK",
    "123813": "按住 [A406] 打开 WAVE STREAK 菜单",
    "123894": "轻按：跳过 WAVE 间歇",
    "123897": "选择 WAVE STREAK",
    "124479": "战术地图 / 跳过 WAVE 间歇",
}

NON_GUERRILLA_KEEP_IDS = {"117733", "114320", "102586"}

TAG_SPLIT_RE = re.compile(r"(\[[^\]]*\]|\{[^}]*\}|<br>)")


def convert_preserving_tags(text: str) -> str:
    parts = TAG_SPLIT_RE.split(text)
    out = []
    for part in parts:
        if not part:
            continue
        if TAG_SPLIT_RE.fullmatch(part):
            out.append(part)
        else:
            s = part
            for src, dst in GLOSSARY_TW_TO_CN:
                s = s.replace(src, dst)
            out.append(to_simplified_win32(s))
    return "".join(out)


def replace_wave_terms(text: str) -> str:
    for pat in (
        "波敌人攻势",
        "波攻击",
        "波敌人",
        "波攻势",
        "攻击波",
        "偷袭波",
        "中间波",
        "波间隔",
        "波数",
        "波",
    ):
        text = text.replace(pat, " WAVE ")
    text = re.sub(r"[ ]{2,}", " ", text)
    text = re.sub(r"([（(“《\[/])\s+WAVE", r"\1WAVE", text)
    text = re.sub(r"WAVE\s+([，。、：；！？）)”》\],])", r"WAVE\1", text)
    return text.strip()


def normalize_for_gbk(text: str, non_gbk_counter: dict[str, int]) -> str:
    # Fast path (note: surrogates from raw non-UTF8 bytes in PlayStation® strings are preserved intact)
    try:
        text.encode("gbk", errors="surrogateescape")
        return text
    except UnicodeEncodeError:
        pass

    fallback = {
        "\u00a0": " ",
        "\u200b": "",
        "\ufeff": "",
        "\u2013": "-",
        "\u2014": "—",
        "\u2022": "·",
        "\u2026": "…",
        "\u2122": "TM",
        "\u00ae": "(R)",
        "\u00a9": "(C)",
        "\u00b4": "'",
        "\u00ab": "«",
        "\u00bb": "»",
        "\u25a0": "■",
        "\u25cf": "●",
        "妳": "你",
        "牠": "它",
        "著": "着",
        "線": "线",
        "啓": "启",
        "爲": "为",
    }
    chars = []
    for ch in text:
        if 0xDC80 <= ord(ch) <= 0xDCFF:
            chars.append(ch)
            continue
        ch2 = fallback.get(ch, ch)
        try:
            ch2.encode("gbk")
            chars.append(ch2)
        except UnicodeEncodeError:
            non_gbk_counter[ch2] = non_gbk_counter.get(ch2, 0) + 1
            chars.append("?" if ord(ch2) > 127 else ch2)
    return "".join(chars)


def load_eng_map(path: pathlib.Path) -> dict[str, str]:
    m: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8", errors="surrogateescape").splitlines()[4:]:
        parts = line.split(":", 3)
        if len(parts) == 4:
            m[parts[0]] = parts[3]
    return m


def process_inf(src_iw: pathlib.Path, src_eng: pathlib.Path, dst_out: pathlib.Path) -> None:
    iw_lines = src_iw.read_text(encoding="utf-8", errors="surrogateescape").splitlines()
    eng_map = load_eng_map(src_eng)

    header = iw_lines[:4]
    out_lines = list(header)
    non_gbk: dict[str, int] = {}
    wave_replaced = 0

    for line in iw_lines[4:]:
        parts = line.split(":", 3)
        if len(parts) != 4:
            out_lines.append(line)
            continue
        str_id, typ, mask, txt = parts
        if str_id in EXPLICIT_OVERRIDES:
            new_txt = EXPLICIT_OVERRIDES[str_id]
            wave_replaced += 1
        else:
            new_txt = convert_preserving_tags(txt)
            eng_txt = eng_map.get(str_id, "")
            if str_id not in NON_GUERRILLA_KEEP_IDS and "wave" in eng_txt.lower() and "波" in new_txt:
                new_txt = replace_wave_terms(new_txt)
                wave_replaced += 1

        new_txt = normalize_for_gbk(new_txt, non_gbk)
        out_lines.append(f"{str_id}:{typ}:{mask}:{new_txt}")

    dst_out.parent.mkdir(parents=True, exist_ok=True)
    raw_out = ("\n".join(out_lines) + "\n").encode("utf-8", errors="surrogateescape")
    dst_out.write_bytes(raw_out)
    print(f"[OK] {dst_out} (entries={len(out_lines)-4}, wave_kept={wave_replaced}, non_gbk_dropped={non_gbk})")


def main() -> None:
    iw_root = pathlib.Path(r"D:\幽灵行动未来战士重编译项目\英特卫汉化绿色包(含DLC)\英特卫汉化绿色包")
    game_root = pathlib.Path(r"D:\Tom Clancy's Ghost Recon Future Soldier")
    eng_bak = game_root / "backup_english_oasis"

    process_inf(
        iw_root / "Language" / "Oasis_English.inf",
        eng_bak / "Language" / "Oasis_English.inf",
        game_root / "Language" / "Oasis_English.inf",
    )
    process_inf(
        iw_root / "DLC" / "dlc2" / "Language" / "Oasis_English.inf",
        eng_bak / "DLC" / "dlc2" / "Language" / "Oasis_English.inf",
        game_root / "DLC" / "dlc2" / "Language" / "Oasis_English.inf",
    )


if __name__ == "__main__":
    main()
