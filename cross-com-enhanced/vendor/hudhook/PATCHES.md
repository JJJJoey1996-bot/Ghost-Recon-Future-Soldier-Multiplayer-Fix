# Patched hudhook 0.8.1

This is the published hudhook 0.8.1 crate (crates.io, git sha1 0ed5ab83), MIT licensed (see
`LICENSE`), used by the root `Cargo.toml`'s `[patch.crates-io]`. Only these files are changed, at
the lines marked "5th Echelon patch" (plus a `[lints.rust] non_snake_case = "allow"` at the end of
`Cargo.toml`, because Cargo shows a path dependency's warnings where it hid them for the crates.io
copy):

`src/renderer/backend/dx9.rs`:
- The DirectX 9 vertex buffer was created at `capacity * size_of::<DrawVert>()` (20 bytes a
  vertex) but filled with `CustomVertex` (24 bytes). A frame with between about 83% and 100% of
  the buffer's capacity in vertices overran it, and every such frame failed to render
  (`HRESULT(0x80004005)`), so the overlay vanished while still taking input. It's now sized by
  `size_of::<CustomVertex>()`; the then-unused `DrawVert` import is dropped. The index buffer was
  already sized by the type it's filled with (`DrawIdx`).
- When drawing failed, `?` returned before `StateBackup::restore`, leaving the game's D3D9 device
  state as the overlay set it. The state is now restored on every path after the backup.

`src/hooks/dx11.rs`:
- `check()`: whether the dummy device and swap chain the hook needs can be made, so the caller
  can run without the overlay instead of `ImguiDx11Hooks::new` panicking (mpw, 2026-10-18).
- The dummy device is asked for in four ways in turn (null, null at 11.0 only, WARP, the real
  adapter) with a 64×64 buffer of its own, where upstream asks once for a null device sized by
  the dummy window; some systems refused that (`0x80004005`, `0x80070057`). Which one worked is
  logged when it isn't the first.
- `ImguiDx11Hooks::new` hooks the `Present` that `check()` found, instead of making the dummy
  device a second time and panicking if that one fails (flaky on the systems needing a fallback).

`src/renderer/backend/dx11.rs` & `src/hooks/dx11.rs`:
- Skip empty frames (`total_vtx_count == 0`) so closed-overlay frames do zero D3D11 state mutations or `Map`/`Unmap` calls.
- Back up and restore `OMGetRenderTargets`/`OMSetRenderTargets`, `GS`/`HS`/`DS` shaders (unbinding `GS`/`HS`/`DS` during ImGui draw for games using DX11 tessellation; the compute shader is left bound, as it isn't part of a draw and isn't backed up), unconditional slot-0 SRV/sampler/VS-CB restore, safe bounded viewport/scissor counts, and `StateBackup::restore` even on draw error.
- Release CPU-side ImGui TTF & RGBA32 atlas memory right after GPU upload (in both `dx11.rs` and `dx9.rs`): iterate `ImFontAtlas::ConfigData` to `igMemFree` and null owned `FontData` buffers directly instead of calling `clear_input_data()` (which wipes `CustomRects` and resets `PackIdMouseCursors = -1`, crashing when `io.mouse_draw_cursor = true`), alongside `clear_tex_data()` for the RGBA32 CPU buffer; and log `GetDeviceRemovedReason` once if `DEVICE_REMOVED`/`DEVICE_RESET` occurs.

`src/renderer/backend/dx9.rs` & `src/renderer/backend/dx11.rs`:
- A draw command whose texture id the heap never handed out (one an overlay kept from a renderer
  since rebuilt) is skipped, where indexing the heap with it panicked inside the game's frame.

`src/renderer/backend/dx11.rs`:
- A shader that fails to compile is an error (no overlay), where `expect` panicked inside the
  game's `Present`.

`src/util.rs`:
- `print_error_blob` built its `String` over the blob's own memory with `from_raw_parts`, so
  dropping it freed Direct3D's memory with Rust's allocator; it now copies the text out.

`src/renderer/input.rs`:
- `WM_CHAR` carrying a UTF-16 surrogate (half an emoji, as some IMEs send) panicked on
  `char::from_u32(..).unwrap()` inside the game's window procedure, aborting the game; such a
  message is now dropped.

`src/renderer/pipeline.rs`:
- A window with no size (minimised) skips the frame and returns `Ok`, where upstream failed it
  with two logged errors each frame, thousands a second.

The same patched copy is used by 5th Echelon Enhanced (Splinter Cell: Blacklist), where these
fixes were made; Cross-Com's overlay (`client/orbit/src/overlay`) uses it unchanged.

Remove this folder and the patch entry once an upstream release has all of these.
