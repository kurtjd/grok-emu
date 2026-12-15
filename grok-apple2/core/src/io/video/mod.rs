mod ntsc;

use grok_6502::bus::Bus;
use ntsc::Ntsc;

macro_rules! vscan_raw {
    ($cycle:expr) => {
        (($cycle) / HSCAN_MAX) % VSCAN_MAX
    };
}

macro_rules! vscan {
    ($cycle:expr) => {
        // Sather 3-12
        // The vertical scan counter is in range 011111010-111111111,
        // so we just add 0xFA to offset it into that range always
        vscan_raw!($cycle) + 0xFA
    };
}

macro_rules! hscan {
    ($cycle:expr) => {
        ($cycle) % HSCAN_MAX
    };
}

const BLOCK_ROWS: usize = 24;
const BLOCK_COLS: usize = 40;
const BLOCK_WIDTH: usize = 7;
const BLOCK_HEIGHT: usize = 8;
const FLASH_FRAMES: u32 = 15;

pub(crate) const CHAR_ROM_SIZE: usize = 0x800;
pub(crate) const VSCAN_MAX: u16 = 262;
pub(crate) const HSCAN_MAX: u16 = 65;

mod soft_switch {
    pub const GFX_MODE: u16 = 0xC050;
    pub const TXT_MODE: u16 = 0xC051;
    pub const SINGLE_MODE: u16 = 0xC052;
    pub const MIXED_MODE: u16 = 0xC053;
    pub const PG1_MODE: u16 = 0xC054;
    pub const PG2_MODE: u16 = 0xC055;
    pub const LORES_MODE: u16 = 0xC056;
    pub const HIRES_MODE: u16 = 0xC057;
}

type FrameBuf = [[FrameByte; BLOCK_COLS]; BLOCK_ROWS * BLOCK_HEIGHT];

// I know enough about how the Apple II actually generates video to know this is not the best approach,
// and some NTSC specifics have leaked into this, but not enough to know something better just yet
//
// Have some ideas, and would be cool to come back and completely decouple frame generation
// from renderer, and have more accurate NTSC coloring, but probably won't be anytime soon
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum FrameByte {
    Lores(u8),
    Hires(u8),
    Text(u8),
}

impl FrameByte {
    fn val(self) -> u8 {
        match self {
            FrameByte::Lores(v) | FrameByte::Hires(v) | FrameByte::Text(v) => v,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Frame {
    buf: FrameBuf,
    idx: usize,
}

impl Frame {
    fn new() -> Self {
        Frame {
            buf: [[FrameByte::Text(0); BLOCK_COLS]; BLOCK_ROWS * BLOCK_HEIGHT],
            idx: 0,
        }
    }

    fn latch_next(&mut self, byte: FrameByte) {
        self.buf[self.row()][self.col()] = byte;

        self.idx += 1;
        if self.idx >= BLOCK_COLS * BLOCK_ROWS * BLOCK_HEIGHT {
            self.idx = 0;
        }
    }

    fn block_row(&self) -> usize {
        (self.idx / BLOCK_COLS) % BLOCK_HEIGHT
    }

    fn col(&self) -> usize {
        self.idx % BLOCK_COLS
    }

    fn row(&self) -> usize {
        self.idx / BLOCK_COLS
    }
}

/// Apple II video generator.
pub struct Video {
    phase1: bool,
    char_rom: [u8; CHAR_ROM_SIZE],
    renderer: Ntsc,
    frame: Frame,
    frame_count: u32,
    flash: bool,
    modes: Modes,
}

/// Video graphics mode state.
///
/// The video generator can be in certain combinations of these states,
/// hence why we don't use a single state variable.
pub struct Modes {
    /// True if in TEXT mode.
    pub txt: bool,
    /// True if in HIRES mode.
    pub hires: bool,
    /// True if in MIXED mode.
    pub mixed: bool,
    /// True if using page 2.
    pub pg2: bool,
}

/// The current mode the scanner is in.
///
/// Although the video generator can be in multiple [`Modes`] simultaneously,
/// the scanline only sees one mode at a time.
pub enum ScanMode {
    /// The scanline is in VBL or HBL.
    Blank,
    /// TEXT mode.
    Text,
    /// LORES mode.
    Lores,
    /// HIRES mode.
    Hires,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            txt: true,
            hires: false,
            mixed: false,
            pg2: false,
        }
    }
}

/// A snapshot of video generator timing.
pub struct Timing {
    /// The current vertical scanline.
    pub scanline: u16,
    /// The current horizontal cycle within the scanline.
    pub cycle: u16,
    /// True if currently in vertical blank (VBL).
    pub in_vbl: bool,
    /// True if currently in horizontal blank (HBL).
    pub in_hbl: bool,
}

impl Video {
    /// Return a [`Timing`] snapshot given the current frame cycle.
    pub fn timing(&self, cycle: u16) -> Timing {
        Timing {
            scanline: vscan_raw!(cycle),
            cycle: hscan!(cycle),
            in_vbl: self.in_vbl(vscan!(cycle)),
            in_hbl: self.in_hbl(hscan!(cycle)),
        }
    }

    /// Return the current graphics [`Modes`] of the video generator.
    pub fn modes(&self) -> &Modes {
        &self.modes
    }

    /// Returns the graphics mode the scanline sees from the given cycle.
    pub fn scan_mode(&self, cycle: u16) -> ScanMode {
        if self.in_hbl(hscan!(cycle)) || self.in_vbl(vscan!(cycle)) {
            ScanMode::Blank
        } else if self.modes.txt || (!Self::in_hires_time(vscan!(cycle)) && self.modes.mixed) {
            ScanMode::Text
        } else if self.modes.hires {
            ScanMode::Hires
        } else {
            ScanMode::Lores
        }
    }

    /// Return the memory address the video generator will read from on the given cycle.
    pub fn read_addr(&self, cycle: u16) -> u16 {
        let vscan = vscan!(cycle);
        let hscan = hscan!(cycle);

        // Sather 3-12
        let addr = self.vram_base_addr(vscan, hscan);

        if self.modes.mixed && self.modes.hires {
            if Self::in_hires_time(vscan) {
                self.vram_hires_addr(addr, vscan)
            } else {
                self.vram_lores_addr(addr, hscan)
            }
        } else if self.modes.hires {
            self.vram_hires_addr(addr, vscan)
        } else {
            self.vram_lores_addr(addr, hscan)
        }
    }

    pub(crate) fn new(char_rom: [u8; CHAR_ROM_SIZE]) -> Self {
        // We do this to be consistent with how hires pixels are represented.
        // Basically, hires bytes represent dots in reverse order,
        // So we reverse the character rom bytes to match this.
        //
        // The idea is we can then just draw text in the same way we draw hires
        let char_rom = char_rom.map(|byte| byte.reverse_bits() >> 1);

        Video {
            phase1: true,
            char_rom,
            renderer: Ntsc::new(),
            frame: Frame::new(),
            frame_count: 0,
            flash: false,
            modes: Modes::default(),
        }
    }

    fn in_hires_time(vscan: u16) -> bool {
        // Sather 5-13
        // These two bits tell us if we are in "HIRES time" in mixed mode,
        // which is useful for determining if we are drawing a character or hires byte
        let (v2, v4) = ((vscan >> 5) & 1, (vscan >> 7) & 1);
        (v4 == 0) || (v2 == 0)
    }

    pub(crate) fn tick(&mut self, cycle: u16, bus: &mut dyn Bus) {
        if self.phase1 {
            // It's important we always read from the bus here even if not in display region
            // because software can take advantage of the floating bus to perform vapor locking:
            //
            // http://www.deater.net/weave/vmwprod/megademo/vapor_lock.html
            bus.start_read(self.read_addr(cycle));
        } else {
            match self.scan_mode(cycle) {
                ScanMode::Blank => (),
                ScanMode::Text => self.latch_char_byte(bus.data()),
                ScanMode::Hires => self.frame.latch_next(FrameByte::Hires(bus.data())),
                ScanMode::Lores => self.latch_lores_byte(bus.data()),
            }
        }

        self.phase1 = !self.phase1;
    }

    pub(crate) fn decode(&mut self, bus: &dyn Bus) {
        match bus.addr() {
            soft_switch::TXT_MODE => {
                self.modes.txt = true;
                self.modes.hires = false;
            }
            soft_switch::GFX_MODE => self.modes.txt = false,
            soft_switch::SINGLE_MODE => self.modes.mixed = false,
            soft_switch::MIXED_MODE => self.modes.mixed = true,
            soft_switch::PG1_MODE => self.modes.pg2 = false,
            soft_switch::PG2_MODE => self.modes.pg2 = true,
            soft_switch::LORES_MODE => self.modes.hires = false,
            soft_switch::HIRES_MODE => self.modes.hires = true,
            _ => {}
        }
    }

    pub(crate) fn peek(&self, _addr: u16) -> Option<u8> {
        None
    }

    pub(crate) fn poke(&mut self, _addr: u16, _data: u8) -> Option<()> {
        None
    }

    pub(crate) fn render(&mut self) -> &[u32] {
        self.renderer.render(&self.frame.buf)
    }

    fn in_hbl(&self, hscan: u16) -> bool {
        let (h3, h4, h5) = ((hscan >> 3) & 1, (hscan >> 4) & 1, (hscan >> 5) & 1);

        // Sather 8-9
        (h5 == 0) && ((h3 == 0) || (h4 == 0))
    }

    fn in_vbl(&self, vscan: u16) -> bool {
        let (v3, v4) = ((vscan >> 6) & 1, (vscan >> 7) & 1);

        // Sather 8-9
        v4 != 0 && v3 != 0
    }

    // This builds the upper 3 bits of the video RAM byte we are about to address in hires mode
    fn vram_hires_addr(&self, addr: u16, vscan: u16) -> u16 {
        let (va, vb, vc) = (vscan & 1, (vscan >> 1) & 1, (vscan >> 2) & 1);

        // Sather 5-7
        let page = if self.modes.pg2 { 0b10 } else { 0b01 };
        (page << 13) | (vc << 12) | (vb << 11) | (va << 10) | addr
    }

    // This builds the upper 3 bits of the video RAM byte we are about to address in lores/text mode
    fn vram_lores_addr(&self, addr: u16, hscan: u16) -> u16 {
        // Sather 5-7
        let page = if self.modes.pg2 { 0b10 } else { 0b01 };
        ((self.in_hbl(hscan) as u16) << 12) | (page << 10) | addr
    }

    // This builds the lower 10 bits of the video RAM byte we are about to address
    // which is independent of mode
    fn vram_base_addr(&self, vscan: u16, hscan: u16) -> u16 {
        // Sather 3-2
        let (h0, h1, h2, h3, h4, h5) = (
            hscan & 1,
            (hscan >> 1) & 1,
            (hscan >> 2) & 1,
            (hscan >> 3) & 1,
            (hscan >> 4) & 1,
            (hscan >> 5) & 1,
        );
        let (v0, v1, v2, v3, v4) = (
            (vscan >> 3) & 1,
            (vscan >> 4) & 1,
            (vscan >> 5) & 1,
            (vscan >> 6) & 1,
            (vscan >> 7) & 1,
        );

        // Sather 5-9
        let a = (h5 << 2) | (h4 << 1) | h3;
        let b = (v4 << 3) | (v3 << 2) | (v4 << 1) | v3;
        let sum = (0b1101 + a + b) & 0x0F;

        // Sather 5-7
        (v2 << 9) | (v1 << 8) | (v0 << 7) | (sum << 3) | (h2 << 2) | (h1 << 1) | h0
    }

    fn latch_char_byte(&mut self, byte: u8) {
        // Mask off the upper two bits as they don't affect address
        // Then multiply by 8 (since each character is represented by 8 bytes)
        let char_byte_addr = ((byte & 0x3F) as usize * BLOCK_HEIGHT) + self.frame.block_row();

        // 7th bit tells us if in normal mode
        // 6th bit tells us if in flash or inverse mode (if bit 7 is not set)
        let char_byte = if (byte & (1 << 7) == 0) && (byte & (1 << 6) == 0 || self.flash) {
            // We only invert the 7 LSBs because the MSB is unused and don't want it mistaken as a phase shift
            self.char_rom[char_byte_addr] ^ 0x7F
        } else {
            self.char_rom[char_byte_addr]
        };

        // Still a bit unsure about this one. Apparently Apple II will turn off color burst
        // for text in mixed mode, but also most TVs couldn't actually switch in time,
        // so we still see color artifacts on text (even in mixed lores mode).
        //
        // So, if we aren't explictly in text mode we treat text as hires so we still get color artifacts later.
        // This seems to be the most "typical" behavior
        let byte = if self.modes.txt {
            FrameByte::Text(char_byte)
        } else {
            FrameByte::Hires(char_byte)
        };
        self.frame.latch_next(byte);
    }

    fn latch_lores_byte(&mut self, byte: u8) {
        // We use the high nybble as the bit pattern when in the top of the block
        // And the low nybble when in the bottom of the block
        let byte = if self.frame.block_row() < (BLOCK_HEIGHT / 2) {
            byte & 0x0F
        } else {
            byte >> 4
        };
        self.frame.latch_next(FrameByte::Lores(byte));
    }

    pub(crate) fn handle_flash(&mut self) {
        self.frame_count += 1;
        if self.frame_count >= FLASH_FRAMES {
            self.flash = !self.flash;
            self.frame_count = 0;
        }
    }
}
