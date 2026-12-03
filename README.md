# gc-card

Clean-room pure-Rust Dolphin-compatible GameCube memory card (GCI-folder) library and drop-in C99/C++17 `CARD*` ABI.

`gc-card` is MIT-licensed, zero-`unsafe` by default (`#![forbid(unsafe_code)]` on all Rust core modules), and has a single runtime dependency (`thiserror` only — zero SDL3 or C dependencies).

## Features

- **Dolphin GCI-folder compatibility**:
  - Exact 64-byte big-endian `CardDir` (`CARDDir`) header codec + `0x2000`-byte (8192-byte) sectors, 127 directory slots, default 16 MB / 128 Mbit card (2043 usable blocks).
  - Dolphin-compatible `<company>-<game>-<filename>.gci` filename sanitization and deterministic `.gci` directory scanning.
  - Crash-safe PID + atomic-counter sibling writes (`write_file_atomic`) on Linux, macOS, and Windows with arbitrary Unicode path lengths.
  - Safe `unmount()` (clears slot state so re-`mount()` rescans external `.gci` additions), safe `format()` (removes only `.gci` regular files in the card directory), and soft-delete backup to `_deleted/`.
  - Overflow-safe `CARDGetStatus` banner/icon/comment offset calculation (including `u32::MAX` sentinel handling).
- **Zero-global-state Rust API (`CardSlot` / `MemoryCard`)**:
  - Open any GCI folder directly from save editors, mod managers, or game tools; list saves across all games, inspect headers/banners/icons/comments, read/write save blocks, import/export `GciFile`, and create/rename/delete `.gci` files.
- **Opt-in C99 / C++17 ABI (`c-api` feature & `bindings/c`)**:
  - Drop-in `include/gc_card.h` with explicit `uint8_t`/`int32_t` types (safe under `-std=c99 -Dbool=int` and `-std=c++17`), full Dolphin `CARD*` ABI symbols, and decoupled `GcCardHooks` (`base_dir`, `game_code`, `company_code`, `on_async_post`, `on_clock_get_time`, `on_rollback_active`, `on_memory_touch`).
  - `gc_card::C_HEADER` and `gc_card::export_c_api!()` for single-staticlib Rust-bundling hosts.

## Quick example

```rust,no_run
use gc_card::{CardSlot, SECTOR_SIZE};

let mut card = CardSlot::open_or_create_folder("/tmp/USA/Card A", *b"GALE", *b"01")?;
let handle = card.create("SuperSmashBros0110290334", 2 * SECTOR_SIZE as u32, 123_456)?;
let payload = vec![0xA5; 2 * SECTOR_SIZE];
card.write(handle.file_no, 0, &payload)?;
card.close(handle.file_no)?;

for file in card.list_files()? {
    println!("{}: {} bytes", file.disk_name, file.dir.data_len());
}
# Ok::<(), gc_card::CardError>(())
```

## License

MIT — see [LICENSE](LICENSE).
