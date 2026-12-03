//! Dolphin-compatible GameCube `.gci` header (`CARDDir`), `CARDStat` offset
//! layout, filename sanitization, and region/encoding helpers.

#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{CardError, CardResult};

/// Memory card sector (block) size in bytes (`0x2000` = 8192 bytes).
pub const SECTOR_SIZE: usize = 8192;
/// Size of a Dolphin `.gci` file header (`CARDDir`) in bytes (`0x40` = 64 bytes).
pub const GCI_HEADER_SIZE: usize = 64;
/// Maximum GameCube save filename length in bytes.
pub const FILENAME_MAX: usize = 32;
/// Maximum number of directory entries (save files) on a GameCube memory card.
pub const MAX_FILES: usize = 127;
/// Maximum number of animation icon frames in a save banner/icon block.
pub const ICON_MAX: usize = 8;
/// Number of GameCube memory card slots (`Card A` = 0, `Card B` = 1).
pub const NUM_CHANNELS: usize = 2;
/// Number of reserved system blocks on a GameCube memory card.
pub const NUM_SYSTEM_BLOCKS: u16 = 5;
/// Default card capacity in megabits (128 Mbit = 16 MB = 2048 blocks).
pub const DEFAULT_MEM_SIZE_MBIT: u16 = 128;
/// Blocks per megabit on a GameCube memory card (`16` * `8192` = 128 KiB = 1 Mbit).
pub const BLOCKS_PER_MBIT: u32 = 16;
/// Default usable blocks on a 128 Mbit card (`2048 - 5 = 2043`).
pub const DEFAULT_USABLE_BLOCKS: u32 = (DEFAULT_MEM_SIZE_MBIT as u32) * BLOCKS_PER_MBIT - (NUM_SYSTEM_BLOCKS as u32);
/// Size of the two-line save comment block in bytes.
pub const COMMENT_SIZE: u32 = 64;

/// Save banner width in pixels.
pub const BANNER_WIDTH: u32 = 96;
/// Save banner height in pixels.
pub const BANNER_HEIGHT: u32 = 32;
/// Save icon width in pixels.
pub const ICON_WIDTH: u32 = 32;
/// Save icon height in pixels.
pub const ICON_HEIGHT: u32 = 32;
/// C8 palette (TLUT) size in bytes (256 RGB5A3 entries).
pub const TLUT_SIZE: u32 = 512;

/// Public file attribute (`CARD_ATTR_PUBLIC`).
pub const CARD_ATTR_PUBLIC: u8 = 0x04;
/// Disallow copy (`CARD_ATTR_NO_COPY`).
pub const CARD_ATTR_NO_COPY: u8 = 0x08;
/// Disallow move (`CARD_ATTR_NO_MOVE`).
pub const CARD_ATTR_NO_MOVE: u8 = 0x10;
/// Global attribute (`CARD_ATTR_GLOBAL`).
pub const CARD_ATTR_GLOBAL: u8 = 0x20;
/// Company attribute (`CARD_ATTR_COMPANY`).
pub const CARD_ATTR_COMPANY: u8 = 0x40;

/// No banner (`CARD_STAT_BANNER_NONE`).
pub const CARD_STAT_BANNER_NONE: u8 = 0;
/// 8-bit indexed color (C8 + 512-byte TLUT) banner (`CARD_STAT_BANNER_C8`).
pub const CARD_STAT_BANNER_C8: u8 = 1;
/// 16-bit RGB5A3 banner (`CARD_STAT_BANNER_RGB5A3`).
pub const CARD_STAT_BANNER_RGB5A3: u8 = 2;
/// Bitmask for banner format in `banner_format` (`CARD_STAT_BANNER_MASK`).
pub const CARD_STAT_BANNER_MASK: u8 = 3;

/// Looping icon animation (`CARD_STAT_ANIM_LOOP`).
pub const CARD_STAT_ANIM_LOOP: u8 = 0;
/// Ping-pong/bounce icon animation (`CARD_STAT_ANIM_BOUNCE`).
pub const CARD_STAT_ANIM_BOUNCE: u8 = 4;
/// Bitmask for icon animation mode in `banner_format` (`CARD_STAT_ANIM_MASK`).
pub const CARD_STAT_ANIM_MASK: u8 = 4;

/// No icon (`CARD_STAT_ICON_NONE`).
pub const CARD_STAT_ICON_NONE: u16 = 0;
/// 8-bit indexed color (C8) icon (`CARD_STAT_ICON_C8`).
pub const CARD_STAT_ICON_C8: u16 = 1;
/// 16-bit RGB5A3 icon (`CARD_STAT_ICON_RGB5A3`).
pub const CARD_STAT_ICON_RGB5A3: u16 = 2;
/// Bitmask per icon slot in `icon_format` (`CARD_STAT_ICON_MASK`).
pub const CARD_STAT_ICON_MASK: u16 = 3;

/// End of icon animation (`CARD_STAT_SPEED_END`).
pub const CARD_STAT_SPEED_END: u16 = 0;
/// Fast icon frame speed (`CARD_STAT_SPEED_FAST`).
pub const CARD_STAT_SPEED_FAST: u16 = 1;
/// Medium icon frame speed (`CARD_STAT_SPEED_MIDDLE`).
pub const CARD_STAT_SPEED_MIDDLE: u16 = 2;
/// Slow icon frame speed (`CARD_STAT_SPEED_SLOW`).
pub const CARD_STAT_SPEED_SLOW: u16 = 3;
/// Bitmask per icon slot in `icon_speed` (`CARD_STAT_SPEED_MASK`).
pub const CARD_STAT_SPEED_MASK: u16 = 3;

/// ANSI/Windows-1252 card encoding (`CARD_ENCODE_ANSI`).
pub const CARD_ENCODE_ANSI: u16 = 0;
/// Shift-JIS card encoding (`CARD_ENCODE_SJIS`).
pub const CARD_ENCODE_SJIS: u16 = 1;

/// Seconds between Unix epoch (`1970-01-01 00:00:00 UTC`) and GameCube epoch
/// (`2000-01-01 00:00:00 UTC`).
pub const GCN_UNIX_EPOCH_OFFSET: u64 = 946_684_800;

/// Dolphin memory card folder region (`USA`, `EUR`, or `JAP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    /// North America (`USA`).
    Usa,
    /// Europe / PAL (`EUR`).
    Eur,
    /// Japan (`JAP`).
    Jap,
}

impl Region {
    /// Infers the Dolphin region folder from the 4th byte of a GameCube game code.
    ///
    /// Matches Dolphin's mapping: `'P'` -> `EUR`, `'J'` -> `JAP`, anything else -> `USA`.
    #[must_use]
    pub const fn from_game_code(game_code: &[u8; 4]) -> Self {
        match game_code[3] {
            b'P' => Self::Eur,
            b'J' => Self::Jap,
            _ => Self::Usa,
        }
    }

    /// Returns the Dolphin subfolder name (`"USA"`, `"EUR"`, or `"JAP"`).
    #[must_use]
    pub const fn folder_name(self) -> &'static str {
        match self {
            Self::Usa => "USA",
            Self::Eur => "EUR",
            Self::Jap => "JAP",
        }
    }

    /// Returns the default GameCube memory card text encoding for this region.
    #[must_use]
    pub const fn default_encoding(self) -> Encoding {
        match self {
            Self::Jap => Encoding::Sjis,
            Self::Usa | Self::Eur => Encoding::Ansi,
        }
    }
}

/// Infers the Dolphin region folder name (`"USA"`, `"EUR"`, or `"JAP"`) from an
/// optional 4-byte game code string.
#[must_use]
pub fn region_for_game(game: &str) -> Region {
    let bytes = game.as_bytes();
    if bytes.len() == 4 {
        Region::from_game_code(&[bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        Region::Usa
    }
}

/// GameCube memory card character encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Encoding {
    /// ANSI / Latin-1 (`CARD_ENCODE_ANSI = 0`).
    Ansi = CARD_ENCODE_ANSI,
    /// Shift-JIS (`CARD_ENCODE_SJIS = 1`).
    Sjis = CARD_ENCODE_SJIS,
}

impl Encoding {
    /// Converts this encoding to its Dolphin `u16` value.
    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self as u16
    }

    /// Converts a Dolphin encoding value (`0` or `1`) into [`Encoding`].
    #[must_use]
    pub const fn from_u16(v: u16) -> Option<Self> {
        match v {
            CARD_ENCODE_ANSI => Some(Self::Ansi),
            CARD_ENCODE_SJIS => Some(Self::Sjis),
            _ => None,
        }
    }
}

/// Returns the current host wall-clock timestamp in seconds since the GameCube
/// epoch (`2000-01-01 00:00:00 UTC`), saturating to `0` if before year 2000 or
/// `u32::MAX` if beyond year 2136.
#[must_use]
pub fn current_gcn_timestamp() -> u32 {
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Ok(dur) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return 0;
        };
        let secs = dur.as_secs().saturating_sub(GCN_UNIX_EPOCH_OFFSET);
        u32::try_from(secs).unwrap_or(u32::MAX)
    }
}

/// 64-byte big-endian GameCube memory card directory entry (`CARDDir` / `.gci` header).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardDir {
    /// 4-byte ASCII game ID (e.g. `*b"GALE"`).
    pub game_code: [u8; 4],
    /// 2-byte ASCII maker/company code (e.g. `*b"01"`).
    pub company: [u8; 2],
    /// Reserved byte at offset `0x06` (preserved across decode/encode).
    pub pad0: u8,
    /// Banner pixel format (`bits 0..2`) and icon animation mode (`bit 2`).
    pub banner_format: u8,
    /// NUL-padded save filename (up to 32 bytes; may lack NUL if 32 bytes long).
    pub file_name: [u8; FILENAME_MAX],
    /// Last modification timestamp in seconds since `2000-01-01 00:00:00`.
    pub time: u32,
    /// Byte offset of banner/icon data inside payload, or `u32::MAX` if unused.
    pub icon_addr: u32,
    /// Packed 2-bit-per-frame icon pixel formats for 8 icon slots.
    pub icon_format: u16,
    /// Packed 2-bit-per-frame icon animation speeds for 8 icon slots.
    pub icon_speed: u16,
    /// File attribute bitmask (`CARD_ATTR_*`).
    pub permission: u8,
    /// Number of times this save has been copied.
    pub copy_times: u8,
    /// Starting block index (typically [`NUM_SYSTEM_BLOCKS`] = `5`).
    pub start_block: u16,
    /// Save payload length in 8192-byte blocks.
    pub block_count: u16,
    /// Reserved bytes at offset `0x3A..0x3C` (preserved across decode/encode).
    pub pad1: [u8; 2],
    /// Byte offset of the 64-byte comment block inside payload, or `u32::MAX` if unused.
    pub comment_addr: u32,
}

impl CardDir {
    /// Creates a new directory entry with Dolphin `CARDCreate` defaults.
    pub fn new(
        game_code: [u8; 4],
        company: [u8; 2],
        file_name: &[u8],
        block_count: u16,
        timestamp: u32,
    ) -> CardResult<Self> {
        let mut dir = Self {
            game_code,
            company,
            pad0: 0,
            banner_format: 0,
            file_name: [0u8; FILENAME_MAX],
            time: timestamp,
            icon_addr: u32::MAX,
            icon_format: 0,
            icon_speed: CARD_STAT_SPEED_FAST,
            permission: CARD_ATTR_PUBLIC,
            copy_times: 0,
            start_block: NUM_SYSTEM_BLOCKS,
            block_count,
            pad1: [0u8; 2],
            comment_addr: u32::MAX,
        };
        dir.set_file_name(file_name)?;
        Ok(dir)
    }

    /// Decodes a 64-byte big-endian `.gci` / `CARDDir` header.
    #[must_use]
    pub fn decode(raw: &[u8; GCI_HEADER_SIZE]) -> Self {
        let mut game_code = [0u8; 4];
        game_code.copy_from_slice(&raw[0x00..0x04]);
        let mut company = [0u8; 2];
        company.copy_from_slice(&raw[0x04..0x06]);
        let mut file_name = [0u8; FILENAME_MAX];
        file_name.copy_from_slice(&raw[0x08..0x28]);

        Self {
            game_code,
            company,
            pad0: raw[0x06],
            banner_format: raw[0x07],
            file_name,
            time: u32::from_be_bytes([raw[0x28], raw[0x29], raw[0x2A], raw[0x2B]]),
            icon_addr: u32::from_be_bytes([raw[0x2C], raw[0x2D], raw[0x2E], raw[0x2F]]),
            icon_format: u16::from_be_bytes([raw[0x30], raw[0x31]]),
            icon_speed: u16::from_be_bytes([raw[0x32], raw[0x33]]),
            permission: raw[0x34],
            copy_times: raw[0x35],
            start_block: u16::from_be_bytes([raw[0x36], raw[0x37]]),
            block_count: u16::from_be_bytes([raw[0x38], raw[0x39]]),
            pad1: [raw[0x3A], raw[0x3B]],
            comment_addr: u32::from_be_bytes([raw[0x3C], raw[0x3D], raw[0x3E], raw[0x3F]]),
        }
    }

    /// Encodes this directory entry into a 64-byte big-endian `.gci` / `CARDDir` header.
    #[must_use]
    pub fn encode(&self) -> [u8; GCI_HEADER_SIZE] {
        let mut raw = [0u8; GCI_HEADER_SIZE];
        raw[0x00..0x04].copy_from_slice(&self.game_code);
        raw[0x04..0x06].copy_from_slice(&self.company);
        raw[0x06] = self.pad0;
        raw[0x07] = self.banner_format;
        raw[0x08..0x28].copy_from_slice(&self.file_name);
        raw[0x28..0x2C].copy_from_slice(&self.time.to_be_bytes());
        raw[0x2C..0x30].copy_from_slice(&self.icon_addr.to_be_bytes());
        raw[0x30..0x32].copy_from_slice(&self.icon_format.to_be_bytes());
        raw[0x32..0x34].copy_from_slice(&self.icon_speed.to_be_bytes());
        raw[0x34] = self.permission;
        raw[0x35] = self.copy_times;
        raw[0x36..0x38].copy_from_slice(&self.start_block.to_be_bytes());
        raw[0x38..0x3A].copy_from_slice(&self.block_count.to_be_bytes());
        raw[0x3A..0x3C].copy_from_slice(&self.pad1);
        raw[0x3C..0x40].copy_from_slice(&self.comment_addr.to_be_bytes());
        raw
    }

    /// Returns the save filename bytes up to the first NUL terminator (at most 32 bytes).
    #[must_use]
    pub fn file_name_bytes(&self) -> &[u8] {
        let len = self.file_name.iter().position(|&b| b == 0).unwrap_or(FILENAME_MAX);
        &self.file_name[..len]
    }

    /// Returns the save filename decoded as lossy UTF-8.
    #[must_use]
    pub fn file_name_lossy(&self) -> String {
        String::from_utf8_lossy(self.file_name_bytes()).into_owned()
    }

    /// Sets the NUL-padded save filename (must be `1..=32` bytes without embedded NULs).
    pub fn set_file_name(&mut self, name: &[u8]) -> CardResult<()> {
        if name.len() > FILENAME_MAX {
            return Err(CardError::NameTooLong);
        }
        if name.is_empty() || name.contains(&0) {
            return Err(CardError::FatalError);
        }
        self.file_name = [0u8; FILENAME_MAX];
        self.file_name[..name.len()].copy_from_slice(name);
        Ok(())
    }

    /// Returns the save payload size in bytes (`block_count * 8192`).
    #[must_use]
    pub const fn data_len(&self) -> usize {
        (self.block_count as usize) * SECTOR_SIZE
    }

    /// Returns the total `.gci` file size in bytes (`64 + block_count * 8192`).
    #[must_use]
    pub const fn gci_file_len(&self) -> usize {
        GCI_HEADER_SIZE + self.data_len()
    }

    /// Returns the Dolphin-canonical `.gci` filename on disk (`<company>-<game>-<name>.gci`).
    pub fn disk_filename(&self) -> CardResult<String> {
        format_gci_filename(&self.game_code, &self.company, self.file_name_bytes())
    }

    /// Computes a [`CardStat`] snapshot (including all banner/icon/comment offsets)
    /// from this directory entry.
    #[must_use]
    pub fn stat(&self) -> CardStat {
        let mut st = CardStat {
            file_name: self.file_name,
            length: u32::from(self.block_count) * (SECTOR_SIZE as u32),
            time: self.time,
            game_code: self.game_code,
            company: self.company,
            banner_format: self.banner_format,
            icon_addr: self.icon_addr,
            icon_format: self.icon_format,
            icon_speed: self.icon_speed,
            comment_addr: self.comment_addr,
            offset_banner: u32::MAX,
            offset_banner_tlut: u32::MAX,
            offset_icon: [u32::MAX; ICON_MAX],
            offset_icon_tlut: u32::MAX,
            offset_data: 0,
        };
        st.recompute_offsets();
        st
    }
}

/// Computed status metadata for a save file (`CARDStat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardStat {
    /// NUL-padded save filename (up to 32 bytes).
    pub file_name: [u8; FILENAME_MAX],
    /// Payload size in bytes (`block_count * 8192`).
    pub length: u32,
    /// Last modification timestamp in seconds since `2000-01-01 00:00:00`.
    pub time: u32,
    /// 4-byte ASCII game ID.
    pub game_code: [u8; 4],
    /// 2-byte ASCII maker/company code.
    pub company: [u8; 2],
    /// Banner pixel format (`bits 0..2`) and icon animation mode (`bit 2`).
    pub banner_format: u8,
    /// Byte offset of banner/icon data inside payload, or `u32::MAX` if unused.
    pub icon_addr: u32,
    /// Packed 2-bit-per-frame icon pixel formats for 8 icon slots.
    pub icon_format: u16,
    /// Packed 2-bit-per-frame icon animation speeds for 8 icon slots.
    pub icon_speed: u16,
    /// Byte offset of the 64-byte comment block inside payload, or `u32::MAX` if unused.
    pub comment_addr: u32,
    /// Computed byte offset of banner pixel data, or `u32::MAX` if no banner/icon block.
    pub offset_banner: u32,
    /// Computed byte offset of banner TLUT (palette), or `u32::MAX` if no banner/icon block.
    pub offset_banner_tlut: u32,
    /// Computed byte offset of each of the 8 icon frames, or `u32::MAX` if unused.
    pub offset_icon: [u32; ICON_MAX],
    /// Computed byte offset of shared C8 icon TLUT, or `u32::MAX` if no C8 icon is present.
    pub offset_icon_tlut: u32,
    /// Computed byte offset where game save data starts after header metadata.
    pub offset_data: u32,
}

impl CardStat {
    /// Returns the save filename bytes up to the first NUL terminator.
    #[must_use]
    pub fn file_name_bytes(&self) -> &[u8] {
        let len = self.file_name.iter().position(|&b| b == 0).unwrap_or(FILENAME_MAX);
        &self.file_name[..len]
    }

    /// Returns the save filename decoded as lossy UTF-8.
    #[must_use]
    pub fn file_name_lossy(&self) -> String {
        String::from_utf8_lossy(self.file_name_bytes()).into_owned()
    }

    /// Returns the banner pixel format (`CARD_STAT_BANNER_*`).
    #[must_use]
    pub const fn banner_format_kind(&self) -> u8 {
        self.banner_format & CARD_STAT_BANNER_MASK
    }

    /// Sets the banner pixel format (`CARD_STAT_BANNER_*`).
    pub fn set_banner_format_kind(&mut self, fmt: u8) {
        self.banner_format = (self.banner_format & !CARD_STAT_BANNER_MASK) | (fmt & CARD_STAT_BANNER_MASK);
    }

    /// Returns the icon animation mode (`CARD_STAT_ANIM_LOOP` or `CARD_STAT_ANIM_BOUNCE`).
    #[must_use]
    pub const fn icon_anim(&self) -> u8 {
        self.banner_format & CARD_STAT_ANIM_MASK
    }

    /// Sets the icon animation mode (`CARD_STAT_ANIM_LOOP` or `CARD_STAT_ANIM_BOUNCE`).
    pub fn set_icon_anim(&mut self, anim: u8) {
        self.banner_format = (self.banner_format & !CARD_STAT_ANIM_MASK) | (anim & CARD_STAT_ANIM_MASK);
    }

    /// Returns the pixel format (`CARD_STAT_ICON_*`) for icon frame `index` (`0..8`).
    #[must_use]
    pub const fn icon_format_at(&self, index: usize) -> u16 {
        if index >= ICON_MAX {
            return CARD_STAT_ICON_NONE;
        }
        (self.icon_format >> (2 * index)) & CARD_STAT_ICON_MASK
    }

    /// Sets the pixel format (`CARD_STAT_ICON_*`) for icon frame `index` (`0..8`).
    pub fn set_icon_format_at(&mut self, index: usize, fmt: u16) {
        if index < ICON_MAX {
            let shift = 2 * index;
            self.icon_format =
                (self.icon_format & !(CARD_STAT_ICON_MASK << shift)) | ((fmt & CARD_STAT_ICON_MASK) << shift);
        }
    }

    /// Returns the frame speed (`CARD_STAT_SPEED_*`) for icon frame `index` (`0..8`).
    #[must_use]
    pub const fn icon_speed_at(&self, index: usize) -> u16 {
        if index >= ICON_MAX {
            return CARD_STAT_SPEED_END;
        }
        (self.icon_speed >> (2 * index)) & CARD_STAT_SPEED_MASK
    }

    /// Sets the frame speed (`CARD_STAT_SPEED_*`) for icon frame `index` (`0..8`).
    pub fn set_icon_speed_at(&mut self, index: usize, speed: u16) {
        if index < ICON_MAX {
            let shift = 2 * index;
            self.icon_speed =
                (self.icon_speed & !(CARD_STAT_SPEED_MASK << shift)) | ((speed & CARD_STAT_SPEED_MASK) << shift);
        }
    }

    /// Recomputes `offset_banner`, `offset_banner_tlut`, `offset_icon`,
    /// `offset_icon_tlut`, and `offset_data` from `icon_addr`, `banner_format`,
    /// `icon_format`, and `comment_addr`.
    ///
    /// Safely avoids `u32` wraparound: when `icon_addr == u32::MAX` and
    /// `comment_addr == u32::MAX` (or `comment_addr + 64` would overflow `u32`),
    /// `offset_data` is `0`.
    pub fn recompute_offsets(&mut self) {
        if self.icon_addr == u32::MAX {
            self.offset_banner = u32::MAX;
            self.offset_banner_tlut = u32::MAX;
            self.offset_icon = [u32::MAX; ICON_MAX];
            self.offset_icon_tlut = u32::MAX;
            self.offset_data = if self.comment_addr == u32::MAX {
                0
            } else {
                self.comment_addr.checked_add(COMMENT_SIZE).unwrap_or(0)
            };
            return;
        }

        let mut cur = self.icon_addr;
        self.offset_banner = cur;
        cur = cur.saturating_add(banner_byte_size(self.banner_format));
        self.offset_banner_tlut = cur;
        cur = cur.saturating_add(banner_tlut_byte_size(self.banner_format));

        let mut has_c8_palette = false;
        for i in 0..ICON_MAX {
            self.offset_icon[i] = cur;
            let fmt = self.icon_format_at(i);
            if fmt == CARD_STAT_ICON_C8 {
                has_c8_palette = true;
            }
            cur = cur.saturating_add(icon_byte_size(fmt));
        }

        if has_c8_palette {
            self.offset_icon_tlut = cur;
            cur = cur.saturating_add(TLUT_SIZE);
        } else {
            self.offset_icon_tlut = u32::MAX;
        }
        self.offset_data = cur;
    }
}

/// Returns the banner pixel data size in bytes for a given `banner_format`.
#[must_use]
pub const fn banner_byte_size(banner_format: u8) -> u32 {
    match banner_format & CARD_STAT_BANNER_MASK {
        CARD_STAT_BANNER_C8 => BANNER_WIDTH * BANNER_HEIGHT,
        CARD_STAT_BANNER_RGB5A3 => BANNER_WIDTH * BANNER_HEIGHT * 2,
        _ => 0,
    }
}

/// Returns the banner TLUT (palette) size in bytes for a given `banner_format`.
#[must_use]
pub const fn banner_tlut_byte_size(banner_format: u8) -> u32 {
    if (banner_format & CARD_STAT_BANNER_MASK) == CARD_STAT_BANNER_C8 {
        TLUT_SIZE
    } else {
        0
    }
}

/// Returns a single icon frame's pixel data size in bytes for a 2-bit icon format.
#[must_use]
pub const fn icon_byte_size(icon_format: u16) -> u32 {
    match icon_format & CARD_STAT_ICON_MASK {
        CARD_STAT_ICON_C8 => ICON_WIDTH * ICON_HEIGHT,
        CARD_STAT_ICON_RGB5A3 => ICON_WIDTH * ICON_HEIGHT * 2,
        _ => 0,
    }
}

/// Complete in-memory `.gci` save file (64-byte header + block-aligned payload).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GciFile {
    /// Decoded 64-byte `CARDDir` header.
    pub dir: CardDir,
    /// Save payload (`dir.block_count * 8192` bytes).
    pub data: Vec<u8>,
}

impl GciFile {
    /// Decodes a complete `.gci` byte slice, validating header and exact payload length.
    pub fn decode(bytes: &[u8]) -> CardResult<Self> {
        if bytes.len() < GCI_HEADER_SIZE {
            return Err(CardError::broken("GCI file shorter than 64-byte header"));
        }
        let raw_hdr: &[u8; GCI_HEADER_SIZE] = bytes[..GCI_HEADER_SIZE]
            .try_into()
            .map_err(|_| CardError::broken("GCI header slice error"))?;
        let dir = CardDir::decode(raw_hdr);
        if dir.block_count == 0 {
            return Err(CardError::broken("GCI header has zero block count"));
        }
        let expected = dir.gci_file_len();
        if bytes.len() != expected {
            return Err(CardError::broken(format!(
                "GCI file size {} does not match header block count ({expected} bytes)",
                bytes.len()
            )));
        }
        // Ensure filename metadata is valid for GCI folder storage.
        let _ = dir.disk_filename()?;
        Ok(Self {
            dir,
            data: bytes[GCI_HEADER_SIZE..].to_vec(),
        })
    }

    /// Encodes this `.gci` file (64-byte big-endian header + payload) into bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(GCI_HEADER_SIZE + self.data.len());
        out.extend_from_slice(&self.dir.encode());
        out.extend_from_slice(&self.data);
        out
    }

    /// Returns the 64-byte comment slice inside `data` if `comment_addr` is valid and in bounds.
    #[must_use]
    pub fn comment(&self) -> Option<&[u8]> {
        if self.dir.comment_addr == u32::MAX {
            return None;
        }
        let start = self.dir.comment_addr as usize;
        let end = start.checked_add(COMMENT_SIZE as usize)?;
        self.data.get(start..end)
    }

    /// Returns the banner pixel data slice if a banner is configured and in bounds.
    #[must_use]
    pub fn banner_data(&self) -> Option<&[u8]> {
        let st = self.dir.stat();
        let len = banner_byte_size(st.banner_format) as usize;
        if st.offset_banner == u32::MAX || len == 0 {
            return None;
        }
        let start = st.offset_banner as usize;
        let end = start.checked_add(len)?;
        self.data.get(start..end)
    }

    /// Returns the pixel data slice for icon frame `index` (`0..8`) if configured and in bounds.
    #[must_use]
    pub fn icon_data(&self, index: usize) -> Option<&[u8]> {
        if index >= ICON_MAX {
            return None;
        }
        let st = self.dir.stat();
        let offset = st.offset_icon[index];
        let len = icon_byte_size(st.icon_format_at(index)) as usize;
        if offset == u32::MAX || len == 0 {
            return None;
        }
        let start = offset as usize;
        let end = start.checked_add(len)?;
        self.data.get(start..end)
    }
}

fn sanitize_gci_bytes(input: &[u8]) -> String {
    let mut sanitized = Vec::with_capacity(input.len());
    for &b in input {
        if b < 32 || b == 0x7F || matches!(b, b'<' | b'>' | b':' | b'"' | b'/' | b'\\' | b'|' | b'?' | b'*') {
            sanitized.push(b'_');
        } else {
            sanitized.push(b);
        }
    }
    match String::from_utf8(sanitized) {
        Ok(s) => s,
        Err(err) => {
            // Fall back cleanly for non-UTF-8 (e.g. Shift-JIS) filenames by
            // replacing invalid bytes with `_` so the host filename is always
            // valid UTF-8 and deterministic across platforms.
            let bytes = err.into_bytes();
            let mut out = String::with_capacity(bytes.len());
            let mut remaining = bytes.as_slice();
            while !remaining.is_empty() {
                match std::str::from_utf8(remaining) {
                    Ok(valid) => {
                        out.push_str(valid);
                        break;
                    }
                    Err(e) => {
                        let (valid, rest) = remaining.split_at(e.valid_up_to());
                        if let Ok(s) = std::str::from_utf8(valid) {
                            out.push_str(s);
                        }
                        let bad_len = e.error_len().unwrap_or(1);
                        for _ in 0..bad_len {
                            out.push('_');
                        }
                        remaining = &rest[bad_len..];
                    }
                }
            }
            out
        }
    }
}

/// Formats and sanitizes a Dolphin-compatible GCI-folder filename:
/// `<company[2]>-<game_code[4]>-<filename>.gci`.
///
/// Replaces control characters (`< 0x20`, `0x7F`) and Windows/POSIX forbidden
/// characters (`<>:"/\|?*`) with `'_'`.
pub fn format_gci_filename(game_code: &[u8; 4], company: &[u8; 2], file_name: &[u8]) -> CardResult<String> {
    if file_name.len() > FILENAME_MAX {
        return Err(CardError::NameTooLong);
    }
    if file_name.is_empty() || game_code.contains(&0) || company.contains(&0) || file_name.contains(&0) {
        return Err(CardError::FatalError);
    }

    let mut raw = Vec::with_capacity(2 + 1 + 4 + 1 + file_name.len());
    raw.extend_from_slice(company);
    raw.push(b'-');
    raw.extend_from_slice(game_code);
    raw.push(b'-');
    raw.extend_from_slice(file_name);

    let mut out = sanitize_gci_bytes(&raw);
    out.push_str(".gci");
    Ok(out)
}
