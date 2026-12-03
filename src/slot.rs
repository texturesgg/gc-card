//! Pure-Rust, zero-global-state GCI-folder memory card slot (`CardSlot` / `MemoryCard`).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::error::{CardError, CardResult};
use crate::fs_util::write_file_atomic;
use crate::gci::{
    BLOCKS_PER_MBIT, COMMENT_SIZE, CardDir, CardStat, DEFAULT_MEM_SIZE_MBIT, Encoding, FILENAME_MAX, GCI_HEADER_SIZE,
    GciFile, MAX_FILES, NUM_SYSTEM_BLOCKS, Region, SECTOR_SIZE, format_gci_filename,
};

/// Free capacity report returned by [`CardSlot::free_blocks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreeBlocks {
    /// Available payload bytes across unused blocks.
    pub free_bytes: i32,
    /// Available directory entry slots (out of [`MAX_FILES`] = 127).
    pub free_files: i32,
}

/// Handle to an opened or newly created save file on a [`CardSlot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileHandle {
    /// Directory slot index (`0..127`).
    pub file_no: i32,
    /// Initial byte offset (`0`).
    pub offset: i32,
    /// Total save payload length in bytes (`block_count * 8192`).
    pub length: i32,
    /// Starting block index from the directory header.
    pub start_block: u16,
}

/// Summary of an active save file in a GCI folder (across all games).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSummary {
    /// Directory slot index (`0..127`).
    pub file_no: i32,
    /// Decoded 64-byte `CARDDir` header.
    pub dir: CardDir,
    /// Canonical `.gci` filename on disk.
    pub disk_name: String,
    /// Full `.gci` file size on disk (`64 + block_count * 8192`).
    pub file_size: usize,
    /// Whether this entry is currently open via `open`/`fast_open`/`create`.
    pub opened: bool,
}

impl FileSummary {
    /// Computes the [`CardStat`] layout for this entry.
    #[must_use]
    pub fn stat(&self) -> CardStat {
        self.dir.stat()
    }
}

#[derive(Debug, Clone)]
struct SlotEntry {
    dir: CardDir,
    file_size: usize,
    disk_name: String,
    deleted: bool,
    opened: bool,
}

/// A Dolphin-compatible GCI-folder GameCube memory card slot with zero global state.
///
/// Can be used directly by save editors, mod managers, or game hosts via the
/// pure-Rust API (or as [`MemoryCard`]).
#[derive(Debug, Clone)]
pub struct CardSlot {
    folder_path: PathBuf,
    game_code: [u8; 4],
    company: [u8; 2],
    encoding: Encoding,
    mem_size_mbit: u16,
    mounted: bool,
    status: CardResult<()>,
    xferred: i32,
    read_only: bool,
    entries: Vec<SlotEntry>,
}

/// Ergonomic alias for [`CardSlot`] when opening a GCI folder directly as a
/// standalone memory card in save editors or tooling.
pub type MemoryCard = CardSlot;

impl CardSlot {
    /// Constructs a new unmounted [`CardSlot`] bound to `folder_path`, `game_code`,
    /// and `company`. Call [`CardSlot::mount`] to scan the directory.
    #[must_use]
    pub fn new(folder_path: impl Into<PathBuf>, game_code: [u8; 4], company: [u8; 2]) -> Self {
        let encoding = Region::from_game_code(&game_code).default_encoding();
        Self {
            folder_path: folder_path.into(),
            game_code,
            company,
            encoding,
            mem_size_mbit: DEFAULT_MEM_SIZE_MBIT,
            mounted: false,
            status: Err(CardError::NoCard),
            xferred: 0,
            read_only: false,
            entries: Vec::new(),
        }
    }

    /// Opens and mounts an existing GCI folder directly (useful for save editors
    /// inspecting saves across any game ID).
    pub fn open_folder(folder_path: impl Into<PathBuf>) -> CardResult<Self> {
        let mut slot = Self::new(folder_path, *b"0000", *b"00");
        slot.mount()?;
        Ok(slot)
    }

    /// Opens an existing GCI folder (creating it recursively if absent) and mounts it.
    pub fn open_or_create_folder(
        folder_path: impl Into<PathBuf>,
        game_code: [u8; 4],
        company: [u8; 2],
    ) -> CardResult<Self> {
        let path = folder_path.into();
        fs::create_dir_all(&path)
            .map_err(|e| CardError::io(format!("failed creating card folder {}: {e}", path.display())))?;
        let mut slot = Self::new(path, game_code, company);
        slot.mount()?;
        Ok(slot)
    }

    /// Returns the filesystem path of this GCI folder.
    #[must_use]
    pub fn folder_path(&self) -> &Path {
        &self.folder_path
    }

    /// Returns the active 4-byte game code filter used by `open`, `create`, `delete`, and `rename`.
    #[must_use]
    pub const fn game_code(&self) -> [u8; 4] {
        self.game_code
    }

    /// Returns the active 2-byte maker/company code filter.
    #[must_use]
    pub const fn company(&self) -> [u8; 2] {
        self.company
    }

    /// Updates the active game code and maker/company code filter.
    pub fn set_game_and_company(&mut self, game_code: [u8; 4], company: [u8; 2]) {
        self.game_code = game_code;
        self.company = company;
        self.encoding = Region::from_game_code(&game_code).default_encoding();
    }

    /// Enables or disables read-only mode (returns [`CardError::NoPerm`] on all mutating calls).
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Returns `true` if read-only mode is active.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Returns `true` if the slot is currently mounted and ready.
    #[must_use]
    pub const fn is_mounted(&self) -> bool {
        self.mounted && self.status.is_ok()
    }

    /// Returns the card capacity in megabits (default `128` = 16 MB).
    #[must_use]
    pub const fn mem_size_mbit(&self) -> u16 {
        self.mem_size_mbit
    }

    /// Returns the card sector size in bytes (`8192`).
    #[must_use]
    pub const fn sector_size(&self) -> u32 {
        SECTOR_SIZE as u32
    }

    /// Returns the card text encoding ([`Encoding::Ansi`] or [`Encoding::Sjis`]).
    #[must_use]
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Returns the virtual card serial number (`0` for GCI-folder cards).
    #[must_use]
    pub const fn serial_no(&self) -> u64 {
        0
    }

    /// Returns the byte count transferred by the most recent successful read or write.
    #[must_use]
    pub const fn xferred_bytes(&self) -> i32 {
        self.xferred
    }

    /// Returns the total usable payload blocks for this card (`2043` for a 128 Mbit card).
    #[must_use]
    pub const fn total_usable_blocks(&self) -> u32 {
        (self.mem_size_mbit as u32) * BLOCKS_PER_MBIT - (NUM_SYSTEM_BLOCKS as u32)
    }

    /// Probes whether the GCI folder exists on disk (`CARDProbe`).
    #[must_use]
    pub fn probe(&self) -> bool {
        self.folder_path.is_dir()
    }

    /// Probes the card folder and returns `(mem_size_mbit, sector_size)` (`CARDProbeEx`).
    pub fn probe_ex(&self) -> CardResult<(i32, i32)> {
        if !self.probe() {
            return Err(CardError::NoCard);
        }
        Ok((i32::from(self.mem_size_mbit), SECTOR_SIZE as i32))
    }

    /// Returns the slot's current mounted status (`CARDCheck` / `CARDGetResultCode`).
    pub fn check(&self) -> CardResult<()> {
        self.status.clone()
    }

    /// Mounts (or remounts) the GCI folder, clearing cached state and scanning all
    /// valid `.gci` files in deterministic filename order.
    pub fn mount(&mut self) -> CardResult<()> {
        self.entries.clear();
        self.mounted = false;

        if !self.folder_path.is_dir() {
            self.status = Err(CardError::NoCard);
            return Err(CardError::NoCard);
        }

        let read_dir = match fs::read_dir(&self.folder_path) {
            Ok(rd) => rd,
            Err(err) => {
                let e = CardError::io(format!("failed reading {}: {err}", self.folder_path.display()));
                self.status = Err(e.clone());
                return Err(e);
            }
        };

        let mut scanned = Vec::new();
        for dir_entry in read_dir {
            let Ok(entry) = dir_entry else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let Ok(fname) = entry.file_name().into_string() else {
                continue;
            };
            if !is_candidate_gci_name(&fname) {
                continue;
            }

            let full_path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let file_len = meta.len();

            let Ok(mut file) = File::open(&full_path) else {
                continue;
            };
            let mut raw_hdr = [0u8; GCI_HEADER_SIZE];
            if file.read_exact(&mut raw_hdr).is_err() {
                continue;
            }
            let dir = CardDir::decode(&raw_hdr);
            let Ok(canonical) = dir.disk_filename() else {
                continue;
            };
            if canonical != fname {
                continue;
            }
            if dir.block_count == 0 || file_len != (dir.gci_file_len() as u64) {
                continue;
            }

            scanned.push(SlotEntry {
                dir,
                file_size: file_len as usize,
                disk_name: fname,
                deleted: false,
                opened: false,
            });
        }

        scanned.sort_by(|a, b| a.disk_name.cmp(&b.disk_name));

        if scanned.len() > MAX_FILES {
            let err = CardError::broken(format!(
                "GCI folder contains {} saves (maximum is {MAX_FILES})",
                scanned.len()
            ));
            self.status = Err(err.clone());
            return Err(err);
        }

        self.entries = scanned;
        self.mounted = true;
        self.status = Ok(());
        Ok(())
    }

    /// Unmounts the card slot, clearing all cached directory entries so a
    /// subsequent [`CardSlot::mount`] rescans the directory from disk cleanly.
    pub fn unmount(&mut self) {
        self.entries.clear();
        self.mounted = false;
        self.status = Err(CardError::NoCard);
    }

    /// Formats the card slot: ensures the directory exists, safely removes all
    /// regular `.gci` files in the card directory (leaving subdirectories and
    /// unrelated files untouched), and remounts the now-empty card.
    pub fn format(&mut self) -> CardResult<()> {
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        if self.folder_path.as_os_str().is_empty() {
            return Err(CardError::io("card folder path is empty"));
        }
        fs::create_dir_all(&self.folder_path)
            .map_err(|e| CardError::io(format!("failed creating {}: {e}", self.folder_path.display())))?;

        let read_dir = fs::read_dir(&self.folder_path)
            .map_err(|e| CardError::io(format!("failed listing {}: {e}", self.folder_path.display())))?;

        for entry_res in read_dir {
            let entry = entry_res
                .map_err(|e| CardError::io(format!("failed reading entry in {}: {e}", self.folder_path.display())))?;
            let file_type = entry
                .file_type()
                .map_err(|e| CardError::io(format!("failed reading file type for {}: {e}", entry.path().display())))?;
            if !file_type.is_file() {
                continue;
            }
            let is_gci = entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gci"));
            if is_gci {
                fs::remove_file(entry.path())
                    .map_err(|e| CardError::io(format!("failed removing {}: {e}", entry.path().display())))?;
            }
        }

        self.xferred = 0;
        self.mount()
    }

    /// Computes remaining free bytes and directory slots (`CARDFreeBlocks`).
    pub fn free_blocks(&self) -> CardResult<FreeBlocks> {
        self.ensure_ready()?;
        let mut free_bytes = (self.total_usable_blocks() as i64) * (SECTOR_SIZE as i64);
        let mut free_files = MAX_FILES as i32;
        for entry in &self.entries {
            if !entry.deleted {
                free_bytes -= i64::from(entry.dir.block_count) * (SECTOR_SIZE as i64);
                free_files -= 1;
            }
        }
        Ok(FreeBlocks {
            free_bytes: free_bytes.max(0).min(i64::from(i32::MAX)) as i32,
            free_files: free_files.max(0),
        })
    }

    /// Lists all active (non-deleted) save files in the folder across all games.
    pub fn list_files(&self) -> CardResult<Vec<FileSummary>> {
        self.ensure_ready()?;
        let mut out = Vec::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            if !entry.deleted {
                out.push(FileSummary {
                    file_no: idx as i32,
                    dir: entry.dir,
                    disk_name: entry.disk_name.clone(),
                    file_size: entry.file_size,
                    opened: entry.opened,
                });
            }
        }
        Ok(out)
    }

    /// Reads an entire save file (header + payload) by `file_no` without requiring
    /// an open handle (convenience API for save editors).
    pub fn read_gci(&self, file_no: i32) -> CardResult<GciFile> {
        self.ensure_ready()?;
        let entry = self.get_entry(file_no).ok_or(CardError::NoFile)?;
        let full = self.folder_path.join(&entry.disk_name);
        let bytes = fs::read(&full).map_err(|e| CardError::io(format!("failed reading {}: {e}", full.display())))?;
        GciFile::decode(&bytes)
    }

    /// Reads the 64-byte save comment block for `file_no` if `comment_addr` is set
    /// and in bounds (convenience API for save editors).
    pub fn read_comment(&self, file_no: i32) -> CardResult<Option<[u8; COMMENT_SIZE as usize]>> {
        self.ensure_ready()?;
        let entry = self.get_entry(file_no).ok_or(CardError::NoFile)?;
        if entry.dir.comment_addr == u32::MAX {
            return Ok(None);
        }
        let start = entry.dir.comment_addr as usize;
        let data_size = entry.file_size.saturating_sub(GCI_HEADER_SIZE);
        if start > data_size || (COMMENT_SIZE as usize) > data_size - start {
            return Ok(None);
        }
        let full = self.folder_path.join(&entry.disk_name);
        let mut file =
            File::open(&full).map_err(|e| CardError::io(format!("failed opening {}: {e}", full.display())))?;
        file.seek(SeekFrom::Start((GCI_HEADER_SIZE + start) as u64))
            .map_err(|e| CardError::io(format!("failed seeking {}: {e}", full.display())))?;
        let mut comment = [0u8; COMMENT_SIZE as usize];
        file.read_exact(&mut comment)
            .map_err(|e| CardError::io(format!("failed reading comment from {}: {e}", full.display())))?;
        Ok(Some(comment))
    }

    /// Imports an arbitrary [`GciFile`] atomically into the folder and registers it
    /// in the directory, returning its assigned `file_no`.
    pub fn import_gci(&mut self, gci: &GciFile) -> CardResult<i32> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        if gci.dir.block_count == 0 || gci.data.len() != gci.dir.data_len() {
            return Err(CardError::FatalError);
        }
        let disk_name = gci.dir.disk_filename()?;
        let free = self.free_blocks()?;
        if free.free_files <= 0 {
            return Err(CardError::NoEnt);
        }
        if gci.data.len() > (free.free_bytes as usize) {
            return Err(CardError::InsSpace);
        }

        // Reject duplicate game/company/name or duplicate disk filename.
        let exists_in_dir = self.entries.iter().any(|e| {
            !e.deleted
                && ((e.dir.game_code == gci.dir.game_code
                    && e.dir.company == gci.dir.company
                    && e.dir.file_name_bytes() == gci.dir.file_name_bytes())
                    || e.disk_name == disk_name)
        });
        let full = self.folder_path.join(&disk_name);
        if exists_in_dir || full.exists() {
            return Err(CardError::Exist);
        }

        let encoded = gci.encode();
        write_file_atomic(&full, &encoded)?;

        let idx = self.insert_entry(SlotEntry {
            dir: gci.dir,
            file_size: encoded.len(),
            disk_name,
            deleted: false,
            opened: false,
        });
        Ok(idx as i32)
    }

    /// Creates a new zero-filled save file (`CARDCreate`) and opens it.
    pub fn create(&mut self, file_name: &str, size: u32, timestamp: u32) -> CardResult<FileHandle> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let name_bytes = file_name.as_bytes();
        if name_bytes.len() > FILENAME_MAX {
            return Err(CardError::NameTooLong);
        }
        if name_bytes.is_empty() || size == 0 || !size.is_multiple_of(SECTOR_SIZE as u32) {
            return Err(CardError::FatalError);
        }
        if self.find_file(name_bytes).is_some() {
            return Err(CardError::Exist);
        }

        let free = self.free_blocks()?;
        if free.free_files <= 0 {
            return Err(CardError::NoEnt);
        }
        if size > (free.free_bytes as u32) {
            return Err(CardError::InsSpace);
        }
        let block_count = u16::try_from(size / (SECTOR_SIZE as u32)).map_err(|_| CardError::InsSpace)?;

        let disk_name = format_gci_filename(&self.game_code, &self.company, name_bytes)?;
        let full = self.folder_path.join(&disk_name);
        if full.exists() {
            return Err(CardError::Exist);
        }

        let dir = CardDir::new(self.game_code, self.company, name_bytes, block_count, timestamp)?;
        let total = dir.gci_file_len();
        let mut buf = vec![0u8; total];
        buf[..GCI_HEADER_SIZE].copy_from_slice(&dir.encode());
        write_file_atomic(&full, &buf)?;

        let idx = self.insert_entry(SlotEntry {
            dir,
            file_size: total,
            disk_name,
            deleted: false,
            opened: true,
        });

        Ok(FileHandle {
            file_no: idx as i32,
            offset: 0,
            length: size as i32,
            start_block: dir.start_block,
        })
    }

    /// Opens an existing save file by directory slot index (`CARDFastOpen`).
    pub fn fast_open(&mut self, file_no: i32) -> CardResult<FileHandle> {
        self.ensure_ready()?;
        let entry = self.get_entry_mut(file_no).ok_or(CardError::NoFile)?;
        entry.opened = true;
        Ok(FileHandle {
            file_no,
            offset: 0,
            length: entry.dir.data_len() as i32,
            start_block: entry.dir.start_block,
        })
    }

    /// Opens an existing save file matching the slot's `(game_code, company)` and `file_name` (`CARDOpen`).
    pub fn open(&mut self, file_name: &str) -> CardResult<FileHandle> {
        self.ensure_ready()?;
        let idx = self.find_file(file_name.as_bytes()).ok_or(CardError::NoFile)?;
        self.fast_open(idx as i32)
    }

    /// Closes an open save file handle (`CARDClose`).
    pub fn close(&mut self, file_no: i32) -> CardResult<()> {
        self.ensure_ready()?;
        let entry = self.get_entry_mut(file_no).ok_or(CardError::NoFile)?;
        if !entry.opened {
            return Err(CardError::NoFile);
        }
        entry.opened = false;
        Ok(())
    }

    /// Reads payload bytes from an open save file at `offset` into `buf` (`CARDRead`).
    pub fn read(&mut self, file_no: i32, offset: usize, buf: &mut [u8]) -> CardResult<usize> {
        self.ensure_ready()?;
        let (disk_name, file_size) = {
            let entry = self.get_entry(file_no).ok_or(CardError::NoCard)?;
            if !entry.opened {
                return Err(CardError::NoCard);
            }
            (entry.disk_name.clone(), entry.file_size)
        };
        let data_size = file_size.saturating_sub(GCI_HEADER_SIZE);
        if offset > data_size || buf.len() > data_size - offset {
            return Err(CardError::Limit);
        }
        if buf.is_empty() {
            self.xferred = 0;
            return Ok(0);
        }

        let full = self.folder_path.join(&disk_name);
        let mut file = File::open(&full).map_err(|_| CardError::NoFile)?;
        file.seek(SeekFrom::Start((GCI_HEADER_SIZE + offset) as u64))
            .map_err(|e| CardError::io(format!("failed seeking {}: {e}", full.display())))?;
        file.read_exact(buf)
            .map_err(|e| CardError::io(format!("failed reading {}: {e}", full.display())))?;

        self.xferred = i32::try_from(buf.len()).unwrap_or(i32::MAX);
        Ok(buf.len())
    }

    /// Writes payload bytes into an open save file at `offset` using atomic file replacement (`CARDWrite`).
    pub fn write(&mut self, file_no: i32, offset: usize, data: &[u8]) -> CardResult<usize> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let (disk_name, file_size, dir) = {
            let entry = self.get_entry(file_no).ok_or(CardError::NoCard)?;
            if !entry.opened {
                return Err(CardError::NoCard);
            }
            (entry.disk_name.clone(), entry.file_size, entry.dir)
        };
        let data_size = file_size.saturating_sub(GCI_HEADER_SIZE);
        if offset > data_size || data.len() > data_size - offset {
            return Err(CardError::Limit);
        }

        let full = self.folder_path.join(&disk_name);
        let mut image =
            fs::read(&full).map_err(|e| CardError::io(format!("failed reading {}: {e}", full.display())))?;
        if image.len() != file_size {
            return Err(CardError::io(format!(
                "unexpected file length for {} (expected {file_size}, found {})",
                full.display(),
                image.len()
            )));
        }

        let start = GCI_HEADER_SIZE + offset;
        let end = start + data.len();
        image[start..end].copy_from_slice(data);
        image[..GCI_HEADER_SIZE].copy_from_slice(&dir.encode());
        write_file_atomic(&full, &image)?;

        self.xferred = i32::try_from(data.len()).unwrap_or(i32::MAX);
        Ok(data.len())
    }

    /// Deletes a save file by directory slot index (`CARDFastDelete`).
    ///
    /// Moves the `.gci` into `<card>/_deleted/` as a safety backup, falling back
    /// to removing it directly if the move fails.
    pub fn fast_delete(&mut self, file_no: i32) -> CardResult<()> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let disk_name = {
            let entry = self.get_entry(file_no).ok_or(CardError::NoFile)?;
            entry.disk_name.clone()
        };

        let src = self.folder_path.join(&disk_name);
        let del_dir = self.folder_path.join("_deleted");
        let dst = del_dir.join(&disk_name);

        let moved = fs::create_dir_all(&del_dir)
            .and_then(|()| fs::rename(&src, &dst))
            .is_ok();
        if !moved {
            fs::remove_file(&src).map_err(|e| CardError::io(format!("failed deleting {}: {e}", src.display())))?;
        }

        if let Some(entry) = self.get_entry_mut(file_no) {
            entry.opened = false;
            entry.deleted = true;
        }
        Ok(())
    }

    /// Deletes a save file matching the slot's `(game_code, company)` and `file_name` (`CARDDelete`).
    pub fn delete(&mut self, file_name: &str) -> CardResult<()> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let idx = self.find_file(file_name.as_bytes()).ok_or(CardError::NoFile)?;
        self.fast_delete(idx as i32)
    }

    /// Renames a save file atomically (`CARDRename`), updating both the 64-byte GCI
    /// header and the on-disk `.gci` filename.
    pub fn rename(&mut self, old_name: &str, new_name: &str) -> CardResult<()> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let new_bytes = new_name.as_bytes();
        if new_bytes.len() > FILENAME_MAX {
            return Err(CardError::NameTooLong);
        }
        if new_bytes.is_empty() || new_bytes.contains(&0) {
            return Err(CardError::FatalError);
        }
        let idx = self.find_file(old_name.as_bytes()).ok_or(CardError::NoFile)?;
        if self.find_file(new_bytes).is_some() {
            return Err(CardError::Exist);
        }

        let new_disk = format_gci_filename(&self.game_code, &self.company, new_bytes)?;
        let (old_disk, file_size, mut next_dir) = {
            let entry = &self.entries[idx];
            (entry.disk_name.clone(), entry.file_size, entry.dir)
        };

        let src = self.folder_path.join(&old_disk);
        let dst = self.folder_path.join(&new_disk);
        if src != dst && dst.exists() {
            return Err(CardError::Exist);
        }

        let mut contents =
            fs::read(&src).map_err(|e| CardError::io(format!("failed reading {}: {e}", src.display())))?;
        if contents.len() != file_size {
            return Err(CardError::io(format!(
                "unexpected file size for {} (expected {file_size}, found {})",
                src.display(),
                contents.len()
            )));
        }

        next_dir.set_file_name(new_bytes)?;
        contents[..GCI_HEADER_SIZE].copy_from_slice(&next_dir.encode());
        write_file_atomic(&dst, &contents)?;
        if src != dst {
            let _ = fs::remove_file(&src);
        }

        let entry = &mut self.entries[idx];
        entry.dir = next_dir;
        entry.disk_name = new_disk;
        Ok(())
    }

    /// Reads the [`CardStat`] metadata and computed offsets for `file_no` (`CARDGetStatus`).
    pub fn get_status(&self, file_no: i32) -> CardResult<CardStat> {
        self.ensure_ready()?;
        let entry = self.get_entry(file_no).ok_or(CardError::NoFile)?;
        Ok(entry.dir.stat())
    }

    /// Updates banner, icon, and comment metadata in the GCI header on disk (`CARDSetStatus`).
    pub fn set_status(&mut self, file_no: i32, stat: &CardStat) -> CardResult<()> {
        self.ensure_ready()?;
        if self.read_only {
            return Err(CardError::NoPerm);
        }
        let (disk_name, file_size, mut next_dir) = {
            let entry = self.get_entry(file_no).ok_or(CardError::NoFile)?;
            (entry.disk_name.clone(), entry.file_size, entry.dir)
        };

        next_dir.banner_format = stat.banner_format;
        next_dir.icon_addr = stat.icon_addr;
        next_dir.icon_format = stat.icon_format;
        next_dir.icon_speed = stat.icon_speed;
        next_dir.comment_addr = stat.comment_addr;

        let full = self.folder_path.join(&disk_name);
        let mut image =
            fs::read(&full).map_err(|e| CardError::io(format!("failed reading {}: {e}", full.display())))?;
        if image.len() != file_size {
            return Err(CardError::io(format!(
                "unexpected file length for {} (expected {file_size}, found {})",
                full.display(),
                image.len()
            )));
        }
        image[..GCI_HEADER_SIZE].copy_from_slice(&next_dir.encode());
        write_file_atomic(&full, &image)?;

        if let Some(entry) = self.get_entry_mut(file_no) {
            entry.dir = next_dir;
        }
        Ok(())
    }

    fn ensure_ready(&self) -> CardResult<()> {
        self.status.clone()
    }

    fn get_entry(&self, file_no: i32) -> Option<&SlotEntry> {
        if self.status.is_err() || file_no < 0 {
            return None;
        }
        let entry = self.entries.get(file_no as usize)?;
        if entry.deleted { None } else { Some(entry) }
    }

    fn get_entry_mut(&mut self, file_no: i32) -> Option<&mut SlotEntry> {
        if self.status.is_err() || file_no < 0 {
            return None;
        }
        let entry = self.entries.get_mut(file_no as usize)?;
        if entry.deleted { None } else { Some(entry) }
    }

    fn find_file(&self, name: &[u8]) -> Option<usize> {
        if name.is_empty() || name.len() > FILENAME_MAX {
            return None;
        }
        self.entries.iter().position(|entry| {
            !entry.deleted
                && entry.dir.game_code == self.game_code
                && entry.dir.company == self.company
                && entry.dir.file_name_bytes() == name
        })
    }

    fn insert_entry(&mut self, entry: SlotEntry) -> usize {
        if let Some(pos) = self.entries.iter().position(|e| e.deleted) {
            self.entries[pos] = entry;
            pos
        } else {
            let pos = self.entries.len();
            self.entries.push(entry);
            pos
        }
    }
}

fn is_candidate_gci_name(fname: &str) -> bool {
    let bytes = fname.as_bytes();
    bytes.len() >= 13 && bytes.ends_with(b".gci") && bytes[2] == b'-' && bytes[7] == b'-'
}
