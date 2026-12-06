#!/usr/bin/env python3
"""grfsre: reverse-engineering helper for Ghost Recon: Future Soldier PC v1.8 (DX11 and DX9 exes).

Generated data goes to re/out/<exe>/ (git-ignored); `build` makes it. Run from anywhere:
    python3 GRFS_PC_Patch/re/grfsre.py <command> [args] [--exe dx11|dx9|all]
Addresses are VAs in hex (0x optional). --exe defaults to dx11.

    build [--force]          disassembly (llvm-objdump, Intel syntax), its index, strings,
                             imports, RTTI map, vfunc names
    sections                 section table, image base, LAA flag
    dis VA [-n N]            N lines of disassembly from VA, annotated with known names,
                             imports, strings and vfuncs
    func VA                  one function, from VA to its ret
    xref VA                  code lines that mention VA (push/mov/cmp immediates, call/jmp targets)
    callers VA               call/jmp sites of VA
    str REGEX [--xref]       strings matching REGEX (and the code that mentions each)
    rtti REGEX               RTTI classes matching REGEX: vtables, sizes, this-offsets, bases
    vt VA [-n N]             a vtable's function pointers
    bytes VA [-n N]          raw bytes at VA
    find PATTERN             hex pattern with ?? wildcards, searched in each exe's .text
    sig VA [-n N]            a byte pattern for N instructions at VA (rel32 and absolute
                             addresses wildcarded), then where it matches in both exes
    name VA                  everything known about VA (addresses.tsv, RTTI, strings, imports)

addresses.tsv (next to this script) is the hand-kept table of known addresses: its names are
used to annotate `dis`/`func` output, so add to it as you learn things.
"""
import argparse
import array
import bisect
import re
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
GAME = HERE.parent.parent
OUT = HERE / "out"
EXES = {"dx11": "Future Soldier DX11.exe", "dx9": "Future Soldier DX9.exe"}
LLVM = GAME / "_MacDev" / "llvm" / "bin"
TABLE = HERE / "addresses.tsv"
assert array.array("I").itemsize == 4


def hexint(s):
    return int(s, 16)


class PE:
    _cache = {}

    @classmethod
    def get(cls, key):
        if key not in cls._cache:
            cls._cache[key] = cls(key)
        return cls._cache[key]

    def __init__(self, key):
        self.key = key
        self.path = GAME / EXES[key]
        d = self.data = self.path.read_bytes()
        e = struct.unpack_from("<I", d, 0x3C)[0]
        nsec = struct.unpack_from("<H", d, e + 6)[0]
        optsz, self.chars = struct.unpack_from("<HH", d, e + 20)
        opt = e + 24
        self.base = struct.unpack_from("<I", d, opt + 28)[0]
        self.size = struct.unpack_from("<I", d, opt + 56)[0]
        self.dirs = [struct.unpack_from("<II", d, opt + 96 + 8 * i) for i in range(16)]
        self.secs = []
        for i in range(nsec):
            o = opt + optsz + 40 * i
            name = d[o:o + 8].rstrip(b"\0").decode("latin-1")
            vsize, rva, rsize, roff = struct.unpack_from("<IIII", d, o + 8)
            self.secs.append((name, self.base + rva, vsize, roff, rsize))
        self.out = OUT / key
        self._idx = None
        self._names = None

    def va2off(self, va):
        for _, sva, vsz, roff, rsz in self.secs:
            if sva <= va < sva + min(vsz, rsz):
                return roff + va - sva
        return None

    def sec(self, name):
        for s in self.secs:
            if s[0] == name:
                return s
        return None

    def in_text(self, va):
        _, sva, vsz, _, _ = self.sec(".text")
        return sva <= va < sva + vsz

    def in_image(self, va):
        return self.base <= va < self.base + self.size

    def u32(self, va):
        o = self.va2off(va)
        return None if o is None else struct.unpack_from("<I", self.data, o)[0]

    def cstr(self, va, maxlen=300):
        o = self.va2off(va)
        if o is None:
            return None
        e = self.data.find(b"\0", o, o + maxlen)
        return self.data[o:e if e >= 0 else o + maxlen].decode("latin-1")

    def dwords(self, name):
        _, sva, vsz, roff, rsz = self.sec(name)
        n = min(vsz, rsz) // 4
        a = array.array("I")
        a.frombytes(self.data[roff:roff + 4 * n])
        return sva, a

    # --- disassembly index ---
    def idx(self):
        if self._idx is None:
            p = self.out / "dis.idx"
            if not p.exists():
                sys.exit(f"no {p}: run `grfsre.py build --exe {self.key}` first")
            with open(p, "rb") as f:
                n = struct.unpack("<I", f.read(4))[0]
                a = array.array("I")
                a.fromfile(f, n)
                o = array.array("I")
                o.fromfile(f, n)
            self._idx = (a, o)
        return self._idx

    def lines_from(self, va, n):
        """(addr, text) for n instructions starting at the first one at or after va."""
        a, o = self.idx()
        i = bisect.bisect_left(a, va)
        out = []
        with open(self.out / "dis.txt", "rb") as f:
            f.seek(o[i] if i < len(o) else 0)
            while len(out) < n:
                line = f.readline()
                if not line:
                    break
                m = re.match(rb"^\s+([0-9a-f]+):\s*(.*)$", line.rstrip(b"\n"))
                if m:
                    out.append((int(m.group(1), 16), m.group(2).decode("latin-1").replace("\t", " ").strip()))
        return out

    def insn_len(self, va):
        a, _ = self.idx()
        i = bisect.bisect_left(a, va)
        if i + 1 >= len(a) or a[i] != va:
            return None
        return a[i + 1] - a[i]

    # --- names used to annotate ---
    def names(self):
        if self._names is None:
            names, strings, imports = {}, {}, {}
            col = 3 if self.key == "dx11" else 4
            if TABLE.exists():
                for row in TABLE.read_text(encoding="utf-8").splitlines():
                    if not row or row.startswith("#") or row.startswith("area\t"):
                        continue
                    f = row.split("\t")
                    if len(f) > col and re.fullmatch(r"0x[0-9a-fA-F]+", f[col]):
                        names.setdefault(int(f[col], 16), f[1])
            p = self.out / "vfuncs.tsv"
            if p.exists():
                for row in p.read_text(encoding="utf-8").splitlines()[1:]:
                    va, nm = row.split("\t", 1)
                    names.setdefault(int(va, 16), nm.split(",")[0])
            p = self.out / "imports.tsv"
            if p.exists():
                for row in p.read_text(encoding="utf-8").splitlines()[1:]:
                    va, dll, fn = row.split("\t")
                    imports[int(va, 16)] = f"{dll}!{fn}"
            p = self.out / "strings.tsv"
            if p.exists():
                for row in p.read_text(encoding="utf-8").splitlines()[1:]:
                    va, _sec, kind, s = row.split("\t", 3)
                    strings[int(va, 16)] = ("L" if kind == "u" else "") + '"' + s[:70] + '"'
            self._names = (names, strings, imports)
        return self._names

    def annotate(self, text):
        names, strings, imports = self.names()
        # llvm-objdump's " <sym+0x..>" suffixes name the nearest export, which says nothing in this exe
        text = re.sub(r" <[^>]*>", "", text)
        notes = []
        for tok in re.findall(r"0x([0-9a-f]+)", text):
            v = int(tok, 16)
            for table in (names, imports, strings):
                if v in table and table[v] not in notes:
                    notes.append(table[v])
        return text + ("    ; " + " | ".join(notes) if notes else "")


# ---------------------------------------------------------------- build
def demangle(raw):
    body = raw[4:]
    if body.endswith("@@"):
        body = body[:-2]
    if "?$" in body or "?" in body:
        return raw
    return "::".join(reversed(body.split("@")))


def build(pe, force):
    pe.out.mkdir(parents=True, exist_ok=True)
    dis = pe.out / "dis.txt"
    if force or not dis.exists():
        print(f"[{pe.key}] llvm-objdump -> {dis}", flush=True)
        with open(dis, "wb") as f:
            subprocess.run([str(LLVM / "llvm-objdump"), "-d", "--no-show-raw-insn", "-M", "intel",
                            "--section=.text", str(pe.path)], stdout=f, check=True)
    print(f"[{pe.key}] index", flush=True)
    addrs, offs = array.array("I"), array.array("I")
    rx = re.compile(rb"^\s+([0-9a-f]+):")
    with open(dis, "rb") as f:
        off = 0
        for line in f:
            m = rx.match(line)
            if m:
                addrs.append(int(m.group(1), 16))
                offs.append(off)
            off += len(line)
    with open(pe.out / "dis.idx", "wb") as f:
        f.write(struct.pack("<I", len(addrs)))
        addrs.tofile(f)
        offs.tofile(f)

    print(f"[{pe.key}] strings", flush=True)
    rows = []
    for name, sva, vsz, roff, rsz in pe.secs:
        if name == ".text" or not rsz:
            continue
        blob = pe.data[roff:roff + min(vsz, rsz)]
        for m in re.finditer(rb"[\x20-\x7e]{4,}", blob):
            rows.append((sva + m.start(), name, "a", m.group().decode("latin-1")))
        for m in re.finditer(rb"(?:[\x20-\x7e]\x00){4,}", blob):
            rows.append((sva + m.start(), name, "u", m.group().decode("utf-16-le")))
    rows.sort()
    with open(pe.out / "strings.tsv", "w", encoding="utf-8") as f:
        f.write("va\tsection\tkind\tstring\n")
        for va, sec, kind, s in rows:
            f.write(f"{va:08x}\t{sec}\t{kind}\t{s}\n")

    print(f"[{pe.key}] imports", flush=True)
    rva = pe.dirs[1][0]
    o = pe.va2off(pe.base + rva)
    imp = []
    while o is not None:
        oft, _ts, _fwd, name_rva, ft = struct.unpack_from("<IIIII", pe.data, o)
        if not (oft or name_rva or ft):
            break
        dll = pe.cstr(pe.base + name_rva)
        thunk = oft or ft
        i = 0
        while True:
            t = pe.u32(pe.base + thunk + 4 * i)
            if not t:
                break
            fn = f"#{t & 0xFFFF}" if t & 0x80000000 else pe.cstr(pe.base + t + 2)
            imp.append((pe.base + ft + 4 * i, dll, fn))
            i += 1
        o += 20
    with open(pe.out / "imports.tsv", "w", encoding="utf-8") as f:
        f.write("iat_va\tdll\tname\n")
        for va, dll, fn in imp:
            f.write(f"{va:08x}\t{dll}\t{fn}\n")

    print(f"[{pe.key}] rtti", flush=True)
    tds = {}
    for sname in (".data", ".rdata"):
        s = pe.sec(sname)
        if not s:
            continue
        _, sva, vsz, roff, rsz = s
        blob = pe.data[roff:roff + min(vsz, rsz)]
        for m in re.finditer(rb"\.\?A[VU][^\x00]{1,500}\x00", blob):
            td = sva + m.start() - 8
            if pe.u32(td + 4) == 0 and pe.in_image(pe.u32(td) or 0):
                tds[td] = m.group()[:-1].decode("latin-1")
    rsva, rd = pe.dwords(".rdata")
    cols = {}
    for i in range(len(rd) - 4):
        if rd[i] == 0 and rd[i + 3] in tds and pe.in_image(rd[i + 4]):
            cols[rsva + 4 * i] = (rd[i + 1], rd[i + 3], rd[i + 4])
    out_rows, vfn = [], {}
    for i, v in enumerate(rd):
        if v not in cols:
            continue
        vt = rsva + 4 * (i + 1)
        this_off, td, chd = cols[v]
        funcs = []
        j = i + 1
        while j < len(rd) and pe.in_text(rd[j]) and (rsva + 4 * j == vt or rd[j - 1] not in cols or j == i + 1):
            if j > i + 1 and rd[j] in cols:
                break
            funcs.append(rd[j])
            j += 1
            if j < len(rd) and rd[j] in cols:
                break
        cls = demangle(tds[td])
        bases = []
        n = pe.u32(chd + 8) or 0
        bca = pe.u32(chd + 12) or 0
        for k in range(1, min(n, 64)):
            bcd = pe.u32(bca + 4 * k)
            btd = pe.u32(bcd) if bcd else None
            if btd in tds:
                bases.append(demangle(tds[btd]))
        out_rows.append((cls, vt, len(funcs), this_off, v, td, ";".join(bases)))
        for k, fva in enumerate(funcs):
            vfn.setdefault(fva, []).append(f"{cls}::vf{k}")
    out_rows.sort()
    with open(pe.out / "rtti.tsv", "w", encoding="utf-8") as f:
        f.write("class\tvtable\tnfuncs\tthis_off\tcol\ttype_descriptor\tbases\n")
        for cls, vt, nf, off, col, td, bases in out_rows:
            f.write(f"{cls}\t{vt:08x}\t{nf}\t{off}\t{col:08x}\t{td:08x}\t{bases}\n")
    with open(pe.out / "vfuncs.tsv", "w", encoding="utf-8") as f:
        f.write("func_va\tnames\n")
        for fva in sorted(vfn):
            nm = vfn[fva]
            f.write(f"{fva:08x}\t{','.join(nm[:3])}{f',+{len(nm) - 3} more' if len(nm) > 3 else ''}\n")
    print(f"[{pe.key}] done: {len(addrs)} insns, {len(rows)} strings, {len(imp)} imports, "
          f"{len(tds)} RTTI types, {len(out_rows)} vtables", flush=True)


# ---------------------------------------------------------------- patterns
def parse_pattern(text):
    toks = text.split()
    rx = b"".join(b"." if t in ("?", "??") else re.escape(bytes([int(t, 16)])) for t in toks)
    return re.compile(rx, re.DOTALL)


def find_in(pe, rx, limit=20):
    _, sva, vsz, roff, rsz = pe.sec(".text")
    blob = pe.data[roff:roff + min(vsz, rsz)]
    hits = [sva + m.start() for m in rx.finditer(blob)]
    return hits[:limit], len(hits)


def make_sig(pe, va, n):
    toks, cur = [], va
    for _ in range(n):
        ln = pe.insn_len(cur)
        if not ln or ln > 15:
            break
        o = pe.va2off(cur)
        b = pe.data[o:o + ln]
        wild = [False] * ln
        if b[0] in (0xE8, 0xE9) and ln == 5:
            wild[1:5] = [True] * 4
        if ln >= 6 and b[0] == 0x0F and 0x80 <= b[1] <= 0x8F:
            wild[ln - 4:] = [True] * 4
        for k in range(1, ln - 3):
            if pe.in_image(struct.unpack_from("<I", b, k)[0]):
                wild[k:k + 4] = [True] * 4
        toks += ["??" if w else f"{x:02X}" for x, w in zip(b, wild)]
        cur += ln
    return " ".join(toks)


# ---------------------------------------------------------------- commands
def exes(arg):
    return list(EXES) if arg == "all" else [arg]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd")
    ap.add_argument("arg", nargs="?")
    ap.add_argument("--exe", default="dx11", choices=["dx11", "dx9", "all"])
    ap.add_argument("-n", type=int, default=None)
    ap.add_argument("--force", action="store_true")
    ap.add_argument("--xref", action="store_true")
    a = ap.parse_args()

    if a.cmd == "build":
        for k in exes(a.exe if a.exe != "dx11" or a.arg != "all" else "all"):
            build(PE.get(k), a.force)
        return
    if a.cmd == "find":
        rx = parse_pattern(a.arg)
        for k in exes("all" if a.exe == "dx11" else a.exe):
            hits, total = find_in(PE.get(k), rx)
            print(f"{k}: {total} match(es) " + " ".join(f"0x{h:x}" for h in hits))
        return
    keys = exes(a.exe)
    for k in keys:
        pe = PE.get(k)
        if len(keys) > 1:
            print(f"== {k}")
        if a.cmd == "sections":
            print(f"image base 0x{pe.base:x}, size 0x{pe.size:x}, characteristics 0x{pe.chars:04x}, "
                  f"LAA {'yes' if pe.chars & 0x20 else 'no'}")
            for name, sva, vsz, roff, rsz in pe.secs:
                print(f"  {name:8} va 0x{sva:x} vsize 0x{vsz:x} file 0x{roff:x} raw 0x{rsz:x}")
        elif a.cmd in ("dis", "func"):
            va = hexint(a.arg)
            lines = pe.lines_from(va, a.n or (40 if a.cmd == "dis" else 800))
            for i, (ad, t) in enumerate(lines):
                print(f"  {ad:x}: {pe.annotate(t)}")
                if a.cmd == "func" and re.match(r"ret\b", t):
                    nxt = lines[i + 1] if i + 1 < len(lines) else None
                    if not nxt or nxt[1].startswith(("int3", "nop")) or nxt[0] % 16 == 0:
                        break
        elif a.cmd in ("xref", "callers"):
            va = hexint(a.arg)
            if a.cmd == "xref":
                rx = re.compile(rb"0x%x\b" % va)
            else:
                rx = re.compile(rb"\t(?:call|jmp)\t0x%x\b" % va)
            shown = 0
            with open(pe.out / "dis.txt", "rb") as f:
                for line in f:
                    if rx.search(line):
                        print(pe.annotate(line.decode("latin-1").rstrip().replace("\t", " ")))
                        shown += 1
                        if shown >= (a.n or 200):
                            print("  ... (more: raise -n)")
                            break
        elif a.cmd == "str":
            rx = re.compile(a.arg)
            shown = 0
            for row in (pe.out / "strings.tsv").read_text(encoding="utf-8").splitlines()[1:]:
                va, sec, kind, s = row.split("\t", 3)
                if rx.search(s):
                    print(f"0x{va} {sec} {kind} {s[:160]}")
                    if a.xref:
                        with open(pe.out / "dis.txt", "rb") as f:
                            pat = re.compile(rb"0x%x\b" % int(va, 16))
                            for line in f:
                                if pat.search(line):
                                    print("    " + line.decode("latin-1").strip().replace("\t", " "))
                    shown += 1
                    if shown >= (a.n or 100):
                        print("  ... (more: raise -n)")
                        break
        elif a.cmd == "rtti":
            rx = re.compile(a.arg)
            for row in (pe.out / "rtti.tsv").read_text(encoding="utf-8").splitlines()[1:]:
                if rx.search(row.split("\t", 1)[0]):
                    cls, vt, nf, off, col, td, bases = row.split("\t")
                    print(f"{cls}  vtable 0x{vt} ({nf} funcs, this+{off})  col 0x{col}  td 0x{td}"
                          + (f"  bases: {bases}" if bases else ""))
        elif a.cmd == "vt":
            va = hexint(a.arg)
            for k in range(a.n or 64):
                f = pe.u32(va + 4 * k)
                if f is None or not pe.in_text(f):
                    break
                first = pe.lines_from(f, 1)
                print(f"  [{k:2}] +0x{4 * k:03x} 0x{f:x}  {pe.annotate(first[0][1]) if first else ''}")
        elif a.cmd == "bytes":
            va = hexint(a.arg)
            o = pe.va2off(va)
            b = pe.data[o:o + (a.n or 32)]
            for i in range(0, len(b), 16):
                print(f"  {va + i:08x}: " + " ".join(f"{x:02X}" for x in b[i:i + 16]))
        elif a.cmd == "sig":
            va = hexint(a.arg)
            sig = make_sig(pe, va, a.n or 6)
            print(f"pattern ({k} 0x{va:x}): {sig}")
            rx = parse_pattern(sig)
            for k2 in EXES:
                hits, total = find_in(PE.get(k2), rx)
                print(f"  {k2}: {total} match(es) " + " ".join(f"0x{h:x}" for h in hits))
        elif a.cmd == "name":
            va = hexint(a.arg)
            names, strings, imports = pe.names()
            for label, table in (("name", names), ("string", strings), ("import", imports)):
                if va in table:
                    print(f"{label}: {table[va]}")
            if TABLE.exists():
                for row in TABLE.read_text(encoding="utf-8").splitlines():
                    if re.search(r"\b0x%x\b" % va, row):
                        print("table: " + row.replace("\t", " | "))
            for row in (pe.out / "rtti.tsv").read_text(encoding="utf-8").splitlines()[1:]:
                if f"\t{va:08x}\t" in row:
                    print("rtti: " + row.replace("\t", " | "))
        else:
            sys.exit(f"unknown command {a.cmd!r}; see --help")


if __name__ == "__main__":
    main()
