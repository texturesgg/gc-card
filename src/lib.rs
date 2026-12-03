//! Clean-room pure-Rust Dolphin-compatible GameCube memory card (GCI-folder)
//! library and opt-in C99/C++17 `CARD*` ABI.
//!
//! `gc-card` implements Dolphin's GCI-folder memory card format:
//! - 64-byte big-endian [`CardDir`] (`CARDDir`) headers + 8192-byte (`0x2000`)
//!   sectors, up to 127 save files per card, default 16 MB (128 Mbit / 2043
//!   usable blocks).
//! - Dolphin-compatible `<company>-<game>-<filename>.gci` filename sanitization
//!   and deterministic `.gci` directory scanning.
//! - PID + atomic-counter sibling atomic file writes ([`write_file_atomic`])
//!   with full Unicode path support across Linux, macOS, and Windows.
//! - Zero-global-state [`CardSlot`] / [`MemoryCard`] API for save editors,
//!   mod managers, and Rust game hosts.
//! - Optional `c-api` feature exporting [`C_HEADER`] (`include/gc_card.h`),
//!   [`export_c_api!`], decoupled [`ffi::GcCardHooks`], and the full Dolphin
//!   `CARD*` C99 ABI.

#![cfg_attr(not(feature = "c-api"), forbid(unsafe_code))]

#[forbid(unsafe_code)]
mod error;
/// Optional C99/C++17 FFI bindings (`c-api` feature).
#[cfg(feature = "c-api")]
pub mod ffi;
#[forbid(unsafe_code)]
mod fs_util;
#[forbid(unsafe_code)]
mod gci;
#[forbid(unsafe_code)]
mod slot;

pub use error::{
    CARD_RESULT_BROKEN, CARD_RESULT_BUSY, CARD_RESULT_CANCELED, CARD_RESULT_ENCODING, CARD_RESULT_EXIST,
    CARD_RESULT_FATAL_ERROR, CARD_RESULT_INSSPACE, CARD_RESULT_IOERROR, CARD_RESULT_LIMIT, CARD_RESULT_NAMETOOLONG,
    CARD_RESULT_NOCARD, CARD_RESULT_NOENT, CARD_RESULT_NOFILE, CARD_RESULT_NOPERM, CARD_RESULT_READY,
    CARD_RESULT_UNLOCKED, CARD_RESULT_WRONGDEVICE, CardError, CardResult,
};
#[cfg(feature = "c-api")]
pub use ffi::C_HEADER;
pub use fs_util::write_file_atomic;
pub use gci::{
    BANNER_HEIGHT, BANNER_WIDTH, BLOCKS_PER_MBIT, CARD_ATTR_COMPANY, CARD_ATTR_GLOBAL, CARD_ATTR_NO_COPY,
    CARD_ATTR_NO_MOVE, CARD_ATTR_PUBLIC, CARD_ENCODE_ANSI, CARD_ENCODE_SJIS, CARD_STAT_ANIM_BOUNCE,
    CARD_STAT_ANIM_LOOP, CARD_STAT_ANIM_MASK, CARD_STAT_BANNER_C8, CARD_STAT_BANNER_MASK, CARD_STAT_BANNER_NONE,
    CARD_STAT_BANNER_RGB5A3, CARD_STAT_ICON_C8, CARD_STAT_ICON_MASK, CARD_STAT_ICON_NONE, CARD_STAT_ICON_RGB5A3,
    CARD_STAT_SPEED_END, CARD_STAT_SPEED_FAST, CARD_STAT_SPEED_MASK, CARD_STAT_SPEED_MIDDLE, CARD_STAT_SPEED_SLOW,
    COMMENT_SIZE, CardDir, CardStat, DEFAULT_MEM_SIZE_MBIT, DEFAULT_USABLE_BLOCKS, Encoding, FILENAME_MAX,
    GCI_HEADER_SIZE, GCN_UNIX_EPOCH_OFFSET, GciFile, ICON_HEIGHT, ICON_MAX, ICON_WIDTH, MAX_FILES, NUM_CHANNELS,
    NUM_SYSTEM_BLOCKS, Region, SECTOR_SIZE, TLUT_SIZE, banner_byte_size, banner_tlut_byte_size, current_gcn_timestamp,
    format_gci_filename, icon_byte_size, region_for_game,
};
pub use slot::{CardSlot, FileHandle, FileSummary, FreeBlocks, MemoryCard};
