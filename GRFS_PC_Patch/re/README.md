# re/: reverse-engineering kit for Future Soldier PC v1.8

Everything learned about the game's exes, in a form the next session can query instead of re-deriving.
Both exes are 32-bit, image base 0x400000; `Future Soldier DX11.exe` is the one players run, the DX9 exe is
ported where it matters (the ASI patches both by byte pattern).

| Path | What | In git |
| :--- | :--- | :--- |
| `grfsre.py` | the query tool (below); its docstring lists every command | yes |
| `addresses.tsv` | the hand-kept table of known addresses, DX11 and DX9 side by side | yes |
| `notes/prudp.md` | the game's PRUDP stack: packet layout, receive path, faults, timers, how the patch cuts a sign-in | yes |
| `notes/online_waits.md` | the game's waits above PRUDP: RMC deadlines, login, OnlineConfig, public URL, QoS, Lighthouse, host migration, leaving, logout; what the ASI shortens and what it leaves | yes |
| `notes/patch_waits.md` | snapshot of the patch's own waits (orbit, bridge, server) with measured timelines, from before the 12th pass | yes |
| `out/dx11/`, `out/dx9/` | generated dumps, about 400 MB together | no (`.gitignore`: `re/out/`) |

## Generating out/

```bash
python3 GRFS_PC_Patch/re/grfsre.py build --exe all
```

Mac only as written: it runs `_MacDev/llvm/bin/llvm-objdump` and reads the exes from the game folder above
`GRFS_PC_Patch`. It takes a few minutes; `--force` rebuilds. Per exe it writes:

| File | Columns / format |
| :--- | :--- |
| `dis.txt` | full `.text` disassembly, llvm-objdump Intel syntax (125 MB DX11, 191 MB DX9). Never read it whole: use `dis`, `func`, `xref`, `callers` |
| `dis.idx` | binary index (instruction VA -> offset in `dis.txt`) that `dis` and `func` use |
| `strings.tsv` | `va section kind string`; kind `a` = ASCII, `u` = UTF-16 |
| `imports.tsv` | `iat_va dll name` (`#22` = by ordinal) |
| `rtti.tsv` | `class vtable nfuncs this_off col type_descriptor bases` (MSVC RTTI; 1,725 vtables in DX11, 2,020 in DX9) |
| `vfuncs.tsv` | `func_va names`: every function some vtable points to, named `Class::vfN` |

## Commands (`--exe dx11` is the default; `dx9` or `all`)

In zsh, use a function, not a variable: `R() { python3 GRFS_PC_Patch/re/grfsre.py "$@"; }`.

| Command | Use |
| :--- | :--- |
| `sections` | section table, image base, LAA flag |
| `dis VA [-n N]` | N lines from VA, annotated with table names, imports, strings and vfuncs |
| `func VA` | one function, VA to its `ret` |
| `xref VA` / `callers VA` | code that mentions VA / calls or jumps to it |
| `str REGEX [--xref]` | strings, and the code that uses each |
| `rtti REGEX` / `vt VA [-n N]` | classes with their vtables / a vtable's slots |
| `bytes VA [-n N]` | raw bytes |
| `find "8B 0D ?? ?? ..."` | a byte pattern in `.text`, with its match count per exe |
| `sig VA [-n N]` | a pattern for N instructions at VA (rel32 and in-image addresses wildcarded), then where it matches in both exes: the way to port a DX11 address to DX9 |
| `name VA` | everything known about VA |

## addresses.tsv conventions

- Columns: `area name kind dx11 dx9 value note`, tab-separated; `#` lines are comments.
- `kind`: `func` (function start), `code` (an instruction inside one), `const` (an immediate in code; `value`
  holds the stock value), `vtable`, `data` (a global), `field` (a structure offset; the dx11 column holds
  `+0x..` and dx9 is empty).
- `dx9` `?` means not ported yet: `sig <dx11 va> -n 12 --exe all` usually finds it.
- Areas so far: `prudp`, `pb`, `rmc`, `login`, `config`, `nat`, `qos`, `hermes`, `lighthouse`, `migration`,
  `session`. One row per address; the `name` column is what `dis` and `func` print after `;`.
- Add a row whenever you learn what an address does, even half-sure ("inferred", "purpose not determined").

## Adding an ASI patch for something found here

1. `sig <va> -n 12 --exe all` until the pattern matches once in each exe (or a known number of times).
2. In `src/futuresoldierfix/src/dllmain.cpp`, find it with `Memory::PatternScan` (or `PatternScanAll`),
   check the bytes you change hold the stock value, patch with `Memory::PatchBytes` or hook with safetyhook
   (`OnlineWaits()` and `PunkBuster()` are the models), log one line per change, and add an ini key.
3. Add the rows here (with the pattern in `note`) and a line to `docs/HISTORY.md`.
