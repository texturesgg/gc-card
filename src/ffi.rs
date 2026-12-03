//! C99 / C++17 FFI implementation for `gc-card`.
//!
//! Enabled via the opt-in `c-api` feature. Pure C/C++ hosts link the prebuilt
//! `gc-card-c` (`bindings/c`) static/shared library; Rust-bundling hosts (like
//! a single-staticlib C/Rust game port) can enable `features = ["c-api"]` and
//! invoke [`crate::export_c_api!`] in their staticlib crate so all `CARD*` and
//! `gc_card_*` symbols are exported with zero boilerplate.
//!
//! All boolean flags use explicit `u8` / `i32` rather than C `bool` so hosts
//! compiled with `-Dbool=int` never hit ABI layout mismatches across
//! C99/C17/C23/C++17/MSVC.

use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::fs;
use std::mem::{align_of, offset_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::slice;
use std::sync::{LazyLock, Mutex};

use crate::error::{CARD_RESULT_FATAL_ERROR, CARD_RESULT_NOCARD, CARD_RESULT_NOPERM, CARD_RESULT_READY, CardResult};
use crate::gci::{
    CardStat, DEFAULT_MEM_SIZE_MBIT, FILENAME_MAX, ICON_MAX, NUM_CHANNELS, Region, SECTOR_SIZE, current_gcn_timestamp,
};
use crate::slot::CardSlot;

/// Canonical C99/C++17 header (`include/gc_card.h`) bundled in the crate
/// tarball so C/C++ and Rust-bundling hosts can emit or include it directly
/// without duplicating ABI declarations.
pub const C_HEADER: &str = include_str!("../include/gc_card.h");

/// Dolphin async completion callback (`CARDCallback`).
pub type CardCallback = Option<unsafe extern "C" fn(chan: i32, result: i32)>;
/// Host async wake hook (`GcCardAsyncPostFn`).
pub type GcCardAsyncPostFn = Option<unsafe extern "C" fn()>;
/// Host clock hook returning seconds since 2000-01-01 (`GcCardClockSecondsFn`).
pub type GcCardClockSecondsFn = Option<unsafe extern "C" fn() -> u32>;
/// Host rollback/read-only guard hook (`GcCardRollbackActiveFn`).
pub type GcCardRollbackActiveFn = Option<unsafe extern "C" fn() -> u8>;
/// Host guest-memory write touch hook (`GcCardMemoryTouchFn`).
pub type GcCardMemoryTouchFn = Option<unsafe extern "C" fn(addr: *mut c_void, len: usize)>;

/// Optional host hooks passed to [`configure`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct GcCardHooks {
    /// Optional UTF-8 base directory for `<region>/Card A|B`.
    pub base_dir: *const c_char,
    /// Optional 4-character game code (e.g. `"GALE"`).
    pub game_code: *const c_char,
    /// Optional 2-character maker/company code (e.g. `"01"`).
    pub company_code: *const c_char,
    /// Optional hook invoked whenever an async callback is queued.
    pub on_async_post: GcCardAsyncPostFn,
    /// Optional hook returning GameCube epoch seconds (`2000-01-01 00:00:00`).
    pub on_clock_get_time: GcCardClockSecondsFn,
    /// Optional hook returning non-zero when writes must be rejected (`CARD_RESULT_NOPERM`).
    pub on_rollback_active: GcCardRollbackActiveFn,
    /// Optional hook invoked before `CARDRead` writes into caller memory.
    pub on_memory_touch: GcCardMemoryTouchFn,
}

/// C-compatible `CARDFileInfo` matching `dolphin/card.h` 1:1.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CardFileInfo {
    /// Memory card channel (`0` = Slot A, `1` = Slot B).
    pub chan: i32,
    /// Directory slot index (`0..127`).
    pub file_no: i32,
    /// Current byte offset.
    pub offset: i32,
    /// File payload length in bytes.
    pub length: i32,
    /// Starting block index.
    pub i_block: u16,
}

/// C-compatible `CARDDir` matching `dolphin/card.h` 1:1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardDirC {
    /// 4-byte ASCII game ID.
    pub game_name: [u8; 4],
    /// 2-byte ASCII maker code.
    pub company: [u8; 2],
    /// Reserved byte at `0x06`.
    pub padding0: u8,
    /// Banner format and icon animation flags.
    pub banner_format: u8,
    /// NUL-padded filename.
    pub file_name: [u8; FILENAME_MAX],
    /// Last modification timestamp.
    pub time: u32,
    /// Banner/icon payload offset or `u32::MAX`.
    pub icon_addr: u32,
    /// Packed 2-bit icon formats.
    pub icon_format: u16,
    /// Packed 2-bit icon speeds.
    pub icon_speed: u16,
    /// Permission bitmask.
    pub permission: u8,
    /// Copy counter.
    pub copy_times: u8,
    /// Starting block index.
    pub start_block: u16,
    /// Block count.
    pub length: u16,
    /// Reserved bytes at `0x3A..0x3C`.
    pub padding1: [u8; 2],
    /// Comment payload offset or `u32::MAX`.
    pub comment_addr: u32,
}

/// C-compatible `CARDStat` matching `dolphin/card.h` 1:1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardStatC {
    /// NUL-padded filename (`0x00`).
    pub file_name: [c_char; FILENAME_MAX],
    /// Payload length in bytes (`0x20`).
    pub length: u32,
    /// Timestamp in GameCube epoch seconds (`0x24`).
    pub time: u32,
    /// 4-byte game ID (`0x28`).
    pub game_name: [u8; 4],
    /// 2-byte maker code (`0x2C`).
    pub company: [u8; 2],
    /// Banner format + icon animation mode (`0x2E`).
    pub banner_format: u8,
    /// Icon/banner base offset (`0x30`).
    pub icon_addr: u32,
    /// Packed icon formats (`0x34`).
    pub icon_format: u16,
    /// Packed icon speeds (`0x36`).
    pub icon_speed: u16,
    /// Comment offset (`0x38`).
    pub comment_addr: u32,
    /// Computed banner pixel offset (`0x3C`).
    pub offset_banner: u32,
    /// Computed banner TLUT offset (`0x40`).
    pub offset_banner_tlut: u32,
    /// Computed icon frame offsets (`0x44`).
    pub offset_icon: [u32; ICON_MAX],
    /// Computed shared icon TLUT offset (`0x64`).
    pub offset_icon_tlut: u32,
    /// Computed save data offset (`0x68`).
    pub offset_data: u32,
}

// Compile-time ABI layout assertions matching `dolphin/card.h` 1:1.
const _: () = {
    assert!(size_of::<CardFileInfo>() == 0x14);
    assert!(align_of::<CardFileInfo>() == 4);
    assert!(offset_of!(CardFileInfo, chan) == 0x00);
    assert!(offset_of!(CardFileInfo, file_no) == 0x04);
    assert!(offset_of!(CardFileInfo, offset) == 0x08);
    assert!(offset_of!(CardFileInfo, length) == 0x0C);
    assert!(offset_of!(CardFileInfo, i_block) == 0x10);

    assert!(size_of::<CardDirC>() == 0x40);
    assert!(align_of::<CardDirC>() == 4);
    assert!(offset_of!(CardDirC, game_name) == 0x00);
    assert!(offset_of!(CardDirC, company) == 0x04);
    assert!(offset_of!(CardDirC, padding0) == 0x06);
    assert!(offset_of!(CardDirC, banner_format) == 0x07);
    assert!(offset_of!(CardDirC, file_name) == 0x08);
    assert!(offset_of!(CardDirC, time) == 0x28);
    assert!(offset_of!(CardDirC, icon_addr) == 0x2C);
    assert!(offset_of!(CardDirC, icon_format) == 0x30);
    assert!(offset_of!(CardDirC, icon_speed) == 0x32);
    assert!(offset_of!(CardDirC, permission) == 0x34);
    assert!(offset_of!(CardDirC, copy_times) == 0x35);
    assert!(offset_of!(CardDirC, start_block) == 0x36);
    assert!(offset_of!(CardDirC, length) == 0x38);
    assert!(offset_of!(CardDirC, padding1) == 0x3A);
    assert!(offset_of!(CardDirC, comment_addr) == 0x3C);

    assert!(size_of::<CardStatC>() == 0x6C);
    assert!(align_of::<CardStatC>() == 4);
    assert!(offset_of!(CardStatC, file_name) == 0x00);
    assert!(offset_of!(CardStatC, length) == 0x20);
    assert!(offset_of!(CardStatC, time) == 0x24);
    assert!(offset_of!(CardStatC, game_name) == 0x28);
    assert!(offset_of!(CardStatC, company) == 0x2C);
    assert!(offset_of!(CardStatC, banner_format) == 0x2E);
    assert!(offset_of!(CardStatC, icon_addr) == 0x30);
    assert!(offset_of!(CardStatC, icon_format) == 0x34);
    assert!(offset_of!(CardStatC, icon_speed) == 0x36);
    assert!(offset_of!(CardStatC, comment_addr) == 0x38);
    assert!(offset_of!(CardStatC, offset_banner) == 0x3C);
    assert!(offset_of!(CardStatC, offset_banner_tlut) == 0x40);
    assert!(offset_of!(CardStatC, offset_icon) == 0x44);
    assert!(offset_of!(CardStatC, offset_icon_tlut) == 0x64);
    assert!(offset_of!(CardStatC, offset_data) == 0x68);
};

impl From<CardStat> for CardStatC {
    fn from(st: CardStat) -> Self {
        let mut file_name = [0 as c_char; FILENAME_MAX];
        for (dst, &src) in file_name.iter_mut().zip(st.file_name.iter()) {
            *dst = src as c_char;
        }
        Self {
            file_name,
            length: st.length,
            time: st.time,
            game_name: st.game_code,
            company: st.company,
            banner_format: st.banner_format,
            icon_addr: st.icon_addr,
            icon_format: st.icon_format,
            icon_speed: st.icon_speed,
            comment_addr: st.comment_addr,
            offset_banner: st.offset_banner,
            offset_banner_tlut: st.offset_banner_tlut,
            offset_icon: st.offset_icon,
            offset_icon_tlut: st.offset_icon_tlut,
            offset_data: st.offset_data,
        }
    }
}

impl From<&CardStatC> for CardStat {
    fn from(st: &CardStatC) -> Self {
        let mut file_name = [0u8; FILENAME_MAX];
        for (dst, &src) in file_name.iter_mut().zip(st.file_name.iter()) {
            *dst = src as u8;
        }
        Self {
            file_name,
            length: st.length,
            time: st.time,
            game_code: st.game_name,
            company: st.company,
            banner_format: st.banner_format,
            icon_addr: st.icon_addr,
            icon_format: st.icon_format,
            icon_speed: st.icon_speed,
            comment_addr: st.comment_addr,
            offset_banner: st.offset_banner,
            offset_banner_tlut: st.offset_banner_tlut,
            offset_icon: st.offset_icon,
            offset_icon_tlut: st.offset_icon_tlut,
            offset_data: st.offset_data,
        }
    }
}

#[derive(Default)]
struct HooksState {
    base_dir: Option<PathBuf>,
    game_code: Option<[u8; 4]>,
    company_code: Option<[u8; 2]>,
    on_async_post: GcCardAsyncPostFn,
    on_clock_get_time: GcCardClockSecondsFn,
    on_rollback_active: GcCardRollbackActiveFn,
    on_memory_touch: GcCardMemoryTouchFn,
}

struct GlobalCardState {
    slots: [CardSlot; NUM_CHANNELS],
    initialized: bool,
    fast_mode: bool,
    hooks: HooksState,
}

impl GlobalCardState {
    fn new() -> Self {
        Self {
            slots: [
                CardSlot::new(PathBuf::new(), *b"0000", *b"00"),
                CardSlot::new(PathBuf::new(), *b"0000", *b"00"),
            ],
            initialized: false,
            fast_mode: false,
            hooks: HooksState::default(),
        }
    }

    fn reset_slots(&mut self) {
        self.slots = [
            CardSlot::new(PathBuf::new(), *b"0000", *b"00"),
            CardSlot::new(PathBuf::new(), *b"0000", *b"00"),
        ];
        self.initialized = false;
    }
}

#[derive(Clone, Copy)]
struct CardCompletion {
    callback: unsafe extern "C" fn(i32, i32),
    chan: i32,
    result: i32,
}

static STATE: LazyLock<Mutex<GlobalCardState>> = LazyLock::new(|| Mutex::new(GlobalCardState::new()));
static COMPLETIONS: LazyLock<Mutex<VecDeque<CardCompletion>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

fn lock_state() -> std::sync::MutexGuard<'static, GlobalCardState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_completions() -> std::sync::MutexGuard<'static, VecDeque<CardCompletion>> {
    COMPLETIONS.lock().unwrap_or_else(|e| e.into_inner())
}

fn valid_chan(chan: i32) -> Option<usize> {
    if (0..NUM_CHANNELS as i32).contains(&chan) {
        Some(chan as usize)
    } else {
        None
    }
}

fn result_to_code<T>(res: CardResult<T>) -> i32 {
    match res {
        Ok(_) => CARD_RESULT_READY,
        Err(err) => err.result_code(),
    }
}

unsafe fn opt_cstr(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(ptr) }.to_str().ok()?;
    if s.is_empty() { None } else { Some(s.to_owned()) }
}

unsafe fn parse_fixed<const N: usize>(ptr: *const c_char) -> Option<[u8; N]> {
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { CStr::from_ptr(ptr) }.to_bytes();
    if bytes.len() == N {
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Some(out)
    } else {
        None
    }
}

fn rollback_is_active() -> bool {
    let hook = lock_state().hooks.on_rollback_active;
    if let Some(f) = hook { unsafe { f() != 0 } } else { false }
}

fn clock_seconds() -> u32 {
    let hook = lock_state().hooks.on_clock_get_time;
    if let Some(f) = hook {
        unsafe { f() }
    } else {
        current_gcn_timestamp()
    }
}

fn notify_memory_touch(addr: *mut c_void, len: usize) {
    if len == 0 || addr.is_null() {
        return;
    }
    let hook = lock_state().hooks.on_memory_touch;
    if let Some(f) = hook {
        unsafe { f(addr, len) };
    }
}

fn defer_callback(callback: CardCallback, chan: i32, result: i32) {
    let Some(cb) = callback else {
        return;
    };
    {
        let mut q = lock_completions();
        q.push_back(CardCompletion {
            callback: cb,
            chan,
            result,
        });
    }
    let post = lock_state().hooks.on_async_post;
    if let Some(f) = post {
        unsafe { f() };
    }
}

/// Configures host hooks and resets slot initialization state.
///
/// # Safety
/// `hooks` must be NULL or a valid pointer to [`GcCardHooks`] with valid UTF-8 C strings.
pub unsafe extern "C" fn configure(hooks: *const GcCardHooks) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut st = lock_state();
        match unsafe { hooks.as_ref() } {
            None => {
                st.hooks = HooksState::default();
            }
            Some(h) => {
                st.hooks = HooksState {
                    base_dir: unsafe { opt_cstr(h.base_dir) }.map(PathBuf::from),
                    game_code: unsafe { parse_fixed::<4>(h.game_code) },
                    company_code: unsafe { parse_fixed::<2>(h.company_code) },
                    on_async_post: h.on_async_post,
                    on_clock_get_time: h.on_clock_get_time,
                    on_rollback_active: h.on_rollback_active,
                    on_memory_touch: h.on_memory_touch,
                };
            }
        }
        st.reset_slots();
    }));
}

/// Sets the base directory override (`<dir>/<region>/Card A|B`) and resets slot state.
///
/// # Safety
/// `dir` must be NULL or a valid NUL-terminated UTF-8 string.
pub unsafe extern "C" fn set_dir(dir: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut st = lock_state();
        st.hooks.base_dir = unsafe { opt_cstr(dir) }.map(PathBuf::from);
        st.reset_slots();
    }));
}

/// Delivers all queued async `CARDCallback` completions in FIFO order.
///
/// # Safety
/// Invokes callbacks previously registered through `CARD*Async` calls.
pub unsafe extern "C" fn deliver() -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let mut delivered: i32 = 0;
        loop {
            let next = {
                let mut q = lock_completions();
                q.pop_front()
            };
            let Some(comp) = next else {
                return delivered;
            };
            delivered = delivered.saturating_add(1);
            unsafe { (comp.callback)(comp.chan, comp.result) };
        }
    }))
    .unwrap_or(0)
}

/// Resets slots, pending async callbacks, and fast-mode state (hooks remain installed).
///
/// # Safety
/// Must not race with concurrent mutations of pointers passed to `CARD*` calls.
pub unsafe extern "C" fn reset() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        {
            let mut st = lock_state();
            st.reset_slots();
            st.fast_mode = false;
        }
        lock_completions().clear();
    }));
}

/// Initializes the Dolphin memory card subsystem (`CARDInit`).
///
/// # Safety
/// `game` and `maker` must be NULL or valid NUL-terminated C strings.
pub unsafe extern "C" fn card_init(game: *const c_char, maker: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut st = lock_state();
        if st.initialized {
            return;
        }
        st.initialized = true;

        let base = st.hooks.base_dir.clone().unwrap_or_else(|| PathBuf::from("."));
        let game_code = unsafe { parse_fixed::<4>(game) }
            .or(st.hooks.game_code)
            .unwrap_or(*b"0000");
        let company = unsafe { parse_fixed::<2>(maker) }
            .or(st.hooks.company_code)
            .unwrap_or(*b"00");
        let region = Region::from_game_code(&game_code);

        let mut any_loaded = false;
        for (i, slot) in st.slots.iter_mut().enumerate() {
            let folder_name = if i == 0 { "Card A" } else { "Card B" };
            let folder_path = base.join(region.folder_name()).join(folder_name);
            *slot = CardSlot::new(folder_path, game_code, company);
            if slot.mount().is_ok() {
                any_loaded = true;
            }
        }

        // Ensure Slot A exists on fresh installs so games always have a card ready.
        if !any_loaded && !st.slots[0].folder_path().exists() {
            let slot_a_path = st.slots[0].folder_path().to_path_buf();
            if fs::create_dir_all(&slot_a_path).is_ok() {
                let _ = st.slots[0].mount();
            }
        }
    }));
}

/// Updates the active game code and company/maker code for `chan` (`CARDSetGameAndMaker`).
///
/// # Safety
/// `game` and `maker` must be NULL or valid NUL-terminated C strings.
pub unsafe extern "C" fn card_set_game_and_maker(chan: i32, game: *const c_char, maker: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return;
        };
        let mut st = lock_state();
        let slot = &mut st.slots[idx];
        let g = unsafe { parse_fixed::<4>(game) }.unwrap_or_else(|| slot.game_code());
        let m = unsafe { parse_fixed::<2>(maker) }.unwrap_or_else(|| slot.company());
        slot.set_game_and_company(g, m);
    }));
}

/// Returns non-zero (`1`) if fast mode is enabled, `0` otherwise (`CARDGetFastMode`).
pub extern "C" fn card_get_fast_mode() -> i32 {
    catch_unwind(AssertUnwindSafe(|| i32::from(lock_state().fast_mode))).unwrap_or(0)
}

/// Enables or disables fast mode and returns the previous value (`CARDSetFastMode`).
pub extern "C" fn card_set_fast_mode(enable: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let mut st = lock_state();
        let prev = i32::from(st.fast_mode);
        st.fast_mode = enable != 0;
        prev
    }))
    .unwrap_or(0)
}

/// Probes whether a memory card folder exists in `chan` (`CARDProbe`).
pub extern "C" fn card_probe(chan: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        i32::from(lock_state().slots[idx].probe())
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Probes `chan` and writes memory size (Mbit) and sector size (`CARDProbeEx`).
///
/// # Safety
/// `mem_size` and `sector_size` must be NULL or valid writable pointers.
pub unsafe extern "C" fn card_probe_ex(chan: i32, mem_size: *mut i32, sector_size: *mut i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let st = lock_state();
        match st.slots[idx].probe_ex() {
            Ok((m, s)) => {
                if !mem_size.is_null() {
                    unsafe { *mem_size = m };
                }
                if !sector_size.is_null() {
                    unsafe { *sector_size = s };
                }
                CARD_RESULT_READY
            }
            Err(err) => {
                if !mem_size.is_null() {
                    unsafe { *mem_size = 0 };
                }
                if !sector_size.is_null() {
                    unsafe { *sector_size = 0 };
                }
                err.result_code()
            }
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Mounts the memory card in `chan` synchronously (`CARDMount`).
///
/// # Safety
/// `work_area` is unused; `detach_callback` is unused in GCI-folder mode.
pub unsafe extern "C" fn card_mount(chan: i32, _work_area: *mut c_void, _detach_callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let mut st = lock_state();
        let slot = &mut st.slots[idx];
        if !slot.probe() {
            slot.unmount();
            return CARD_RESULT_NOCARD;
        }
        if !slot.is_mounted() {
            let _ = slot.mount();
        }
        result_to_code(slot.check())
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Mounts the memory card in `chan` asynchronously (`CARDMountAsync`).
///
/// # Safety
/// `attach_callback`, if non-NULL, will be invoked during [`deliver`].
pub unsafe extern "C" fn card_mount_async(
    chan: i32,
    _work_area: *mut c_void,
    _detach_callback: CardCallback,
    attach_callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let res = {
            let mut st = lock_state();
            let slot = &mut st.slots[idx];
            if !slot.probe() {
                slot.unmount();
                CARD_RESULT_NOCARD
            } else {
                if !slot.is_mounted() {
                    let _ = slot.mount();
                }
                result_to_code(slot.check())
            }
        };
        defer_callback(attach_callback, chan, res);
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Unmounts `chan`, clearing cached directory state so re-mounting rescans cleanly (`CARDUnmount`).
pub extern "C" fn card_unmount(chan: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        lock_state().slots[idx].unmount();
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Checks card status in `chan` (`CARDCheck`).
pub extern "C" fn card_check(chan: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        result_to_code(lock_state().slots[idx].check())
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Checks card status in `chan` asynchronously (`CARDCheckAsync`).
///
/// # Safety
/// `callback`, if non-NULL, will be invoked during [`deliver`].
pub unsafe extern "C" fn card_check_async(chan: i32, callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = card_check(chan);
        if res != CARD_RESULT_FATAL_ERROR {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Extended card check (`CARDCheckEx`).
///
/// # Safety
/// `xfer_bytes` must be NULL or a valid writable pointer.
pub unsafe extern "C" fn card_check_ex(chan: i32, xfer_bytes: *mut i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = card_check(chan);
        if res == CARD_RESULT_READY && !xfer_bytes.is_null() {
            unsafe { *xfer_bytes = 0 };
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Extended asynchronous card check (`CARDCheckExAsync`).
///
/// # Safety
/// `xfer_bytes` must be NULL or valid; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_check_ex_async(chan: i32, xfer_bytes: *mut i32, callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_check_ex(chan, xfer_bytes) };
        if res != CARD_RESULT_FATAL_ERROR {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Returns the current result code for `chan` (`CARDGetResultCode`).
pub extern "C" fn card_get_result_code(chan: i32) -> i32 {
    card_check(chan)
}

/// Returns the byte count transferred by the last read or write on `chan` (`CARDGetXferredBytes`).
pub extern "C" fn card_get_xferred_bytes(chan: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        lock_state().slots[idx].xferred_bytes()
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes the sector size (`8192`) for `chan` (`CARDGetSectorSize`).
///
/// # Safety
/// `size` must be NULL or a valid writable pointer.
pub unsafe extern "C" fn card_get_sector_size(chan: i32, size: *mut u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if valid_chan(chan).is_none() {
            return CARD_RESULT_FATAL_ERROR;
        }
        if !size.is_null() {
            unsafe { *size = SECTOR_SIZE as u32 };
        }
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes the card memory size in megabits (`128`) for `chan` (`CARDGetMemSize`).
///
/// # Safety
/// `size` must be NULL or a valid writable pointer.
pub unsafe extern "C" fn card_get_mem_size(chan: i32, size: *mut u16) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let mbit = lock_state().slots[idx].mem_size_mbit();
        if !size.is_null() {
            unsafe { *size = if mbit == 0 { DEFAULT_MEM_SIZE_MBIT } else { mbit } };
        }
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes the card character encoding for `chan` (`CARDGetEncoding`).
///
/// # Safety
/// `encode` must be NULL or a valid writable pointer.
pub unsafe extern "C" fn card_get_encoding(chan: i32, encode: *mut u16) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let enc = lock_state().slots[idx].encoding().as_u16();
        if !encode.is_null() {
            unsafe { *encode = enc };
        }
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes the virtual serial number (`0`) for `chan` (`CARDGetSerialNo`).
///
/// # Safety
/// `serial_no` must be NULL or a valid writable pointer.
pub unsafe extern "C" fn card_get_serial_no(chan: i32, serial_no: *mut u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let sn = lock_state().slots[idx].serial_no();
        if !serial_no.is_null() {
            unsafe { *serial_no = sn };
        }
        CARD_RESULT_READY
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes available bytes and free directory entry count (`CARDFreeBlocks`).
///
/// # Safety
/// `byte_not_used` and `files_not_used` must be NULL or valid writable pointers.
pub unsafe extern "C" fn card_free_blocks(chan: i32, byte_not_used: *mut i32, files_not_used: *mut i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        match lock_state().slots[idx].free_blocks() {
            Ok(free) => {
                if !byte_not_used.is_null() {
                    unsafe { *byte_not_used = free.free_bytes };
                }
                if !files_not_used.is_null() {
                    unsafe { *files_not_used = free.free_files };
                }
                CARD_RESULT_READY
            }
            Err(err) => err.result_code(),
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Formats `chan` by removing `.gci` files in the card folder safely (`CARDFormat`).
pub extern "C" fn card_format(chan: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        result_to_code(lock_state().slots[idx].format())
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Formats `chan` asynchronously (`CARDFormatAsync`).
///
/// # Safety
/// `callback`, if non-NULL, will be invoked during [`deliver`].
pub unsafe extern "C" fn card_format_async(chan: i32, callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = card_format(chan);
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Creates a new save file (`CARDCreate`).
///
/// # Safety
/// `file_name` must be a valid NUL-terminated UTF-8 string; `file_info` must be a valid writable pointer.
pub unsafe extern "C" fn card_create(
    chan: i32,
    file_name: *const c_char,
    size: u32,
    file_info: *mut CardFileInfo,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if file_name.is_null() || file_info.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Ok(name) = unsafe { CStr::from_ptr(file_name) }.to_str() else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        let ts = clock_seconds();
        match lock_state().slots[idx].create(name, size, ts) {
            Ok(handle) => {
                unsafe {
                    (*file_info).chan = chan;
                    (*file_info).file_no = handle.file_no;
                    (*file_info).offset = handle.offset;
                    (*file_info).length = handle.length;
                    (*file_info).i_block = handle.start_block;
                }
                CARD_RESULT_READY
            }
            Err(err) => err.result_code(),
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Creates a new save file asynchronously (`CARDCreateAsync`).
///
/// # Safety
/// See [`card_create`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_create_async(
    chan: i32,
    file_name: *const c_char,
    size: u32,
    file_info: *mut CardFileInfo,
    callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_create(chan, file_name, size, file_info) };
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Opens a save file by directory slot index (`CARDFastOpen`).
///
/// # Safety
/// `file_info` must be a valid writable pointer.
pub unsafe extern "C" fn card_fast_open(chan: i32, file_no: i32, file_info: *mut CardFileInfo) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if file_info.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        match lock_state().slots[idx].fast_open(file_no) {
            Ok(handle) => {
                unsafe {
                    (*file_info).chan = chan;
                    (*file_info).file_no = handle.file_no;
                    (*file_info).offset = handle.offset;
                    (*file_info).length = handle.length;
                    (*file_info).i_block = handle.start_block;
                }
                CARD_RESULT_READY
            }
            Err(err) => err.result_code(),
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Opens a save file by filename (`CARDOpen`).
///
/// # Safety
/// `file_name` must be a valid NUL-terminated UTF-8 string; `file_info` must be writable.
pub unsafe extern "C" fn card_open(chan: i32, file_name: *const c_char, file_info: *mut CardFileInfo) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if file_name.is_null() || file_info.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Ok(name) = unsafe { CStr::from_ptr(file_name) }.to_str() else {
            return CARD_RESULT_FATAL_ERROR;
        };
        match lock_state().slots[idx].open(name) {
            Ok(handle) => {
                unsafe {
                    (*file_info).chan = chan;
                    (*file_info).file_no = handle.file_no;
                    (*file_info).offset = handle.offset;
                    (*file_info).length = handle.length;
                    (*file_info).i_block = handle.start_block;
                }
                CARD_RESULT_READY
            }
            Err(err) => err.result_code(),
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Closes an open save file (`CARDClose`).
///
/// # Safety
/// `file_info` must be NULL or a valid pointer to [`CardFileInfo`].
pub unsafe extern "C" fn card_close(file_info: *mut CardFileInfo) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(fi) = (unsafe { file_info.as_ref() }) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let Some(idx) = valid_chan(fi.chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        result_to_code(lock_state().slots[idx].close(fi.file_no))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Reads payload bytes from an open save file (`CARDRead`).
///
/// # Safety
/// `file_info` must be valid; `addr` must point to at least `length` writable bytes.
pub unsafe extern "C" fn card_read(file_info: *const CardFileInfo, addr: *mut c_void, length: i32, offset: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(fi) = (unsafe { file_info.as_ref() }) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if addr.is_null() || length < 0 || offset < 0 {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Some(idx) = valid_chan(fi.chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let len = length as usize;
        notify_memory_touch(addr, len);
        let buf = if len == 0 {
            &mut [][..]
        } else {
            unsafe { slice::from_raw_parts_mut(addr.cast::<u8>(), len) }
        };
        result_to_code(lock_state().slots[idx].read(fi.file_no, offset as usize, buf))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Reads payload bytes asynchronously (`CARDReadAsync`).
///
/// # Safety
/// See [`card_read`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_read_async(
    file_info: *const CardFileInfo,
    addr: *mut c_void,
    length: i32,
    offset: i32,
    callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_read(file_info, addr, length, offset) };
        if let Some(fi) = unsafe { file_info.as_ref() }
            && valid_chan(fi.chan).is_some()
        {
            defer_callback(callback, fi.chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes payload bytes to an open save file (`CARDWrite`).
///
/// # Safety
/// `file_info` must be valid; `addr` must point to at least `length` readable bytes.
pub unsafe extern "C" fn card_write(
    file_info: *const CardFileInfo,
    addr: *const c_void,
    length: i32,
    offset: i32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(fi) = (unsafe { file_info.as_ref() }) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if addr.is_null() || length < 0 || offset < 0 {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Some(idx) = valid_chan(fi.chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        let len = length as usize;
        let data = if len == 0 {
            &[][..]
        } else {
            unsafe { slice::from_raw_parts(addr.cast::<u8>(), len) }
        };
        result_to_code(lock_state().slots[idx].write(fi.file_no, offset as usize, data))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Writes payload bytes asynchronously (`CARDWriteAsync`).
///
/// # Safety
/// See [`card_write`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_write_async(
    file_info: *const CardFileInfo,
    addr: *const c_void,
    length: i32,
    offset: i32,
    callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_write(file_info, addr, length, offset) };
        if let Some(fi) = unsafe { file_info.as_ref() }
            && valid_chan(fi.chan).is_some()
        {
            defer_callback(callback, fi.chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Deletes a save file by directory slot index (`CARDFastDelete`).
pub extern "C" fn card_fast_delete(chan: i32, file_no: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        result_to_code(lock_state().slots[idx].fast_delete(file_no))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Deletes a save file by directory slot index asynchronously (`CARDFastDeleteAsync`).
///
/// # Safety
/// `callback`, if non-NULL, will be invoked during [`deliver`].
pub unsafe extern "C" fn card_fast_delete_async(chan: i32, file_no: i32, callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = card_fast_delete(chan, file_no);
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Deletes a save file by filename (`CARDDelete`).
///
/// # Safety
/// `file_name` must be a valid NUL-terminated UTF-8 string.
pub unsafe extern "C" fn card_delete(chan: i32, file_name: *const c_char) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if file_name.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Ok(name) = unsafe { CStr::from_ptr(file_name) }.to_str() else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        result_to_code(lock_state().slots[idx].delete(name))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Deletes a save file by filename asynchronously (`CARDDeleteAsync`).
///
/// # Safety
/// See [`card_delete`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_delete_async(chan: i32, file_name: *const c_char, callback: CardCallback) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_delete(chan, file_name) };
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Renames a save file atomically (`CARDRename`).
///
/// # Safety
/// `old_name` and `new_name` must be valid NUL-terminated UTF-8 strings.
pub unsafe extern "C" fn card_rename(chan: i32, old_name: *const c_char, new_name: *const c_char) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if old_name.is_null() || new_name.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        let Ok(old) = unsafe { CStr::from_ptr(old_name) }.to_str() else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let Ok(new) = unsafe { CStr::from_ptr(new_name) }.to_str() else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        result_to_code(lock_state().slots[idx].rename(old, new))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Renames a save file asynchronously (`CARDRenameAsync`).
///
/// # Safety
/// See [`card_rename`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_rename_async(
    chan: i32,
    old_name: *const c_char,
    new_name: *const c_char,
    callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_rename(chan, old_name, new_name) };
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Reads metadata and computed offsets for `file_no` (`CARDGetStatus`).
///
/// # Safety
/// `stat` must be a valid writable pointer to [`CardStatC`].
pub unsafe extern "C" fn card_get_status(chan: i32, file_no: i32, stat: *mut CardStatC) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if stat.is_null() {
            return CARD_RESULT_FATAL_ERROR;
        }
        match lock_state().slots[idx].get_status(file_no) {
            Ok(st) => {
                unsafe { *stat = CardStatC::from(st) };
                CARD_RESULT_READY
            }
            Err(err) => err.result_code(),
        }
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Updates banner, icon, and comment metadata for `file_no` (`CARDSetStatus`).
///
/// # Safety
/// `stat` must be a valid readable pointer to [`CardStatC`].
pub unsafe extern "C" fn card_set_status(chan: i32, file_no: i32, stat: *const CardStatC) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(idx) = valid_chan(chan) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        let Some(st_c) = (unsafe { stat.as_ref() }) else {
            return CARD_RESULT_FATAL_ERROR;
        };
        if rollback_is_active() {
            return CARD_RESULT_NOPERM;
        }
        let st = CardStat::from(st_c);
        result_to_code(lock_state().slots[idx].set_status(file_no, &st))
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Updates save metadata asynchronously (`CARDSetStatusAsync`).
///
/// # Safety
/// See [`card_set_status`]; `callback` will be invoked during [`deliver`].
pub unsafe extern "C" fn card_set_status_async(
    chan: i32,
    file_no: i32,
    stat: *const CardStatC,
    callback: CardCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let res = unsafe { card_set_status(chan, file_no, stat) };
        if valid_chan(chan).is_some() {
            defer_callback(callback, chan, res);
        }
        res
    }))
    .unwrap_or(CARD_RESULT_FATAL_ERROR)
}

/// Cancels an in-flight card operation (`CARDCancel`; synchronous GCI I/O always returns ready).
///
/// # Safety
/// `file_info` is ignored.
pub unsafe extern "C" fn card_cancel(_file_info: *mut CardFileInfo) -> i32 {
    CARD_RESULT_READY
}

/// Defines and exports all `#[unsafe(no_mangle)]` `gc_card_*` and Dolphin
/// `CARD*` C99 ABI symbols in the invoking crate.
///
/// Invoke this once in a `staticlib`/`cdylib` crate (such as `gc-card-c` or a
/// single-staticlib C/Rust game host) so every symbol is exported cleanly on
/// Linux, macOS, and Windows DLL/LIB targets without duplicating FFI code.
#[macro_export]
macro_rules! export_c_api {
    () => {
        /// Configures host hooks and resets slot initialization state.
        ///
        /// # Safety
        /// See [`gc_card::ffi::configure`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn gc_card_configure(hooks: *const $crate::ffi::GcCardHooks) {
            unsafe { $crate::ffi::configure(hooks) }
        }

        /// Sets the base directory override and resets slot state.
        ///
        /// # Safety
        /// See [`gc_card::ffi::set_dir`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn gc_card_set_dir(dir: *const ::std::ffi::c_char) {
            unsafe { $crate::ffi::set_dir(dir) }
        }

        /// Delivers queued async `CARDCallback` completions in FIFO order.
        ///
        /// # Safety
        /// See [`gc_card::ffi::deliver`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn gc_card_deliver() -> i32 {
            unsafe { $crate::ffi::deliver() }
        }

        /// Resets slots, pending callbacks, and fast mode.
        ///
        /// # Safety
        /// See [`gc_card::ffi::reset`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn gc_card_reset() {
            unsafe { $crate::ffi::reset() }
        }

        /// Initializes the Dolphin CARD subsystem.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_init`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDInit(game: *const ::std::ffi::c_char, maker: *const ::std::ffi::c_char) {
            unsafe { $crate::ffi::card_init(game, maker) }
        }

        /// Updates the game and maker codes for a channel.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_set_game_and_maker`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDSetGameAndMaker(
            chan: i32,
            game: *const ::std::ffi::c_char,
            maker: *const ::std::ffi::c_char,
        ) {
            unsafe { $crate::ffi::card_set_game_and_maker(chan, game, maker) }
        }

        /// Probes whether a memory card exists in `chan`.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDProbe(chan: i32) -> i32 {
            $crate::ffi::card_probe(chan)
        }

        /// Probes `chan` and outputs memory and sector sizes.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_probe_ex`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDProbeEx(chan: i32, mem_size: *mut i32, sector_size: *mut i32) -> i32 {
            unsafe { $crate::ffi::card_probe_ex(chan, mem_size, sector_size) }
        }

        /// Mounts `chan` synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_mount`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDMount(
            chan: i32,
            work_area: *mut ::std::ffi::c_void,
            detach_callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_mount(chan, work_area, detach_callback) }
        }

        /// Mounts `chan` asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_mount_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDMountAsync(
            chan: i32,
            work_area: *mut ::std::ffi::c_void,
            detach_callback: $crate::ffi::CardCallback,
            attach_callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_mount_async(chan, work_area, detach_callback, attach_callback) }
        }

        /// Unmounts `chan`.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDUnmount(chan: i32) -> i32 {
            $crate::ffi::card_unmount(chan)
        }

        /// Checks `chan` synchronously.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDCheck(chan: i32) -> i32 {
            $crate::ffi::card_check(chan)
        }

        /// Checks `chan` asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_check_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCheckAsync(chan: i32, callback: $crate::ffi::CardCallback) -> i32 {
            unsafe { $crate::ffi::card_check_async(chan, callback) }
        }

        /// Extended card check.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_check_ex`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCheckEx(chan: i32, xfer_bytes: *mut i32) -> i32 {
            unsafe { $crate::ffi::card_check_ex(chan, xfer_bytes) }
        }

        /// Extended async card check.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_check_ex_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCheckExAsync(
            chan: i32,
            xfer_bytes: *mut i32,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_check_ex_async(chan, xfer_bytes, callback) }
        }

        /// Returns current result code for `chan`.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDGetResultCode(chan: i32) -> i32 {
            $crate::ffi::card_get_result_code(chan)
        }

        /// Returns bytes transferred by the last read/write on `chan`.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDGetXferredBytes(chan: i32) -> i32 {
            $crate::ffi::card_get_xferred_bytes(chan)
        }

        /// Writes sector size for `chan`.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_get_sector_size`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDGetSectorSize(chan: i32, size: *mut u32) -> i32 {
            unsafe { $crate::ffi::card_get_sector_size(chan, size) }
        }

        /// Writes card memory size in Mbit for `chan`.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_get_mem_size`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDGetMemSize(chan: i32, size: *mut u16) -> i32 {
            unsafe { $crate::ffi::card_get_mem_size(chan, size) }
        }

        /// Writes card text encoding for `chan`.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_get_encoding`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDGetEncoding(chan: i32, encode: *mut u16) -> i32 {
            unsafe { $crate::ffi::card_get_encoding(chan, encode) }
        }

        /// Writes virtual serial number for `chan`.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_get_serial_no`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDGetSerialNo(chan: i32, serial_no: *mut u64) -> i32 {
            unsafe { $crate::ffi::card_get_serial_no(chan, serial_no) }
        }

        /// Reports free bytes and free file slots for `chan`.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_free_blocks`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDFreeBlocks(chan: i32, byte_not_used: *mut i32, files_not_used: *mut i32) -> i32 {
            unsafe { $crate::ffi::card_free_blocks(chan, byte_not_used, files_not_used) }
        }

        /// Formats `chan` synchronously.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDFormat(chan: i32) -> i32 {
            $crate::ffi::card_format(chan)
        }

        /// Formats `chan` asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_format_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDFormatAsync(chan: i32, callback: $crate::ffi::CardCallback) -> i32 {
            unsafe { $crate::ffi::card_format_async(chan, callback) }
        }

        /// Creates a new save file synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_create`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCreate(
            chan: i32,
            file_name: *const ::std::ffi::c_char,
            size: u32,
            file_info: *mut $crate::ffi::CardFileInfo,
        ) -> i32 {
            unsafe { $crate::ffi::card_create(chan, file_name, size, file_info) }
        }

        /// Creates a new save file asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_create_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCreateAsync(
            chan: i32,
            file_name: *const ::std::ffi::c_char,
            size: u32,
            file_info: *mut $crate::ffi::CardFileInfo,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_create_async(chan, file_name, size, file_info, callback) }
        }

        /// Opens a save file by filename.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_open`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDOpen(
            chan: i32,
            file_name: *const ::std::ffi::c_char,
            file_info: *mut $crate::ffi::CardFileInfo,
        ) -> i32 {
            unsafe { $crate::ffi::card_open(chan, file_name, file_info) }
        }

        /// Opens a save file by directory slot index.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_fast_open`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDFastOpen(
            chan: i32,
            file_no: i32,
            file_info: *mut $crate::ffi::CardFileInfo,
        ) -> i32 {
            unsafe { $crate::ffi::card_fast_open(chan, file_no, file_info) }
        }

        /// Closes an open save file.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_close`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDClose(file_info: *mut $crate::ffi::CardFileInfo) -> i32 {
            unsafe { $crate::ffi::card_close(file_info) }
        }

        /// Reads payload bytes synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_read`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDRead(
            file_info: *const $crate::ffi::CardFileInfo,
            addr: *mut ::std::ffi::c_void,
            length: i32,
            offset: i32,
        ) -> i32 {
            unsafe { $crate::ffi::card_read(file_info, addr, length, offset) }
        }

        /// Reads payload bytes asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_read_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDReadAsync(
            file_info: *const $crate::ffi::CardFileInfo,
            addr: *mut ::std::ffi::c_void,
            length: i32,
            offset: i32,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_read_async(file_info, addr, length, offset, callback) }
        }

        /// Writes payload bytes synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_write`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDWrite(
            file_info: *const $crate::ffi::CardFileInfo,
            addr: *const ::std::ffi::c_void,
            length: i32,
            offset: i32,
        ) -> i32 {
            unsafe { $crate::ffi::card_write(file_info, addr, length, offset) }
        }

        /// Writes payload bytes asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_write_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDWriteAsync(
            file_info: *const $crate::ffi::CardFileInfo,
            addr: *const ::std::ffi::c_void,
            length: i32,
            offset: i32,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_write_async(file_info, addr, length, offset, callback) }
        }

        /// Deletes a save file by filename synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_delete`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDDelete(chan: i32, file_name: *const ::std::ffi::c_char) -> i32 {
            unsafe { $crate::ffi::card_delete(chan, file_name) }
        }

        /// Deletes a save file by filename asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_delete_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDDeleteAsync(
            chan: i32,
            file_name: *const ::std::ffi::c_char,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_delete_async(chan, file_name, callback) }
        }

        /// Deletes a save file by slot index synchronously.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDFastDelete(chan: i32, file_no: i32) -> i32 {
            $crate::ffi::card_fast_delete(chan, file_no)
        }

        /// Deletes a save file by slot index asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_fast_delete_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDFastDeleteAsync(
            chan: i32,
            file_no: i32,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_fast_delete_async(chan, file_no, callback) }
        }

        /// Renames a save file synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_rename`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDRename(
            chan: i32,
            old_name: *const ::std::ffi::c_char,
            new_name: *const ::std::ffi::c_char,
        ) -> i32 {
            unsafe { $crate::ffi::card_rename(chan, old_name, new_name) }
        }

        /// Renames a save file asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_rename_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDRenameAsync(
            chan: i32,
            old_name: *const ::std::ffi::c_char,
            new_name: *const ::std::ffi::c_char,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_rename_async(chan, old_name, new_name, callback) }
        }

        /// Reads save metadata and computed offsets.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_get_status`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDGetStatus(chan: i32, file_no: i32, stat: *mut $crate::ffi::CardStatC) -> i32 {
            unsafe { $crate::ffi::card_get_status(chan, file_no, stat) }
        }

        /// Updates save metadata synchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_set_status`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDSetStatus(chan: i32, file_no: i32, stat: *const $crate::ffi::CardStatC) -> i32 {
            unsafe { $crate::ffi::card_set_status(chan, file_no, stat) }
        }

        /// Updates save metadata asynchronously.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_set_status_async`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDSetStatusAsync(
            chan: i32,
            file_no: i32,
            stat: *const $crate::ffi::CardStatC,
            callback: $crate::ffi::CardCallback,
        ) -> i32 {
            unsafe { $crate::ffi::card_set_status_async(chan, file_no, stat, callback) }
        }

        /// Sets fast mode and returns the previous value.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDSetFastMode(enable: i32) -> i32 {
            $crate::ffi::card_set_fast_mode(enable)
        }

        /// Returns whether fast mode is enabled.
        #[unsafe(no_mangle)]
        pub extern "C" fn CARDGetFastMode() -> i32 {
            $crate::ffi::card_get_fast_mode()
        }

        /// Cancels an in-flight card operation.
        ///
        /// # Safety
        /// See [`gc_card::ffi::card_cancel`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn CARDCancel(file_info: *mut $crate::ffi::CardFileInfo) -> i32 {
            unsafe { $crate::ffi::card_cancel(file_info) }
        }
    };
}
