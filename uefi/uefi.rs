//! UEFI layer: runs the Rustracker as a UEFI application (BOOTX64.EFI) on today's PCs, in
//! 64-bit long mode under the firmware's boot services, which stay in charge of interrupts,
//! keyboard and files. Main loop, mixing, benchmark and the HD Audio driver are those of the
//! DOS edition (dos/play.rs, dos/hda.rs); the renderer draws at the screen's resolution
//! (`cfg(uefi)`: up to 1920 x 1200, with the fixed-point mixer of DOS).
//!
//! * Sound: Intel HD Audio (dos/hda.rs) with a buffer of [`HDA_BLOCKS`] blocks. A periodic
//!   timer event of the firmware looks at the stream position and mixes the next block when
//!   the stream has left one, like timer 0 in DOS; the main loop looks as well, a few times
//!   per frame, because some firmware sends the event only 18 times per second. Without HD
//!   Audio (or with /N) the time stamp counter runs the clock and the blocks go into a buffer
//!   nobody plays.
//! * Picture: the linear framebuffer of the Graphics Output Protocol (GOP), in 1920 x 1080
//!   if the firmware offers it (else the largest mode the renderer can fill), drawn at that
//!   size; /G keeps the firmware's mode (a larger one is drawn at a half or a third and
//!   enlarged), /L draws 320 x 200 as in DOS and enlarges it. Only the pixels that changed
//!   since the last frame are written, and the framebuffer is write-combining while the
//!   program runs (page attributes, or else a free MTRR). Without a usable framebuffer the
//!   GOP's Blt function copies.
//! * Keyboard: the firmware's text input; the keys are translated to the set-1 codes of the
//!   DOS edition (for the + and - keys on US and German layouts alike).
//! * Files: the song, RTRACK.CFG (options) next to the program; RTRACK.LOG (the messages)
//!   and BENCH.TXT (after a benchmark) are written there.
//!
//! The firmware maps memory one to one, so a physical address is a pointer; device
//! registers and DMA buffers stay below 4 GB ([`alloc_low`]).

use crate::api::*;
use crate::gfx::TextBuf;
use crate::vis::{FB_PIXELS, MAXW};

extern "C" {
    fn inb(port: u32) -> u32;
    fn outb(port: u32, value: u32);
    fn inl(port: u32) -> u32;
    fn outl(port: u32, value: u32);
    fn peek8(addr: *const u8) -> u32;
    fn poke8(addr: *mut u8, value: u32);
    fn peek16(addr: *const u16) -> u32;
    fn poke16(addr: *mut u16, value: u32);
    fn peek32(addr: *const u32) -> u32;
    fn poke32(addr: *mut u32, value: u32);
    fn rt_tsc() -> f64;
    fn rt_rdmsr(msr: u32) -> u64;
    fn rt_cpuid(leaf: u32, out: *mut u32);
    fn rt_mtrr_write(index: u32, base: u64, mask: u64);
    fn rt_copy32(dst: usize, src: usize, n: usize);
    fn rt_read_cr3() -> u64;
    fn rt_read_cr4() -> u64;
    fn rt_write_pt(addr: usize, value: u64);
    fn rt_flush_tlb();
    fn rt_pat_write(value: u64);
}

#[path = "../dos/hda.rs"]
mod hda;
use hda::*;
#[path = "../dos/play.rs"]
pub(crate) mod play;
use play::*;

/// Blocks in the HD Audio stream's buffer (186 ms at 44.1 kHz): the firmware's timer event
/// may come only every 55 ms (18.2 Hz on the Haswell's board), and a slow frame in between.
const HDA_BLOCKS: u32 = 8;
/// Normal play does not wait for a retrace (GOP has none): see `bench_detail` in play.rs.
const RETRACE: bool = false;

// ------------------------------------------------------------------ firmware tables

/// A UEFI status code (0 = success, high bit = error).
type Status = usize;
const EFI_NOT_READY: Status = 0x8000_0000_0000_0006;
const TPL_CALLBACK: usize = 8;
const EVT_TIMER_NOTIFY: u32 = 0x8000_0200; // EVT_TIMER | EVT_NOTIFY_SIGNAL
const TIMER_CANCEL: u32 = 0;
const TIMER_PERIODIC: u32 = 1;
const ALLOCATE_MAX_ADDRESS: u32 = 1;
const LOADER_DATA: u32 = 2;
const FILE_READ: u64 = 1;
const FILE_RW_CREATE: u64 = 0x8000_0000_0000_0003;
const BLT_VIDEO_FILL: u32 = 0;
const BLT_BUFFER_TO_VIDEO: u32 = 2;
const RESET_SHUTDOWN: u32 = 2;

#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

static LOADED_IMAGE_GUID: Guid = Guid {
    a: 0x5B1B_31A1,
    b: 0x9562,
    c: 0x11D2,
    d: [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};
static FILE_SYSTEM_GUID: Guid = Guid {
    a: 0x964E_5B22,
    b: 0x6459,
    c: 0x11D2,
    d: [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};
static GOP_GUID: Guid = Guid {
    a: 0x9042_A9DE,
    b: 0x23DC,
    c: 0x4A38,
    d: [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A],
};
static PCI_IO_GUID: Guid = Guid {
    a: 0x4CF5_B200,
    b: 0x68B8,
    c: 0x4CA5,
    d: [0x9E, 0xEC, 0xB2, 0x3E, 0x3F, 0x50, 0x02, 0x9A],
};
static SIMPLE_POINTER_GUID: Guid = Guid {
    a: 0x3187_8C87,
    b: 0x0B75,
    c: 0x11D5,
    d: [0x9A, 0x4F, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D],
};
static ABSOLUTE_POINTER_GUID: Guid = Guid {
    a: 0x8D59_D32B,
    b: 0xC655,
    c: 0x4AE9,
    d: [0x9B, 0x15, 0xF2, 0x59, 0x04, 0x99, 0x2A, 0x43],
};
const BY_PROTOCOL: u32 = 2;
const BOOT_SERVICES_DATA: u32 = 4;
const PCI_IO_COMMON_BUFFER: u32 = 2;
const PCI_IO_ATTR_ENABLE: u32 = 2;
const PCI_IO_MEMORY_BUS_MASTER: u64 = 0x0600;

/// EFI_PCI_IO_PROTOCOL, as far as the program uses it: buffers a device may reach by DMA.
#[repr(C)]
struct PciIo {
    poll: [usize; 2],
    access: [usize; 6], // memory, I/O and configuration space: read, write
    copy_mem: usize,
    map: extern "efiapi" fn(*mut PciIo, u32, usize, *mut usize, *mut u64, *mut usize) -> Status,
    unmap: extern "efiapi" fn(*mut PciIo, usize) -> Status,
    allocate_buffer: extern "efiapi" fn(*mut PciIo, u32, u32, usize, *mut usize, u64) -> Status,
    free_buffer: extern "efiapi" fn(*mut PciIo, usize, usize) -> Status,
    flush: usize,
    get_location:
        extern "efiapi" fn(*mut PciIo, *mut usize, *mut usize, *mut usize, *mut usize) -> Status,
    attributes: extern "efiapi" fn(*mut PciIo, u32, u64, usize) -> Status,
}

#[repr(C)]
struct SystemTable {
    hdr: [u64; 3],
    vendor: usize,
    revision: u32,
    con_in_handle: usize,
    con_in: *mut TextIn,
    con_out_handle: usize,
    con_out: *mut TextOut,
    std_err_handle: usize,
    std_err: usize,
    runtime: *mut RuntimeServices,
    boot: *mut BootServices,
    n_tables: usize,
    tables: usize,
}

#[repr(C)]
struct BootServices {
    hdr: [u64; 3],
    raise_tpl: extern "efiapi" fn(usize) -> usize,
    restore_tpl: extern "efiapi" fn(usize),
    allocate_pages: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    free_pages: usize,
    get_memory_map: usize,
    allocate_pool: usize,
    free_pool: extern "efiapi" fn(usize) -> Status,
    create_event: extern "efiapi" fn(
        u32,
        usize,
        extern "efiapi" fn(usize, usize),
        usize,
        *mut usize,
    ) -> Status,
    set_timer: extern "efiapi" fn(usize, u32, u64) -> Status,
    wait_for_event: usize,
    signal_event: usize,
    close_event: extern "efiapi" fn(usize) -> Status,
    check_event: usize,
    install_protocol_interface: usize,
    reinstall_protocol_interface: usize,
    uninstall_protocol_interface: usize,
    handle_protocol: extern "efiapi" fn(usize, *const Guid, *mut usize) -> Status,
    reserved: usize,
    register_protocol_notify: usize,
    locate_handle: usize,
    locate_device_path: usize,
    install_configuration_table: usize,
    load_image: usize,
    start_image: usize,
    exit: usize,
    unload_image: usize,
    exit_boot_services: usize,
    get_next_monotonic_count: usize,
    stall: extern "efiapi" fn(usize) -> Status,
    set_watchdog_timer: extern "efiapi" fn(usize, u64, usize, usize) -> Status,
    connect_controller: usize,
    disconnect_controller: usize,
    open_protocol: usize,
    close_protocol: usize,
    open_protocol_information: usize,
    protocols_per_handle: usize,
    locate_handle_buffer:
        extern "efiapi" fn(u32, *const Guid, usize, *mut usize, *mut usize) -> Status,
    locate_protocol: extern "efiapi" fn(*const Guid, usize, *mut usize) -> Status,
}

#[repr(C)]
struct RuntimeServices {
    hdr: [u64; 3],
    get_time: usize,
    set_time: usize,
    get_wakeup_time: usize,
    set_wakeup_time: usize,
    set_virtual_address_map: usize,
    convert_pointer: usize,
    get_variable: usize,
    get_next_variable_name: usize,
    set_variable: usize,
    get_next_high_monotonic_count: usize,
    reset_system: extern "efiapi" fn(u32, Status, usize, usize),
}

#[repr(C)]
struct InputKey {
    scan: u16,
    ch: u16,
}

#[repr(C)]
struct TextIn {
    reset: extern "efiapi" fn(*mut TextIn, bool) -> Status,
    read_key: extern "efiapi" fn(*mut TextIn, *mut InputKey) -> Status,
    wait_for_key: usize,
}

#[repr(C)]
struct TextOut {
    reset: extern "efiapi" fn(*mut TextOut, bool) -> Status,
    output_string: extern "efiapi" fn(*mut TextOut, *const u16) -> Status,
    test_string: usize,
    query_mode: usize,
    set_mode: usize,
    set_attribute: usize,
    clear_screen: extern "efiapi" fn(*mut TextOut) -> Status,
    set_cursor_position: usize,
    enable_cursor: extern "efiapi" fn(*mut TextOut, bool) -> Status,
    mode: usize,
}

#[repr(C)]
struct ModeInfo {
    version: u32,
    width: u32,
    height: u32,
    format: u32,
    masks: [u32; 4],
    stride: u32,
}

#[repr(C)]
struct GopMode {
    max_mode: u32,
    mode: u32,
    info: *const ModeInfo,
    info_size: usize,
    fb_base: u64,
    fb_size: usize,
}

#[repr(C)]
struct Gop {
    query_mode: extern "efiapi" fn(*mut Gop, u32, *mut usize, *mut *const ModeInfo) -> Status,
    set_mode: extern "efiapi" fn(*mut Gop, u32) -> Status,
    blt: extern "efiapi" fn(
        *mut Gop,
        *mut u32,
        u32,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> Status,
    mode: *mut GopMode,
}

#[repr(C)]
struct LoadedImage {
    revision: u32,
    parent: usize,
    system_table: usize,
    device: usize,
    file_path: *const u8,
    reserved: usize,
    options_size: u32,
    options: *const u16,
    image_base: usize,
    image_size: u64,
    code_type: u32,
    data_type: u32,
    unload: usize,
}

#[repr(C)]
struct FileSystem {
    revision: u64,
    open_volume: extern "efiapi" fn(*mut FileSystem, *mut *mut File) -> Status,
}

#[repr(C)]
struct File {
    revision: u64,
    open: extern "efiapi" fn(*mut File, *mut *mut File, *const u16, u64, u64) -> Status,
    close: extern "efiapi" fn(*mut File) -> Status,
    delete: extern "efiapi" fn(*mut File) -> Status,
    read: extern "efiapi" fn(*mut File, *mut usize, *mut u8) -> Status,
    write: extern "efiapi" fn(*mut File, *mut usize, *const u8) -> Status,
    get_position: extern "efiapi" fn(*mut File, *mut u64) -> Status,
    set_position: extern "efiapi" fn(*mut File, u64) -> Status,
}

// ------------------------------------------------------------------ state

static mut ST: *mut SystemTable = 0 as *mut SystemTable;
static mut BS: *mut BootServices = 0 as *mut BootServices;
static mut ROOT: *mut File = 0 as *mut File;
/// Directory of the program on its volume, with a backslash at the end (UCS-2).
static mut DIR: [u16; 256] = [0; 256];
static mut DIR_N: usize = 0;
static mut LOG: [u8; 32768] = [0; 32768];
static mut LOG_N: usize = 0;
/// Start of the benchmark table in `LOG`, for BENCH.TXT.
static mut BENCH_AT: usize = 0;
/// Time stamp counter ticks per millisecond, and per block of audio.
static mut TSC_MS: f64 = 0.0;
static mut TSC_BLOCK: f64 = 0.0;
/// Time stamp at the start of playback: the clock without sound.
static mut T0: f64 = 0.0;
static mut OLD_TPL: usize = 0;
static mut EVENT: usize = 0;
static mut TICKS: u32 = 0;
static mut T_TICKS: f64 = 0.0;
static mut RUNNING: bool = false;
static mut HUNG: bool = false;
// options
static mut KEEP_MODE: bool = false; // /G
static mut LOW_RES: bool = false; // /L: 320 x 200 as in DOS
static mut NO_WC: bool = false; // /U: leave the framebuffer uncached
static mut POWER_OFF: bool = false; // /O: switch the PC off at the end (automatic tests)
static mut SHELL: bool = false; // started from the UEFI shell (with a command line)
static mut HELP: bool = false;
static mut SONG: [u8; 128] = [0; 128];
/// The shell's command line (UCS-2) and its length in characters.
static mut CMD: usize = 0;
static mut CMD_N: usize = 0;
static mut SONG_N: usize = 0;
// screen
static mut GOP: *mut Gop = 0 as *mut Gop;
static mut MODE0: u32 = 0; // the firmware's mode, restored at the end
static mut MODE_SET: bool = false;
static mut FB: usize = 0; // framebuffer, 0 = copy with Blt
static mut FB_BASE: u64 = 0; // its physical address (also with Blt)
static mut FMT: u32 = 0; // 0 = bytes R, G, B; else B, G, R
static mut STRIDE: usize = 0; // pixels per line of the framebuffer
static mut SCR_W: u32 = 0;
static mut SCR_H: u32 = 0;
static mut SCALE: usize = 1;
static mut OX: usize = 0;
static mut OY: usize = 0;
/// The frame on the screen, as the renderer drew it (RGBA).
static mut SHOWN: [u32; FB_PIXELS] = [0; FB_PIXELS];
/// First and last changed column of each line in the current frame (none: first > last).
static mut ROW_X0: [u32; MAX_H] = [0; MAX_H];
static mut ROW_X1: [u32; MAX_H] = [0; MAX_H];
/// Part of a line of the frame, enlarged.
static mut ROWBUF: [u32; MAX_LINE] = [0; MAX_LINE];
static mut NEXT_FRAME: f64 = 0.0;
/// The variable MTRR that makes the framebuffer write-combining (-1: none), and what it held.
static mut MTRR_SLOT: i32 = -1;
static mut MTRR_OLD: [u64; 2] = [0; 2];
/// The page attribute table before the program changed entry [`PAT_WC`] (if `PAT_SET`).
static mut PAT_OLD: u64 = 0;
static mut PAT_SET: bool = false;
/// Page table entries the program changed: address and old value, in the order of change.
static mut PT_SAVE: [u64; 2 * PT_SAVE_N] = [0; 2 * PT_SAVE_N];
static mut PT_N: usize = 0;
/// Most page table entries the program may change (64 MB of framebuffer in 4 KB pages).
const PT_SAVE_N: usize = 16 * 1024 + 64;
/// Page attribute table entry for write-combining: number 5 (PAT bit and PWT set in a page
/// table entry), write-through by default, which firmware leaves unused.
const PAT_WC: u64 = 5;
const PAT_MSR: u32 = 0x277;
// page table entries: physical address, present, write-through, cache disable, large page,
// the PAT bit in 4 KB and in 2 MB / 1 GB entries
const PT_ADDR: u64 = 0x000F_FFFF_FFFF_F000;
const PT_ADDR_1G: u64 = 0x000F_FFFF_C000_0000;
const PG_P: u64 = 1;
const PG_PWT: u64 = 8;
const PG_PCD: u64 = 16;
const PG_PS: u64 = 0x80;
const PG_PAT_4K: u64 = 0x80;
const PG_PAT_BIG: u64 = 0x1000;
const PG_NX: u64 = 0x8000_0000_0000_0000;
const MB2: u64 = 0x20_0000;

/// Largest enlargement of the picture.
const MAX_SCALE: usize = 8;
/// Most lines of a frame, and most pixels of a screen line.
const MAX_H: usize = 2048;
const MAX_LINE: usize = 8192;

// ------------------------------------------------------------------ for dos/play.rs, dos/hda.rs

fn log_byte(b: u32) {
    unsafe {
        if LOG_N + 1 < 32768 {
            LOG[LOG_N] = b as u8;
            LOG_N += 1;
        }
    }
}

/// Pointer for a physical address (the firmware maps memory one to one).
fn phys(p: u32) -> usize {
    p as usize
}

/// Waits `us` microseconds for dos/hda.rs, by the time stamp counter (port 80h, which DOS
/// uses, can be much faster in virtual machines).
unsafe fn udelay(us: u32) {
    let end = rt_tsc() + us as f64 * TSC_MS / 1000.0;
    while rt_tsc() < end {}
}

/// EFI_SIMPLE_POINTER_PROTOCOL: a mouse (or a touchpad that behaves like one).
#[repr(C)]
struct SimplePointer {
    reset: extern "efiapi" fn(*mut SimplePointer, u8) -> Status,
    get_state: extern "efiapi" fn(*mut SimplePointer, *mut PointerState) -> Status,
    wait_for_input: usize,
    mode: *const SimplePointerMode,
}

/// Counts per millimetre in x, y and z (the wheel; 0: no such axis), and which buttons exist.
#[repr(C)]
struct SimplePointerMode {
    res: [u64; 3],
    left: u8,
    right: u8,
}

/// Movement since the last call in counts (z: the wheel), and the buttons now.
#[repr(C)]
struct PointerState {
    dx: i32,
    dy: i32,
    dz: i32,
    left: u8,
    right: u8,
}

/// EFI_ABSOLUTE_POINTER_PROTOCOL: a touchscreen or a touchpad that reports positions.
#[repr(C)]
struct AbsolutePointer {
    reset: extern "efiapi" fn(*mut AbsolutePointer, u8) -> Status,
    get_state: extern "efiapi" fn(*mut AbsolutePointer, *mut AbsoluteState) -> Status,
    wait_for_input: usize,
    mode: *const AbsoluteMode,
}

#[repr(C)]
struct AbsoluteMode {
    min: [u64; 3],
    max: [u64; 3],
    attributes: u32,
}

/// Position, and the buttons (bit 0: touching, or the first button).
#[repr(C)]
struct AbsoluteState {
    x: u64,
    y: u64,
    z: u64,
    buttons: u32,
}

// Buffers mapped for the HD Audio controller through the firmware's PCI I/O protocol.
static mut DMA_IO: usize = 0; // its PCI I/O protocol, 0 if nothing is mapped
static mut DMA_MAP: usize = 0;
static mut DMA_HOST: usize = 0;
static mut DMA_PAGES: usize = 0;
static mut DMA_LOW: u32 = 0; // without PCI I/O: memory from alloc_low, for every controller

/// Memory for dos/hda.rs that the controller at `bus:dev.f` may reach by DMA: its address
/// for the processor and for the controller.
///
/// Newer PCs protect memory from devices already before the operating system starts
/// ("pre-boot DMA protection", with the IOMMU, VT-d at Intel): a device then reaches only
/// buffers that a driver has mapped for it with the firmware's PCI I/O protocol. So this asks
/// it for a common buffer of the controller (below 4 GB) and maps it. Buffers mapped for an
/// earlier controller are given back first. Without PCI I/O for the controller, or if the
/// firmware refuses, plain pages below 4 GB.
unsafe fn hda_memory(bus: u32, dev: u32, f: u32, bytes: u32) -> (u32, u32) {
    dma_free();
    let io = pci_io(bus, dev, f);
    if io != 0 {
        let p = io as *mut PciIo;
        let pages = (bytes as usize + 4095) / 4096;
        let mut host: usize = 0;
        let mut n = pages * 4096;
        let mut device: u64 = 0;
        let mut map: usize = 0;
        if ((*p).allocate_buffer)(p, 0, BOOT_SERVICES_DATA, pages, &mut host, 0) != 0 {
            log(b"no PCI I/O buffer, ");
        } else if ((*p).map)(p, PCI_IO_COMMON_BUFFER, host, &mut n, &mut device, &mut map) != 0 {
            log(b"no DMA mapping, ");
            ((*p).free_buffer)(p, pages, host);
        } else if n < bytes as usize
            || host as u64 + n as u64 > 0x1_0000_0000
            || device + n as u64 > 0x1_0000_0000
        {
            log(b"DMA mapping above 4 GB, ");
            ((*p).unmap)(p, map);
            ((*p).free_buffer)(p, pages, host);
        } else {
            ((*p).attributes)(p, PCI_IO_ATTR_ENABLE, PCI_IO_MEMORY_BUS_MASTER, 0);
            DMA_IO = p as usize;
            DMA_MAP = map;
            DMA_HOST = host;
            DMA_PAGES = pages;
            log(b"DMA through PCI I/O, ");
            return (host as u32, device as u32);
        }
    }
    if DMA_LOW == 0 {
        DMA_LOW = alloc_low(bytes as usize);
    }
    (DMA_LOW, DMA_LOW)
}

/// Gives the buffers mapped for a controller back to the firmware (its DMA has stopped).
unsafe fn dma_free() {
    if DMA_IO != 0 {
        let p = DMA_IO as *mut PciIo;
        ((*p).unmap)(p, DMA_MAP);
        ((*p).free_buffer)(p, DMA_PAGES, DMA_HOST);
        DMA_IO = 0;
    }
}

/// The firmware's PCI I/O protocol for the device at `bus:dev.f` (segment 0), or 0.
unsafe fn pci_io(bus: u32, dev: u32, f: u32) -> usize {
    let mut n: usize = 0;
    let mut handles: usize = 0;
    if ((*BS).locate_handle_buffer)(BY_PROTOCOL, &PCI_IO_GUID, 0, &mut n, &mut handles) != 0
        || handles == 0
    {
        return 0;
    }
    let mut found = 0;
    let mut i = 0;
    while i < n && found == 0 {
        let mut p: usize = 0;
        let h = *((handles + i * 8) as *const usize);
        if ((*BS).handle_protocol)(h, &PCI_IO_GUID, &mut p) == 0 && p != 0 {
            let io = p as *mut PciIo;
            let mut sg: usize = 9;
            let mut b: usize = 0;
            let mut d: usize = 0;
            let mut fu: usize = 0;
            if ((*io).get_location)(io, &mut sg, &mut b, &mut d, &mut fu) == 0
                && sg == 0
                && b == bus as usize
                && d == dev as usize
                && fu == f as usize
            {
                found = p;
            }
        }
        i += 1;
    }
    ((*BS).free_pool)(handles);
    found
}

/// Pointer for the HD Audio registers at physical address `hi`:`lo` (dos/hda.rs). The
/// firmware maps everything one to one, also above 4 GB, where laptops since about 2020 put
/// the registers of the chipset's devices. Above 4 GB the page tables are checked first
/// (with four levels): 0 if they do not map the address.
fn hda_registers(lo: u32, hi: u32) -> usize {
    let a = ((hi as u64) << 32) + lo as u64;
    unsafe {
        if hi != 0
            && rt_read_cr4() & (1 << 12) == 0
            && !pt_mapped(rt_read_cr3() & PT_ADDR, a, a + 0x4000)
        {
            return 0;
        }
    }
    a as usize
}

/// Keeps the timer event out while the main loop changes what it uses.
unsafe fn irq_disable() {
    OLD_TPL = ((*BS).raise_tpl)(TPL_CALLBACK);
}

unsafe fn irq_enable() {
    ((*BS).restore_tpl)(OLD_TPL);
}

// ------------------------------------------------------------------ mouse

/// Pointer devices polled (protocols), at most [`MICE_N`] of each kind.
const MICE_N: usize = 4;
static mut MICE: [usize; MICE_N] = [0; MICE_N];
static mut N_MICE: usize = 0;
static mut TOUCH: [usize; MICE_N] = [0; MICE_N];
static mut N_TOUCH: usize = 0;
/// Devices behind them (without the firmware's combined pointer on the console's handle).
static mut DEVICES: usize = 0;
/// Buttons held down: one bit per polled device (mice from bit 0, touch from bit 8).
static mut HELD: u32 = 0;
static mut CLICKS: u32 = 0;
/// For every polled mouse: screen pixels per count in x and y, wheel steps per count.
static mut MICE_F: [f64; 3 * MICE_N] = [1.0; 3 * MICE_N];
/// The mice come through the firmware's combined pointer (none had a handle of its own).
static mut MICE_COMBINED: bool = false;
/// The largest movement one call reported, in counts (for the log).
static mut STEP_MAX: i32 = 0;
/// Wheel movement not yet a whole step.
/// Wheel steps not yet turned into volume keys.
static mut WHEEL: i32 = 0;
static mut WHEEL_PART: f64 = 0.0;
/// The mouse pointer in frame pixels, the time stamp of its last movement, and where it is
/// on the screen (`CUR_ON`: drawn).
static mut CUR_X: f64 = 0.0;
static mut CUR_Y: f64 = 0.0;
static mut CUR_T: f64 = 0.0;
static mut CUR_ON: bool = false;
static mut CUR_SX: i32 = 0;
static mut CUR_SY: i32 = 0;
/// The pointer hides after this long without movement.
const CUR_HIDE_MS: f64 = 3000.0;
/// The arrow, 12 x 19 frame pixels, tip at the top left: X black, o white.
const CUR_W: i32 = 12;
const CUR_H: i32 = 19;
static CURSOR: &[u8; 228] = b"\
X...........\
XX..........\
XoX.........\
XooX........\
XoooX.......\
XooooX......\
XoooooX.....\
XooooooX....\
XoooooooX...\
XooooooooX..\
XoooooooooX.\
XooooooXXXXX\
XoooXooX....\
XooXXooX....\
XoX..XooX...\
XX...XooX...\
X.....XooX..\
......XooX..\
.......XX...";

/// Finds the firmware's pointer devices and writes them into the log. The program reads up to
/// four devices of each kind, each through its own protocol. The firmware usually also
/// combines all of them in one pointer on the console's input handle, including mice plugged
/// in later; that one it takes only if no device has a protocol of its own (yet), because it
/// converts every movement to its own resolution (see [`per_count`]).
unsafe fn mouse_init() {
    N_MICE = 0;
    N_TOUCH = 0;
    DEVICES = 0;
    let n = pointers(&SIMPLE_POINTER_GUID, true);
    let t = pointers(&ABSOLUTE_POINTER_GUID, false);
    let mut i = 0;
    while i < N_MICE {
        let p = MICE[i] as *mut SimplePointer;
        ((*p).reset)(p, 0);
        i += 1;
    }
    i = 0;
    while i < N_TOUCH {
        let p = TOUCH[i] as *mut AbsolutePointer;
        ((*p).reset)(p, 0);
        i += 1;
    }
    CUR_X = (FRAME_W / 2) as f64;
    CUR_Y = (FRAME_H / 2) as f64;
    if n + t == 0 {
        log(b"No pointer device from the firmware yet (mouse, touchpad, touchscreen)\r\n");
    } else {
        log(b"Pointer devices from the firmware: ");
        log_dec(n as u32);
        log(b" relative (mouse), ");
        log_dec(t as u32);
        log(b" absolute (touch)\r\n");
        CUR_T = rt_tsc(); // show the pointer for a moment
    }
    if N_MICE > 0 {
        if MICE_COMBINED {
            log(b"Mice through the combined pointer");
        } else {
            log(b"Mice one by one");
        }
        log(b", counts per mm ");
        i = 0;
        while i < N_MICE {
            let m = (*(MICE[i] as *mut SimplePointer)).mode;
            if i > 0 {
                log(b", ");
            }
            log_dec((*m).res[0] as u32);
            log(b"/");
            log_dec((*m).res[1] as u32);
            log(b"/");
            log_dec((*m).res[2] as u32);
            MICE_F[3 * i] = per_count((*m).res[0]);
            MICE_F[3 * i + 1] = per_count((*m).res[1]);
            MICE_F[3 * i + 2] = per_step((*m).res[2]);
            i += 1;
        }
        log(b" (x/y/wheel)\r\n");
    }
}

/// Screen pixels per count for an axis with `res` counts per millimetre. Devices report
/// what their sensor counted, with some small nominal resolution, and the program moves one
/// pixel per count, as operating systems do without acceleration. The combined pointer of
/// EDK2 (and of firmware built on it) reports 65536 counts per millimetre and multiplies
/// every device's movement by 65536 over the device's resolution: one count of a mouse at
/// resolution 8 becomes 8192. A resolution of 1024 or more is taken for such a conversion
/// and undone (as if the device had resolution 8).
fn per_count(res: u64) -> f64 {
    if res >= 1024 {
        8.0 / res as f64
    } else {
        1.0
    }
}

/// Wheel steps per count: one per count, but the combined pointer turns a step into 65536.
fn per_step(res: u64) -> f64 {
    if res >= 1024 {
        1.0 / res as f64
    } else {
        1.0
    }
}

/// Collects the protocols `guid` (simple pointer if `simple`, else absolute) into MICE or
/// TOUCH; returns how many devices offer it, not counting the combined one.
unsafe fn pointers(guid: *const Guid, simple: bool) -> usize {
    let mut n: usize = 0;
    let mut handles: usize = 0;
    if ((*BS).locate_handle_buffer)(BY_PROTOCOL, guid, 0, &mut n, &mut handles) != 0 || handles == 0
    {
        return 0;
    }
    let ci = (*ST).con_in_handle;
    let mut combined: usize = 0;
    if ((*BS).handle_protocol)(ci, guid, &mut combined) != 0 {
        combined = 0;
    }
    let mut devices = 0;
    let mut list = [0usize; MICE_N];
    let mut k: usize = 0;
    let mut i = 0;
    while i < n {
        let h = *((handles + i * 8) as *const usize);
        let mut p: usize = 0;
        if h != ci {
            devices += 1;
            if k < MICE_N && ((*BS).handle_protocol)(h, guid, &mut p) == 0 && p != 0 {
                list[k] = p;
                k += 1;
            }
        }
        i += 1;
    }
    ((*BS).free_pool)(handles);
    if k == 0 && combined != 0 {
        list[0] = combined;
        k = 1;
        if simple {
            MICE_COMBINED = true;
        }
    }
    i = 0;
    while i < k {
        if simple {
            MICE[i] = list[i];
        } else {
            TOUCH[i] = list[i];
        }
        i += 1;
    }
    if simple {
        N_MICE = k;
    } else {
        N_TOUCH = k;
    }
    DEVICES += devices;
    devices
}

/// Reads the pointer devices: moves the pointer (one screen pixel per count, as operating
/// systems do without acceleration), keeps wheel steps for [`next_key`] and returns a press
/// of the left button (or a touch) as frame column times 65536 plus row, else -1.
unsafe fn next_click() -> i32 {
    let mut click = false;
    let mut moved = false;
    let mut i = 0;
    while i < N_MICE {
        let p = MICE[i] as *mut SimplePointer;
        let mut st = PointerState {
            dx: 0,
            dy: 0,
            dz: 0,
            left: 0,
            right: 0,
        };
        if ((*p).get_state)(p, &mut st) == 0 {
            if st.dx != 0 || st.dy != 0 {
                CUR_X += st.dx as f64 * MICE_F[3 * i] / SCALE as f64;
                CUR_Y += st.dy as f64 * MICE_F[3 * i + 1] / SCALE as f64;
                moved = true;
                let a = if st.dx < 0 { 0 - st.dx } else { st.dx };
                let b = if st.dy < 0 { 0 - st.dy } else { st.dy };
                STEP_MAX = if a > STEP_MAX { a } else { STEP_MAX };
                STEP_MAX = if b > STEP_MAX { b } else { STEP_MAX };
            }
            if st.dz != 0 {
                WHEEL_PART += st.dz as f64 * MICE_F[3 * i + 2];
                while WHEEL_PART >= 1.0 {
                    WHEEL += 1;
                    WHEEL_PART -= 1.0;
                }
                while WHEEL_PART <= -1.0 {
                    WHEEL -= 1;
                    WHEEL_PART += 1.0;
                }
            }
            click = held(i, st.left != 0) || click;
        }
        i += 1;
    }
    i = 0;
    while i < N_TOUCH {
        let p = TOUCH[i] as *mut AbsolutePointer;
        let mut st = AbsoluteState {
            x: 0,
            y: 0,
            z: 0,
            buttons: 0,
        };
        if ((*p).get_state)(p, &mut st) == 0 {
            let m = (*p).mode;
            let wx = (*m).max[0] - (*m).min[0];
            let wy = (*m).max[1] - (*m).min[1];
            if wx > 0 && wy > 0 && st.x >= (*m).min[0] && st.y >= (*m).min[1] {
                // the touch area covers the whole screen
                let sx = (st.x - (*m).min[0]) as f64 * SCR_W as f64 / wx as f64;
                let sy = (st.y - (*m).min[1]) as f64 * SCR_H as f64 / wy as f64;
                CUR_X = (sx - OX as f64) / SCALE as f64;
                CUR_Y = (sy - OY as f64) / SCALE as f64;
                moved = true;
            }
            click = held(8 + i, st.buttons & 1 != 0) || click;
        }
        i += 1;
    }
    let w = FRAME_W as f64;
    let h = FRAME_H as f64;
    CUR_X = if CUR_X < 0.0 {
        0.0
    } else if CUR_X > w - 1.0 {
        w - 1.0
    } else {
        CUR_X
    };
    CUR_Y = if CUR_Y < 0.0 {
        0.0
    } else if CUR_Y > h - 1.0 {
        h - 1.0
    } else {
        CUR_Y
    };
    if moved || click {
        CUR_T = rt_tsc();
    }
    if !click {
        return -1;
    }
    CLICKS += 1;
    (CUR_X as i32) * 65536 + CUR_Y as i32
}

/// Notes the state of button `bit` (down or not); true when it has just gone down.
unsafe fn held(bit: usize, down: bool) -> bool {
    let m = 1u32 << bit as u32;
    let was = HELD & m != 0;
    HELD = if down {
        HELD | m
    } else {
        HELD & (0xFFFF_FFFF - m)
    };
    down && !was
}

/// Before the lines of a frame go to the screen: if the pointer moved, appeared or hid
/// (after [`CUR_HIDE_MS`] without movement, and while the benchmark measures), marks the
/// parts of the lines under its old and its new place as changed, so that [`show_row`]
/// draws them again, with the arrow over the frame.
unsafe fn cursor_rows(bench: u32) {
    let on = N_MICE + N_TOUCH > 0
        && CUR_T > 0.0
        && bench != 1
        && rt_tsc() - CUR_T < CUR_HIDE_MS * TSC_MS;
    let x = CUR_X as i32;
    let y = CUR_Y as i32;
    if on == CUR_ON && (!on || (x == CUR_SX && y == CUR_SY)) {
        return;
    }
    if CUR_ON {
        cursor_mark(CUR_SX, CUR_SY);
    }
    if on {
        cursor_mark(x, y);
    }
    CUR_ON = on;
    CUR_SX = x;
    CUR_SY = y;
}

/// Widens the changed part of the lines under an arrow at (x, y) so that it covers it.
unsafe fn cursor_mark(x: i32, y: i32) {
    let x1 = if x + CUR_W > FRAME_W {
        (FRAME_W - 1) as u32
    } else {
        (x + CUR_W - 1) as u32
    };
    let mut r = y;
    while r < y + CUR_H && r < FRAME_H {
        let i = r as usize;
        if ROW_X0[i] > ROW_X1[i] {
            ROW_X0[i] = x as u32;
            ROW_X1[i] = x1;
        } else {
            if (x as u32) < ROW_X0[i] {
                ROW_X0[i] = x as u32;
            }
            if x1 > ROW_X1[i] {
                ROW_X1[i] = x1;
            }
        }
        r += 1;
    }
}

/// The next key from the firmware as a set-1 make code (plus [`KEY_EXT`] for the arrows),
/// or -1. Steps of the mouse wheel come first, as the volume keys (+ on the keypad).
unsafe fn next_key() -> i32 {
    if WHEEL > 0 {
        WHEEL -= 1;
        return 0x4E;
    }
    if WHEEL < 0 {
        WHEEL += 1;
        return 0x4A;
    }
    let ci = (*ST).con_in;
    let mut k = InputKey { scan: 0, ch: 0 };
    if ((*ci).read_key)(ci, &mut k) != 0 {
        return -1;
    }
    key_code(k.scan as u32, k.ch as u32)
}

/// Set-1 code of a key the firmware reports as scan code `scan` (arrows, Escape) or
/// character `ch`. The + and - keys of a German keyboard arrive as ] and / when the firmware
/// assumes a US layout, which is where they sit there.
fn key_code(scan: u32, ch: u32) -> i32 {
    if scan == 0x17 || ch == 27 {
        return 0x01; // Escape
    }
    if scan >= 1 && scan <= 4 {
        let codes: [i32; 4] = [0x48, 0x50, 0x4D, 0x4B]; // up, down, right, left
        return codes[(scan - 1) as usize] + KEY_EXT;
    }
    let c = if ch >= 65 && ch <= 90 { ch + 32 } else { ch };
    let map: [u32; 30] = [
        32, 0x39, // space: pause
        98, 0x30, // b: benchmark
        115, 0x1F, // s: stop
        118, 0x2F, // v: next view
        51, 0x04, // 3: spectrum 2D/3D
        112, 0x19, // p: palette
        114, 0x13, // r: voxels coarse/fine
        102, 0x21, // f: view only
        43, 0x4E, // +: louder
        61, 0x0D, // =: louder (US layout)
        93, 0x1B, // ]: louder (German + on a US layout)
        45, 0x0C, // -: quieter
        47, 0x35, // /: quieter (German - on a US layout)
        42, 0x37, // * (not used)
        48, 0x0B, // 0 (not used)
    ];
    let mut i = 0;
    while i < 30 {
        if map[i] == c {
            return map[i + 1] as i32;
        }
        i += 2;
    }
    -1
}

/// Puts frame `fb` on the screen: finds in each line the part that changed since the last
/// frame (the time stamp after that is the first result), waits for the next 1/70 s in
/// normal play (second result: the time stamp after waiting) and writes those parts,
/// converted into the screen's pixel format. In between it looks at the sound, which the
/// firmware's timer event may serve too rarely.
unsafe fn present(fb: usize, frame: u32, bench: u32) -> (f64, f64, bool) {
    let _ = frame;
    poll_now();
    let w = FRAME_W as usize;
    let h = FRAME_H as usize;
    let mut y = 0;
    while y < h {
        let a = fb + y * w * 4;
        let b = (&raw mut SHOWN[y * w]) as usize;
        // first and last changed pixel, comparing two at a time from both ends
        let mut x0 = 0;
        while x0 + 2 <= w && *((a + x0 * 4) as *const u64) == *((b + x0 * 4) as *const u64) {
            x0 += 2;
        }
        while x0 < w && *((a + x0 * 4) as *const u32) == *((b + x0 * 4) as *const u32) {
            x0 += 1;
        }
        let mut x1 = w;
        if x0 < w {
            while x1 >= x0 + 2
                && *((a + x1 * 4 - 8) as *const u64) == *((b + x1 * 4 - 8) as *const u64)
            {
                x1 -= 2;
            }
            while *((a + x1 * 4 - 4) as *const u32) == *((b + x1 * 4 - 4) as *const u32) {
                x1 -= 1;
            }
            let mut x = x0;
            while x < x1 {
                *((b + x * 4) as *mut u32) = *((a + x * 4) as *const u32);
                x += 1;
            }
            ROW_X0[y] = x0 as u32;
            ROW_X1[y] = (x1 - 1) as u32;
        } else {
            ROW_X0[y] = 1;
            ROW_X1[y] = 0;
        }
        y += 1;
    }
    cursor_rows(bench);
    let c4 = tsc();
    let mut waited = false;
    if bench != 1 {
        // as DOS waits for the retrace: at most 70 frames per second
        let period = TSC_MS * (1000.0 / 70.0);
        let mut next_poll = 0.0;
        loop {
            let now = rt_tsc();
            if now >= NEXT_FRAME {
                break;
            }
            if now >= next_poll {
                poll_now();
                next_poll = now + TSC_MS * 0.5;
            }
        }
        let now = rt_tsc();
        NEXT_FRAME = if now - NEXT_FRAME > period {
            now + period
        } else {
            NEXT_FRAME + period
        };
        waited = true;
    }
    let c5 = tsc();
    y = 0;
    while y < h {
        if ROW_X0[y] <= ROW_X1[y] {
            show_row(y, ROW_X0[y] as usize, ROW_X1[y] as usize);
        }
        if y % 256 == 255 {
            poll_now(); // a whole Full HD frame is 8 MB: without write-combining 60 ms
        }
        y += 1;
    }
    poll_now();
    (c4, c5, waited)
}

/// Writes columns `x0..=x1` of line `y` of the frame to the screen, converted into its pixel
/// format and enlarged: with rt_copy32 (8-byte stores, also fast when the framebuffer is not
/// write-combining) or with the GOP's Blt.
unsafe fn show_row(y: usize, x0: usize, x1: usize) {
    let s = SCALE;
    let src = y * FRAME_W as usize;
    let n = (x1 - x0 + 1) * s;
    let mut o = 0;
    let mut x = x0;
    // the arrow's line here, if it is drawn on this line
    let cy = y as i32 - CUR_SY;
    let arrow = CUR_ON && cy >= 0 && cy < CUR_H;
    while x <= x1 {
        let c = SHOWN[src + x];
        let mut p = if FMT == 0 {
            c & 0x00FF_FFFF
        } else {
            ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
        };
        let cx = x as i32 - CUR_SX;
        if arrow && cx >= 0 && cx < CUR_W {
            let a = (*CURSOR)[(cy * CUR_W + cx) as usize];
            if a == b'X' {
                p = 0;
            } else if a == b'o' {
                p = 0x00FF_FFFF;
            }
        }
        let mut k = 0;
        while k < s {
            ROWBUF[o] = p;
            o += 1;
            k += 1;
        }
        x += 1;
    }
    let line = (&raw const ROWBUF[0]) as usize;
    let mut dy = 0;
    while dy < s {
        let ty = OY + y * s + dy;
        let tx = OX + x0 * s;
        if FB != 0 {
            rt_copy32(FB + (ty * STRIDE + tx) * 4, line, n);
        } else {
            ((*GOP).blt)(
                GOP,
                line as *mut u32,
                BLT_BUFFER_TO_VIDEO,
                0,
                0,
                tx,
                ty,
                n,
                1,
                n * 4,
            );
        }
        dy += 1;
    }
}

/// Frames of the current block that have passed without sound, from the time stamp
/// counter (with HD Audio the stream position counts, see `audio_ms`).
unsafe fn block_position() -> u32 {
    let b = (rt_tsc() - T0) / TSC_BLOCK - peek32(&raw const N_IRQ) as f64;
    if b <= 0.0 {
        0
    } else if b >= 1.0 {
        BLOCK - 1
    } else {
        (b * BLOCK as f64) as u32
    }
}

/// One volume key is one step.
unsafe fn volume_stride() -> u32 {
    1
}

/// Sets volume step `v` on the codec's amplifier; false if there is none.
unsafe fn volume_hw(v: u32) -> bool {
    HDA && hda_volume(v, VOL_MAX)
}

/// Start of the title line of the benchmark details.
fn details_title(t: &mut TextBuf) {
    t.s(b"UEFI DETAILS");
}

/// What the columns of the benchmark details mean.
fn details_legend() {
    log(b"IN: audio data and FFT, DRAW: Rust renderer, PAL: conversion into the\r\n");
    log(b"screen's pixel format, VGA: copy into the framebuffer, enlarged (timer\r\n");
    log(b"events included in all four), SND%: time in the timer event that mixes,\r\n");
    log(b"70HZ: frames per second as in normal play (at most 70 per second).\r\n");
    log(b"CUBE DRAW: the cube's DRAW split into the face textures, the Mandelbrot\r\n");
    log(b"face (computing and copying) and filling the cube on the screen.\r\n");
}

// ------------------------------------------------------------------ memory, console, files

/// `bytes` of zeroed memory below 4 GB (DMA buffers, the song); 0 if there is none.
unsafe fn alloc_low(bytes: usize) -> u32 {
    let mut a: u64 = 0xFFFF_FFFF;
    let pages = (bytes + 4095) / 4096;
    if ((*BS).allocate_pages)(ALLOCATE_MAX_ADDRESS, LOADER_DATA, pages, &mut a) != 0 {
        return 0;
    }
    let mut i = 0;
    while i < pages * 4096 {
        *((a as usize + i) as *mut u8) = 0;
        i += 1;
    }
    a as u32
}

/// Writes the messages to the firmware's text console.
unsafe fn print_log() {
    let co = (*ST).con_out;
    let mut buf = [0u16; 129];
    let mut i = 0;
    while i < LOG_N {
        let mut n = 0;
        while n < 128 && i < LOG_N {
            buf[n] = LOG[i] as u16;
            n += 1;
            i += 1;
        }
        buf[n] = 0;
        ((*co).output_string)(co, &raw const buf[0]);
    }
}

/// Opens the volume the program was loaded from and works out its directory there.
unsafe fn open_volume(image: usize) -> bool {
    let mut li: usize = 0;
    if ((*BS).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut li) != 0 || li == 0 {
        return false;
    }
    let li = &*(li as *const LoadedImage);
    CMD = li.options as usize;
    CMD_N = li.options_size as usize / 2;
    image_dir(li.file_path);
    let mut fs: usize = 0;
    if ((*BS).handle_protocol)(li.device, &FILE_SYSTEM_GUID, &mut fs) != 0 || fs == 0 {
        return false;
    }
    let fs = fs as *mut FileSystem;
    ((*fs).open_volume)(fs, &raw mut ROOT) == 0
}

/// The directory of the program from its device path (file path nodes, type 4 subtype 4,
/// e.g. \EFI\BOOT\BOOTX64.EFI), into `DIR`.
unsafe fn image_dir(dp: *const u8) {
    DIR_N = 0;
    let mut p = dp as usize;
    let mut nodes = 0;
    while p != 0 && nodes < 64 {
        let t = *(p as *const u8) as u32;
        let sub = *((p + 1) as *const u8) as u32;
        let len = *((p + 2) as *const u8) as usize | ((*((p + 3) as *const u8) as usize) << 8);
        if t == 0x7F || len < 4 {
            break;
        }
        if t == 4 && sub == 4 {
            let mut i = 0;
            while i < (len - 4) / 2 && DIR_N < 255 {
                let c = *((p + 4 + i * 2) as *const u8) as u32
                    | ((*((p + 5 + i * 2) as *const u8) as u32) << 8);
                if c == 0 {
                    break;
                }
                if i == 0 && c != 92 && DIR_N > 0 && DIR[DIR_N - 1] as u32 != 92 {
                    DIR[DIR_N] = 92;
                    DIR_N += 1;
                }
                DIR[DIR_N] = if c == 47 { 92 } else { c as u16 };
                DIR_N += 1;
                i += 1;
            }
        }
        p += len;
        nodes += 1;
    }
    // drop the file name
    while DIR_N > 0 && DIR[DIR_N - 1] as u32 != 92 {
        DIR_N -= 1;
    }
    if DIR_N == 0 {
        DIR[0] = 92;
        DIR_N = 1;
    }
}

/// `name` (ASCII, `n` bytes) as a path on the volume (UCS-2, ending in 0): as it is when
/// it starts with a backslash, else in the program's directory (`in_dir`) or the root.
unsafe fn make_path(out: &mut [u16; 512], name: usize, n: usize, in_dir: bool) {
    let mut k = 0;
    let first = if n > 0 {
        *(name as *const u8) as u32
    } else {
        0
    };
    if first != 92 && first != 47 {
        if in_dir {
            while k < DIR_N {
                out[k] = DIR[k];
                k += 1;
            }
        } else {
            out[0] = 92;
            k = 1;
        }
    }
    let mut i = 0;
    while i < n && k < 511 {
        let c = *((name + i) as *const u8) as u32;
        out[k] = if c == 47 { 92 } else { c as u16 };
        k += 1;
        i += 1;
    }
    out[k] = 0;
}

/// Reads file `name` (see [`make_path`]) into memory below 4 GB with a zero byte after it.
///
/// # Returns
/// Address and length, address 0 if it cannot be read.
unsafe fn read_file(name: usize, n: usize, in_dir: bool) -> (u32, usize) {
    if ROOT as usize == 0 {
        return (0, 0);
    }
    let mut path = [0u16; 512];
    make_path(&mut path, name, n, in_dir);
    let mut f: *mut File = 0 as *mut File;
    if ((*ROOT).open)(ROOT, &mut f, &raw const path[0], FILE_READ, 0) != 0 {
        return (0, 0);
    }
    let mut size: u64 = 0;
    ((*f).set_position)(f, 0xFFFF_FFFF_FFFF_FFFF);
    ((*f).get_position)(f, &mut size);
    ((*f).set_position)(f, 0);
    let len = size as usize;
    let a = if len < 0x1000_0000 {
        alloc_low(len + 1)
    } else {
        0
    };
    if a == 0 {
        ((*f).close)(f);
        return (0, 0);
    }
    let mut got = len;
    let ok = ((*f).read)(f, &mut got, a as usize as *mut u8) == 0 && got == len;
    ((*f).close)(f);
    if ok {
        (a, len)
    } else {
        (0, 0)
    }
}

/// Writes `len` bytes from `p` into file `name` in the program's directory (replacing it).
unsafe fn write_file<const N: usize>(name: &[u8; N], p: usize, len: usize) -> bool {
    if ROOT as usize == 0 {
        return false;
    }
    let mut path = [0u16; 512];
    make_path(&mut path, (&raw const name[0]) as usize, N, true);
    let mut f: *mut File = 0 as *mut File;
    if ((*ROOT).open)(ROOT, &mut f, &raw const path[0], FILE_RW_CREATE, 0) == 0 {
        ((*f).delete)(f); // the old one may be longer: write a new file
    }
    if ((*ROOT).open)(ROOT, &mut f, &raw const path[0], FILE_RW_CREATE, 0) != 0 {
        return false;
    }
    let mut n = len;
    let ok = ((*f).write)(f, &mut n, p as *const u8) == 0;
    ((*f).close)(f);
    ok
}

// ------------------------------------------------------------------ options

/// Takes options from the command line of the UEFI shell (UCS-2, `n` characters); ignored
/// if they are not text (a boot entry may carry binary data there).
unsafe fn options_from_ucs2(p: usize, n: usize) {
    if p == 0 {
        return;
    }
    let mut buf = [0u8; 512];
    let mut k = 0;
    let mut i = 0;
    while i < n && k < 511 {
        let c = *((p + i * 2) as *const u16) as u32;
        if c == 0 {
            break;
        }
        if c != 9 && (c < 32 || c > 126) {
            return;
        }
        buf[k] = c as u8;
        k += 1;
        i += 1;
    }
    parse_options((&raw const buf[0]) as usize, k, true);
}

/// Reads the options of `n` bytes from `p`: /B benchmark, /G keep the screen mode, /L 320 x
/// 200, /N no sound, /U framebuffer uncached, /? help; for automatic tests /T<n> (quit after n s), /B<n> (benchmark with n s
/// per scene, then quit) and /O (switch off at the end). Another word is the song; on the
/// shell's command line (`cmd`) the first word is the program itself.
unsafe fn parse_options(p: usize, n: usize, cmd: bool) {
    let mut i = 0;
    let mut word = 0;
    while i < n {
        while i < n && separator(*((p + i) as *const u8) as u32) {
            i += 1;
        }
        let s = i;
        while i < n && !separator(*((p + i) as *const u8) as u32) {
            i += 1;
        }
        if s == i {
            break;
        }
        let c = *((p + s) as *const u8) as u32;
        if cmd && word == 0 && ends_with_efi(p + s, i - s) {
            SHELL = true;
        } else if (c == 47 || c == 45) && i - s >= 2 {
            let o = *((p + s + 1) as *const u8) as u32 & 0xDF;
            let num = number(p + s + 2, i - s - 2);
            if o == 66 {
                // B
                if num > 0 {
                    BENCH_SECS = num as f64;
                    BENCH_QUIT = true;
                } else {
                    BENCH_SECS = 15.0;
                }
            } else if o == 84 && num > 0 {
                QUIT_MS = num as f64 * 1000.0; // T
            } else if o == 78 {
                SILENT = true; // N
            } else if o == 71 {
                KEEP_MODE = true; // G
            } else if o == 76 {
                LOW_RES = true; // L
            } else if o == 85 {
                NO_WC = true; // U
            } else if o == 79 {
                POWER_OFF = true; // O
            } else {
                HELP = true;
            }
        } else {
            SONG_N = 0;
            while SONG_N < 127 && s + SONG_N < i {
                SONG[SONG_N] = *((p + s + SONG_N) as *const u8);
                SONG_N += 1;
            }
        }
        word += 1;
    }
}

/// Spaces, line ends and bytes beyond ASCII (such as the mark some editors put at the start
/// of a UTF-8 file) separate the words of the options.
fn separator(c: u32) -> bool {
    c <= 32 || c > 126
}

/// True if the word of `n` bytes at `p` ends with .EFI (any case).
unsafe fn ends_with_efi(p: usize, n: usize) -> bool {
    if n < 4 {
        return false;
    }
    let e = [46u32, 69, 70, 73];
    let mut i = 0;
    while i < 4 {
        let c = *((p + n - 4 + i) as *const u8) as u32;
        let up = if c >= 97 && c <= 122 { c - 32 } else { c };
        if up != e[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The decimal number of `n` digits at `p` (0 if there is none).
unsafe fn number(p: usize, n: usize) -> u32 {
    let mut v = 0;
    let mut i = 0;
    while i < n && i < 6 {
        let c = *((p + i) as *const u8) as u32;
        if c < 48 || c > 57 {
            break;
        }
        v = v * 10 + c - 48;
        i += 1;
    }
    v
}

unsafe fn help() {
    log(b"BOOTX64.EFI [options] [FILE.MOD]   (from the UEFI shell; or options and song\r\n");
    log(b"in RTRACK.CFG next to the program; without a song NEON.MOD)\r\n");
    log(b"  /B  benchmark: every view for 15 s, then a table (also in BENCH.TXT)\r\n");
    log(b"  /G  keep the firmware's screen mode (often the screen's own resolution)\r\n");
    log(b"  /L  320 x 200 as in the DOS edition, enlarged\r\n");
    log(b"  /N  no sound (the processor's time stamp counter runs the clock)\r\n");
    log(b"  /U  leave the framebuffer uncached (no write-combining)\r\n");
    log(b"  /?  this help\r\n");
}

// ------------------------------------------------------------------ screen

/// Finds the Graphics Output Protocol, chooses and sets the screen mode, the size of the
/// frames and their enlargement, clears the screen and makes the framebuffer
/// write-combining.
unsafe fn screen_init() -> bool {
    let mut g: usize = 0;
    if ((*BS).locate_protocol)(&GOP_GUID, 0, &mut g) != 0 || g == 0 {
        log(b"No graphics output (the firmware has no GOP).\r\n");
        return false;
    }
    GOP = g as *mut Gop;
    let m = (*GOP).mode;
    MODE0 = (*m).mode;
    let best = if KEEP_MODE { MODE0 } else { choose_mode() };
    if best != MODE0 {
        if ((*GOP).set_mode)(GOP, best) == 0 {
            MODE_SET = true;
        } else {
            log(b"Screen mode ");
            log_dec(best);
            log(b" cannot be set.\r\n");
        }
    }
    let info = (*m).info;
    SCR_W = (*info).width;
    SCR_H = (*info).height;
    STRIDE = (*info).stride as usize;
    FMT = (*info).format;
    FB_BASE = (*m).fb_base;
    FB = if FMT <= 1 { FB_BASE as usize } else { 0 };
    let (sw, sh) = (SCR_W as usize, SCR_H as usize);
    if LOW_RES {
        // 320 x 200 as in DOS, enlarged as far as it fits
        let sx = sw / 320;
        let sy = sh / 200;
        SCALE = if sx < sy { sx } else { sy };
        if SCALE > MAX_SCALE {
            SCALE = MAX_SCALE;
        }
        FRAME_W = 320;
        FRAME_H = 200;
        FRAME_CSS = 0.5;
    } else {
        // the screen's own size, or a half, a third ... of it if the renderer cannot fill it
        SCALE = 1;
        while SCALE < MAX_SCALE
            && (sw / SCALE > MAXW || (sw / SCALE) * (sh / SCALE) > FB_PIXELS || sh / SCALE > MAX_H)
        {
            SCALE += 1;
        }
        FRAME_W = (sw / SCALE) as i32;
        FRAME_H = (sh / SCALE) as i32;
        // text as in a browser at 100 % on a Full HD screen
        let css = FRAME_H as f64 / 1080.0;
        FRAME_CSS = if css < 0.5 { 0.5 } else { css };
    }
    if SCALE < 1 || FRAME_W < 320 || FRAME_H < 200 || sw > MAX_LINE {
        log(b"The screen is smaller than 320 x 200 or wider than 8192.\r\n");
        screen_done();
        return false;
    }
    OX = (sw - FRAME_W as usize * SCALE) / 2;
    OY = (sh - FRAME_H as usize * SCALE) / 2;
    if FB == 0 {
        FMT = 1; // Blt takes bytes B, G, R
    }
    let mut black = 0u32;
    ((*GOP).blt)(GOP, &mut black, BLT_VIDEO_FILL, 0, 0, 0, 0, sw, sh, 0);
    let mut i = 0;
    while i < FRAME_W as usize * FRAME_H as usize {
        SHOWN[i] = 0; // matches no pixel (alpha 0): the first frame is drawn completely
        i += 1;
    }
    log(b"Screen ");
    log_dec(SCR_W);
    log(b" x ");
    log_dec(SCR_H);
    log(b" (mode ");
    log_dec((*m).mode);
    log(b" of ");
    log_dec((*m).max_mode);
    log(b"), picture ");
    log_dec(FRAME_W as u32);
    log(b" x ");
    log_dec(FRAME_H as u32);
    log(b" enlarged ");
    log_dec(SCALE as u32);
    log(b" times, ");
    if FB != 0 {
        log(b"framebuffer at ");
        log_hex((FB_BASE >> 32) as u32, 8);
        log_hex(FB_BASE as u32, 8);
    } else {
        log(b"copied with Blt");
    }
    log(b"\r\n");
    framebuffer_wc();
    true
}

/// The screen mode to use: 1920 x 1080 if the firmware has it, else the largest mode the
/// renderer can fill (at most [`MAXW`] wide and [`FB_PIXELS`] pixels); with /L the smallest
/// mode of at least 640 x 400, the least to copy for 320 x 200 enlarged twice.
unsafe fn choose_mode() -> u32 {
    let m = (*GOP).mode;
    let mut best = MODE0;
    let mut best_px = 0u64;
    let mut full_hd = false;
    let mut i = 0;
    while i < (*m).max_mode {
        let mut size = 0usize;
        let mut info: *const ModeInfo = 0 as *const ModeInfo;
        if ((*GOP).query_mode)(GOP, i, &mut size, &mut info) == 0 && info as usize != 0 {
            let w = (*info).width as u64;
            let h = (*info).height as u64;
            if LOW_RES {
                if w >= 640 && h >= 400 && (best_px == 0 || w * h < best_px) {
                    best = i;
                    best_px = w * h;
                }
            } else if w == 1920 && h == 1080 {
                best = i;
                full_hd = true;
            } else if !full_hd
                && w <= MAXW as u64
                && w * h <= FB_PIXELS as u64
                && h <= MAX_H as u64
                && w * h > best_px
            {
                best = i;
                best_px = w * h;
            }
            ((*BS).free_pool)(info as usize);
        }
        i += 1;
    }
    best
}

/// Makes the framebuffer write-combining, so that writes to it are collected into bursts
/// instead of going out one by one: the firmware leaves it uncached, where a Full HD frame
/// (8 MB) took 46 ms on the Haswell. First through the page attributes ([`framebuffer_wc_pat`]),
/// as operating systems do, else with a free MTRR ([`framebuffer_wc_mtrr`]).
unsafe fn framebuffer_wc() {
    if FB == 0 {
        return;
    }
    if NO_WC {
        log(b"Framebuffer uncached (/U).\r\n");
        return;
    }
    let why = framebuffer_wc_pat();
    if why == 0 {
        log(b"Framebuffer write-combining (page attributes, ");
        let bytes = (STRIDE * SCR_H as usize * 4) as u64;
        log_dec(((bytes + MB2 - 1) / MB2 * 2) as u32);
        log(b" MB)\r\n");
        return;
    }
    log(b"Page attributes not changed (");
    if why == 1 {
        log(b"no PAT");
    } else if why == 2 {
        log(b"5-level paging");
    } else if why == 3 {
        log(b"framebuffer over 64 MB");
    } else {
        log(b"page tables as not expected");
    }
    log(b").\r\n");
    framebuffer_wc_mtrr();
}

/// Write-combining through the page attributes. The page attribute table (PAT) of the
/// processor gives each page one of eight memory types, chosen by three bits of its page table
/// entry; write-combining there wins over uncached in the MTRRs. Entry [`PAT_WC`] of the table
/// becomes write-combining, and the page table entries of the framebuffer (rounded to 2 MB,
/// which stays inside its memory window) point to it. A 1 GB page around it is first split into
/// 2 MB pages with the same attributes, so that the registers of other devices in the same
/// gigabyte stay uncached. Every change is remembered; [`wc_undo`] reverses them.
///
/// # Returns
/// 0 if done, else why not: 1 no PAT, 2 five-level paging, 3 framebuffer too large, 4 page
/// tables as not expected (or no memory).
unsafe fn framebuffer_wc_pat() -> u32 {
    let mut r = [0u32; 4];
    rt_cpuid(1, &raw mut r[0]);
    if r[3] & (1 << 16) == 0 {
        return 1;
    }
    if rt_read_cr4() & (1 << 12) != 0 {
        return 2;
    }
    let start = FB_BASE - FB_BASE % MB2;
    let end = FB_BASE + (STRIDE * SCR_H as usize * 4) as u64;
    if end - start > 32 * MB2 {
        return 3;
    }
    let root = rt_read_cr3() & PT_ADDR;
    if !pt_mapped(root, start, end) {
        return 4;
    }
    PAT_OLD = rt_rdmsr(PAT_MSR);
    let shift = PAT_WC * 8;
    rt_pat_write(PAT_OLD - (PAT_OLD & (0xFF << shift)) + (1 << shift));
    PAT_SET = true;
    let mut c = start;
    while c < end {
        let v4 = *(((root + ((c >> 39) & 511) * 8) as usize) as *const u64);
        if v4 & PG_P == 0 {
            wc_undo();
            return 4;
        }
        let e3 = ((v4 & PT_ADDR) + ((c >> 30) & 511) * 8) as usize;
        let mut v3 = *(e3 as *const u64);
        if v3 & PG_P == 0 {
            wc_undo();
            return 4;
        }
        if v3 & PG_PS != 0 {
            // a 1 GB page: 512 pages of 2 MB with its attributes (bit 7 stays the large page
            // bit, bit 12 the PAT bit) in a new table
            let pd = alloc_low(4096) as u64;
            if pd == 0 {
                wc_undo();
                return 4;
            }
            let base = v3 & PT_ADDR_1G;
            let flags = v3 - base;
            let mut i = 0;
            while i < 512 {
                *((pd + i * 8) as usize as *mut u64) = flags + base + i * MB2;
                i += 1;
            }
            let link = pd | (v3 & (PG_P | 2 | 4 | 0x20)) | (v3 & PG_NX);
            if !pt_set(e3, link) {
                wc_undo();
                return 4;
            }
            v3 = link;
        }
        let e2 = ((v3 & PT_ADDR) + ((c >> 21) & 511) * 8) as usize;
        let v2 = *(e2 as *const u64);
        if v2 & PG_P == 0 {
            wc_undo();
            return 4;
        }
        if v2 & PG_PS != 0 {
            if !pt_set(e2, wc_entry(v2, PG_PAT_BIG)) {
                wc_undo();
                return 4;
            }
        } else {
            let pt = v2 & PT_ADDR;
            let mut i = 0;
            while i < 512 {
                let e1 = (pt + i * 8) as usize;
                let v1 = *(e1 as *const u64);
                if v1 & PG_P != 0 && !pt_set(e1, wc_entry(v1, PG_PAT_4K)) {
                    wc_undo();
                    return 4;
                }
                i += 1;
            }
        }
        c += MB2;
    }
    rt_flush_tlb();
    0
}

/// True if the page tables from `root` map every 2 MB from `start` to `end` (all levels down
/// to a 1 GB or 2 MB page or a table of 4 KB pages present).
unsafe fn pt_mapped(root: u64, start: u64, end: u64) -> bool {
    let mut c = start;
    while c < end {
        let v4 = *(((root + ((c >> 39) & 511) * 8) as usize) as *const u64);
        if v4 & PG_P == 0 {
            return false;
        }
        let v3 = *((((v4 & PT_ADDR) + ((c >> 30) & 511) * 8) as usize) as *const u64);
        if v3 & PG_P == 0 {
            return false;
        }
        if v3 & PG_PS == 0 {
            let v2 = *((((v3 & PT_ADDR) + ((c >> 21) & 511) * 8) as usize) as *const u64);
            if v2 & PG_P == 0 {
                return false;
            }
        }
        c += MB2;
    }
    true
}

/// Page table entry `e` pointing to PAT entry [`PAT_WC`] (PAT bit `pat`, PWT, no PCD).
fn wc_entry(e: u64, pat: u64) -> u64 {
    (e - (e & (PG_PWT | PG_PCD | pat))) | PG_PWT | pat
}

/// Writes page table entry `addr` and remembers its old value; false if the list is full.
unsafe fn pt_set(addr: usize, v: u64) -> bool {
    if PT_N >= PT_SAVE_N {
        return false;
    }
    PT_SAVE[2 * PT_N] = addr as u64;
    PT_SAVE[2 * PT_N + 1] = *(addr as *const u64);
    PT_N += 1;
    rt_write_pt(addr, v);
    true
}

/// Puts the page table entries and the page attribute table back as they were.
unsafe fn wc_undo() {
    while PT_N > 0 {
        PT_N -= 1;
        rt_write_pt(PT_SAVE[2 * PT_N] as usize, PT_SAVE[2 * PT_N + 1]);
    }
    rt_flush_tlb();
    if PAT_SET {
        rt_pat_write(PAT_OLD);
        PAT_SET = false;
    }
}

/// The second way to write-combining: a free variable MTRR of the processor. The range must
/// be a power of two aligned to its size, and no other MTRR may cover it (overlapping MTRRs of
/// type uncached and write-combining make it uncached). [`screen_done`] puts the MTRR back.
unsafe fn framebuffer_wc_mtrr() {
    let mut r = [0u32; 4];
    rt_cpuid(1, &raw mut r[0]);
    let cap = if r[3] & (1 << 12) != 0 {
        rt_rdmsr(0xFE)
    } else {
        0
    };
    if cap & 0x400 == 0 {
        log(b"Framebuffer uncached (the processor has no write-combining MTRR).\r\n");
        return;
    }
    let n = (cap & 0xFF) as u32;
    rt_cpuid(0x8000_0000, &raw mut r[0]);
    let mut bits = 36u32;
    if r[0] >= 0x8000_0008 {
        rt_cpuid(0x8000_0008, &raw mut r[0]);
        bits = r[0] & 0xFF;
    }
    let top = 1u64 << (bits as u64);
    let bytes = (STRIDE * SCR_H as usize * 4) as u64;
    let mut size = 4096u64;
    while size < bytes {
        size = size * 2;
    }
    if FB_BASE % size != 0 || FB_BASE + size > top {
        log(b"Framebuffer uncached (not aligned for an MTRR).\r\n");
        return;
    }
    let mask = top - size;
    let mut free = n;
    let mut i = 0;
    while i < n {
        let b = rt_rdmsr(0x200 + 2 * i);
        let mk = rt_rdmsr(0x201 + 2 * i);
        if mk & 0x800 == 0 {
            if free == n {
                free = i;
            }
        } else {
            // two aligned ranges overlap if their bases agree on the bits of the larger one
            let both = mk & mask & (top - 4096);
            if b & both == FB_BASE & both {
                if b & 0xFF == 1 {
                    log(b"Framebuffer write-combining (by the firmware).\r\n");
                } else {
                    log(b"Framebuffer uncached (MTRR ");
                    log_dec(i);
                    log(b" of type ");
                    log_dec((b & 0xFF) as u32);
                    log(b" covers it).\r\n");
                }
                return;
            }
        }
        i += 1;
    }
    if free == n {
        log(b"Framebuffer uncached (no free MTRR).\r\n");
        return;
    }
    MTRR_OLD = [rt_rdmsr(0x200 + 2 * free), rt_rdmsr(0x201 + 2 * free)];
    MTRR_SLOT = free as i32;
    rt_mtrr_write(free, FB_BASE | 1, mask | 0x800);
    log(b"Framebuffer write-combining (MTRR ");
    log_dec(free);
    log(b", ");
    log_dec((size >> 20) as u32);
    log(b" MB)\r\n");
}

/// Gives the firmware its page attributes, MTRR and screen mode back and clears the text
/// console.
unsafe fn screen_done() {
    wc_undo();
    if MTRR_SLOT >= 0 {
        rt_mtrr_write(MTRR_SLOT as u32, MTRR_OLD[0], MTRR_OLD[1]);
        MTRR_SLOT = -1;
    }
    if MODE_SET {
        ((*GOP).set_mode)(GOP, MODE0);
        MODE_SET = false;
    }
    let co = (*ST).con_out;
    ((*co).clear_screen)(co);
}

// ------------------------------------------------------------------ sound and clock

/// The timer event (at TPL_CALLBACK): mixes the blocks that are due, like timer 0 in DOS.
extern "efiapi" fn tick(_event: usize, _ctx: usize) {
    unsafe {
        TICKS += 1;
        if RUNNING {
            poll();
        }
    }
}

/// Mixes the blocks that are due: with HD Audio those the stream has left, without sound as
/// many as the time stamp counter says. Runs at TPL_CALLBACK (timer event or [`poll_now`]).
unsafe fn poll() {
    let mut hang = false;
    let mut n = 0;
    if HDA {
        while n < HDA_BLOCKS && hda_block_left(NEXT_BLOCK) {
            if block_done() {
                hang = true;
            }
            n += 1;
        }
    } else {
        let due = ((rt_tsc() - T0) / TSC_BLOCK) as u32;
        while N_IRQ < due && n < 8 {
            if block_done() {
                hang = true;
            }
            n += 1;
        }
    }
    if hang {
        RUNNING = false;
        HUNG = true;
        hda_stop();
    }
}

/// [`poll`] from the main loop, with the timer event held back meanwhile.
unsafe fn poll_now() {
    if !RUNNING {
        return;
    }
    let old = ((*BS).raise_tpl)(TPL_CALLBACK);
    poll();
    ((*BS).restore_tpl)(old);
}

/// Starts playback: the whole buffer mixed ahead, the stream running (if there is sound),
/// then the timer event every 2 ms (or as often as the firmware's timer allows).
unsafe fn timer_start() -> bool {
    let mut b = 0;
    while b < OUT.blocks {
        fill_block(b, b);
        b += 1;
    }
    NEXT_BLOCK = 0;
    if HDA && !hda_start() {
        log(b"Playing without sound.\r\n");
        SILENT = true;
    }
    TSC_BLOCK = TSC_MS * 1000.0 * BLOCK as f64 / OUT.rate as f64;
    T0 = rt_tsc();
    NEXT_FRAME = T0;
    if ((*BS).create_event)(EVT_TIMER_NOTIFY, TPL_CALLBACK, tick, 0, &raw mut EVENT) != 0 {
        log(b"The firmware has no timer event.\r\n");
        return false;
    }
    RUNNING = true;
    T_TICKS = rt_tsc();
    ((*BS).set_timer)(EVENT, TIMER_PERIODIC, 20_000);
    true
}

/// Stops the timer event and the sound.
unsafe fn sound_stop() {
    RUNNING = false;
    if EVENT != 0 {
        ((*BS).set_timer)(EVENT, TIMER_CANCEL, 0);
        ((*BS).close_event)(EVENT);
        EVENT = 0;
    }
    hda_stop();
}

/// Clock rate of the time stamp counter, measured against the firmware's Stall (20 ms).
unsafe fn measure_tsc() {
    let t = rt_tsc();
    ((*BS).stall)(20_000);
    TSC_MS = (rt_tsc() - t) / 20.0;
    if TSC_MS < 1000.0 {
        TSC_MS = 1000.0; // keeps the arithmetic sane if Stall does not wait
    }
}

// ------------------------------------------------------------------ entry point

/// The program, started by the firmware (boot menu, or the UEFI shell).
#[no_mangle]
pub extern "efiapi" fn efi_main(image: usize, st: usize) -> Status {
    unsafe {
        ST = st as *mut SystemTable;
        BS = (*ST).boot;
        HAS_TSC = true;
        log(b"RUSTRACKER for UEFI\r\n");
        ((*BS).set_watchdog_timer)(0, 0, 0, 0); // else the firmware resets after 5 minutes
        measure_tsc();
        if !open_volume(image) {
            log(b"The volume of the program cannot be read.\r\n");
        }
        // options: RTRACK.CFG next to the program first, then the shell's command line
        let cfg = b"RTRACK.CFG";
        let (c, cn) = read_file((&raw const cfg[0]) as usize, 10, true);
        if c != 0 {
            parse_options(phys(c), cn, false);
        }
        options_from_ucs2(CMD, CMD_N);
        if HELP {
            help();
            return finish(0);
        }
        // the song: as given, else NEON.MOD next to the program or in the root
        let (mut m, mut mn) = (0u32, 0usize);
        if SONG_N > 0 {
            let r = read_file((&raw const SONG[0]) as usize, SONG_N, true);
            m = r.0;
            mn = r.1;
        } else {
            let neon = b"NEON.MOD";
            let r = read_file((&raw const neon[0]) as usize, 8, true);
            m = r.0;
            mn = r.1;
            if m == 0 {
                let r = read_file((&raw const neon[0]) as usize, 8, false);
                m = r.0;
                mn = r.1;
            }
        }
        if m == 0 {
            log(b"The song cannot be read (");
            if SONG_N > 0 {
                let mut i = 0;
                while i < SONG_N {
                    log_byte(SONG[i] as u32);
                    i += 1;
                }
            } else {
                log(b"NEON.MOD");
            }
            log(b").\r\n");
            return finish(3);
        }
        log(b"CPU ");
        log_dec((TSC_MS / 1000.0 + 0.5) as u32);
        log(b" MHz, song ");
        log_dec(mn as u32);
        log(b" bytes\r\n");
        if !SILENT {
            VOLUME = VOL_HDA;
            if hda_init(VOLUME, VOL_MAX) {
                log(b"Volume (keys + and -): ");
                if hda_volume(VOLUME, VOL_MAX) {
                    log(b"amplifier of the codec\r\n");
                } else {
                    VOL_GAIN = VOL_GAINS[VOLUME as usize];
                    log(b"in the mixing\r\n");
                }
            } else {
                log(b"Playing without sound.\r\n");
                SILENT = true;
            }
        }
        if HDA {
            let (rate, buf, bytes) = hda_buffer();
            OUT = Out {
                rate,
                sixteen: true,
                buf,
                block_bytes: bytes,
                blocks: HDA_BLOCKS,
            };
        } else {
            VOLUME = VOL_MAX;
            VOL_GAIN = 1024;
            OUT = Out {
                rate: 44100,
                sixteen: true,
                buf: alloc_low(2 * BLOCK as usize * 4),
                block_bytes: BLOCK * 4,
                blocks: 2,
            };
        }
        if OUT.buf == 0 {
            log(b"No memory for the sound buffer.\r\n");
            return finish(4);
        }
        if mp_load_ptr(phys(m) as *const u8, mn, OUT.rate as f32) <= 0 {
            log(b"Could not read the MOD file.\r\n");
            hda_stop();
            return finish(3);
        }
        if HDA {
            log(b"HD Audio, ");
            log_dec(HDA_BLOCKS);
            log(b" blocks, a timer event polls the stream, ");
        } else {
            log(b"No sound: the time stamp counter runs the clock, ");
        }
        log_dec(OUT.rate);
        log(b" Hz\r\n");
        if !screen_init() {
            hda_stop();
            return finish(6);
        }
        mouse_init();
        let co = (*ST).con_out;
        ((*co).enable_cursor)(co, false);
        vis_set_views(0x7F); // all views: today's PCs are fast enough
        vis_event(2);
        vis_set_playing(1);
        if BENCH_SECS > 0.0 {
            vis_bench_start(BENCH_SECS);
        }
        let hda = HDA;
        let ok = timer_start() && main_loop();
        let secs = (rt_tsc() - T_TICKS) / (TSC_MS * 1000.0);
        sound_stop();
        screen_done();
        if HUNG {
            log(b"The main loop has not finished a frame for 30 seconds.\r\n");
        }
        if !ok {
            if hda {
                log(b"The HD Audio stream does not move.\r\n");
            } else {
                log(b"The firmware's timer event has not come once.\r\n");
            }
            return finish(5);
        }
        log(b"Stopped after ");
        log_dec(N_IRQ);
        if hda {
            log(b" blocks (HD Audio), ");
        } else {
            log(b" blocks (timer event), ");
        }
        log(b"timer event ");
        log_dec(if secs > 0.0 {
            (TICKS as f64 / secs + 0.5) as u32
        } else {
            0
        });
        log(b" times per second.\r\n");
        if N_MICE + N_TOUCH > 0 {
            log(b"Mouse: ");
            log_dec(CLICKS);
            if CLICKS == 1 {
                log(b" click, largest step ");
            } else {
                log(b" clicks, largest step ");
            }
            log_dec(STEP_MAX as u32);
            log(b" counts.\r\n");
        }
        log_bench();
        log(b"Bye!\r\n");
        finish(0)
    }
}

/// Appends the table of the last benchmark (if any) and its details to the messages and
/// writes them to BENCH.TXT.
unsafe fn log_bench() {
    let n = vis_bench_len() as usize;
    if n == 0 {
        return;
    }
    log(b"\r\n");
    BENCH_AT = LOG_N;
    let p = vis_bench_text() as usize;
    let mut i = 0;
    while i < n {
        log_byte(*((p + i) as *const u8) as u32);
        i += 1;
    }
    log_details();
    let start = BENCH_AT;
    let ok = write_file(
        b"BENCH.TXT",
        (&raw const LOG[start]) as usize,
        LOG_N - start,
    );
    if ok {
        log(b"(also written to BENCH.TXT)\r\n\r\n");
    }
}

/// The end: writes the messages to RTRACK.LOG and the console, then switches off (/O),
/// returns to the shell, or waits for a key and returns to the firmware.
unsafe fn finish(code: Status) -> Status {
    hda_stop();
    dma_free();
    write_file(b"RTRACK.LOG", (&raw const LOG[0]) as usize, LOG_N);
    print_log();
    if POWER_OFF {
        ((*(*ST).runtime).reset_system)(RESET_SHUTDOWN, 0, 0, 0);
    }
    if !SHELL && QUIT_MS == 0.0 && !BENCH_QUIT {
        LOG_N = 0;
        log(b"Press a key to return to the firmware.\r\n");
        print_log();
        while next_key() < 0 {
            ((*BS).stall)(10_000);
        }
    }
    code
}
