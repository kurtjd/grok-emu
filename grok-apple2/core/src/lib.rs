pub mod io;
pub mod memory;
pub mod peripheral;

macro_rules! vscan {
    ($cycle:expr) => {
        (($cycle) / video::HSCAN_MAX) % video::VSCAN_MAX
    };
}

macro_rules! hscan {
    ($cycle:expr) => {
        ($cycle) % video::HSCAN_MAX
    };
}

mod mem_map {
    pub const RAM: u16 = 0x0000;

    // Various IO components built directly into the motherboard
    pub const BUILTIN_IO: u16 = 0xC000;
    pub const KEYBOARD_EN: u16 = 0xC000;
    pub const KEYBOARD_CLR: u16 = 0xC010;
    pub const CASSETTE_TOGGLE: u16 = 0xC020;
    pub const SPEAKER: u16 = 0xC030;
    pub const UTIL_STROBE: u16 = 0xC040;
    pub const SCREEN_MODE: u16 = 0xC050;
    pub const ANNUNCIATOR: u16 = 0xC058;
    pub const CASSETTE_IN: u16 = 0xC060;
    pub const PUSHBTN_IN: u16 = 0xC061;
    pub const CONTROLLER_IN: u16 = 0xC064;
    pub const CASSETTE_IN_ALT: u16 = 0xC068;
    pub const PUSHBTN_IN_ALT: u16 = 0xC069;
    pub const CONTROLLER_IN_ALT: u16 = 0xC06C;
    pub const TIMER_TRIGGER: u16 = 0xC070;

    // Address space for peripheral card IO
    pub const PERIPHERAL_IO: u16 = 0xC080;
    pub const DEVICE_SELECT: u16 = 0xC080;
    pub const IO_SELECT: u16 = 0xC100;
    pub const IO_STROBE: u16 = 0xC800;

    pub const ROM: u16 = 0xD000;
}

pub mod settings {
    use crate::io::video;

    pub const CPU_CLK_SPEED: u32 = 1024000;
    pub const DISP_WIDTH: u32 = 280;
    pub const DISP_HEIGHT: u32 = 192;
    pub const DISP_SCALE: u32 = 3;
    pub const SAMPLE_RATE: u32 = 44100;
    pub const CYCLES_PER_FRAME: u16 = video::VSCAN_MAX * video::HSCAN_MAX;
}

use grok_6502::Cpu;
use grok_6502::bus::{Bus, SimpleBus};
use io::Io;
use io::keyboard::Keyboard;
use io::speaker::Speaker;
use io::video::{self, CHAR_ROM_SIZE, Video};
use memory::{ROM_SIZE, Ram, Rom};
use peripheral::{Peripheral, PeripheralHandle, Peripherals};

pub struct Frame<'a> {
    pub video: &'a [u32],
    pub audio: &'a [bool],
}

pub struct Apple2<'a> {
    bus: SimpleBus,
    cpu: Cpu,
    rom: Rom,
    ram: Ram,
    io: Io,
    peripherals: Peripherals<'a>,
    cycle: u16,
}

impl<'a> Apple2<'a> {
    pub fn new(fw_rom: [u8; ROM_SIZE], char_rom: [u8; CHAR_ROM_SIZE]) -> Self {
        let bus = SimpleBus::new();
        let cpu = Cpu::new();

        let ram = Ram::new();
        let rom = Rom::new(fw_rom);

        let video = Video::new(char_rom);
        let speaker = Speaker::new();
        let keyboard = Keyboard::new();
        let io = Io {
            keyboard,
            video,
            speaker,
            game: Default::default(),
        };

        let peripherals = Peripherals::default();

        Apple2 {
            bus,
            cpu,
            rom,
            ram,
            io,
            peripherals,
            cycle: 0,
        }
    }

    pub fn load_ram_direct(
        &mut self,
        addr: u16,
        data: &[u8],
    ) -> Result<(), memory::OutOfBoundsError> {
        self.ram.load(addr, data)
    }

    pub fn load_ram_dos33(&mut self, data: &[u8]) -> Result<(), memory::OutOfBoundsError> {
        let addr = u16::from_le_bytes(
            data.get(0..2)
                .ok_or(memory::OutOfBoundsError)?
                .try_into()
                .expect("Infallible"),
        );
        // The next 2 bytes would be the length but we already know that from data.len()
        self.ram.load(addr, &data[4..])
    }

    /// Reset the Apple II+ and begin executing at the specified address (if any) from the last call
    /// to [`Self::reset_at`].
    pub fn reset(&mut self) {
        self.cpu.reset(&mut self.bus);
    }

    /// Reset the Apple II+ and begin executing at the specified address (if any).
    ///
    /// If not specified, the CPU will fetch the reset vector address from the typical location in ROM.
    pub fn reset_at(&mut self, addr: Option<u16>) {
        self.cpu.reset_at(&mut self.bus, addr);
    }

    /// Returns a reference to the [`Cpu`] of the Apple II.
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// Returns a mutable reference to the [`Cpu`] of the Apple II.
    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    /// Returns a reference to the [`Bus`] of the Apple II.
    pub fn bus(&self) -> &impl Bus {
        &self.bus
    }

    /// Returns a mutable reference to the [`Bus`] of the Apple II.
    pub fn bus_mut(&mut self) -> &mut impl Bus {
        &mut self.bus
    }

    /// Returns a reference to the [`Ram`] of the Apple II.
    pub fn ram(&self) -> &Ram {
        &self.ram
    }

    /// Returns a mutable reference to the [`Ram`] of the Apple II.
    pub fn ram_mut(&mut self) -> &mut Ram {
        &mut self.ram
    }

    /// Returns a reference to the [`Rom`] of the Apple II.
    pub fn rom(&self) -> &Rom {
        &self.rom
    }

    /// Returns a mutable reference to the [`Rom`] of the Apple II.
    pub fn rom_mut(&mut self) -> &mut Rom {
        &mut self.rom
    }

    /// Returns the cycle of the current frame.
    pub fn frame_cycle(&self) -> u16 {
        self.cycle
    }

    fn tick(&mut self) {
        // Maybe a sort of hackish way to emulate cycle stealing for video
        // Basically in reality a memory access takes only one clock phase,
        // so video can access memory on the first phase and then cpu on the next.
        // But, we sort of have memory accesses take 2 phases in code because
        // we need a chance for the memory module to see the bus activity between
        // driving the address bus and reading the data bus.
        //
        // So: Tick the video twice, then tick cpu twice and handle all other updates there.
        // It is safe to call `decode` here because video will only put RAM addresses on the bus.
        self.io
            .video
            .tick(vscan!(self.cycle), hscan!(self.cycle), &mut self.bus);
        self.decode();
        self.io
            .video
            .tick(vscan!(self.cycle), hscan!(self.cycle), &mut self.bus);

        // Tick the CPU one clock phase so it can announce address on the bus
        self.cpu.tick(&mut self.bus);

        // Then give peripherals a chance to react first in case they need to inhibit ROM
        self.peripherals.tick(&mut self.bus);

        // Update the speaker state
        self.io.speaker.tick();

        // Update the bus state
        self.bus.tick();

        // Then decode the address and dispatch to appropriate component
        self.decode();

        // Then finally tick the CPU one more clock phase to react to the data bus
        self.cpu.tick(&mut self.bus);

        self.cycle = (self.cycle + 1) % settings::CYCLES_PER_FRAME;
    }

    /// Returns a rendered `Frame` which includes video and audio data.
    ///
    /// If called mid-frame, this will return a partially updated `Frame`.
    pub fn render_frame(&mut self) -> Frame<'_> {
        let video = self.io.video.render();
        let audio = self.io.speaker.samples();
        Frame { video, audio }
    }

    /// Step the Apple II a single clock cycle.
    ///
    /// Returns `true` if the frame was completed with this cycle.
    pub fn step_cycle(&mut self) -> bool {
        if self.cycle == 0 {
            self.io.speaker.begin_frame();
        }

        self.tick();

        // If the frame is complete handle the flashing cursor and return true
        let frame_complete = self.cycle == 0;
        if frame_complete {
            self.io.video.handle_flash();
        }
        frame_complete
    }

    pub fn input(&mut self, char: u8, shift: bool, ctrl: bool) {
        self.io.keyboard.input(char, shift, ctrl);
    }

    pub fn input_arrow(&mut self, right: bool) {
        self.io.keyboard.input_arrow(right);
    }

    pub fn insert_peripheral(&mut self, peripheral: PeripheralHandle<'a>, slotno: usize) {
        self.peripherals.slots[slotno] = Some(peripheral);
    }

    pub fn remove_peripheral(&mut self, slotno: usize) {
        self.peripherals.slots[slotno] = None;
    }

    pub fn peripheral_mut<T: Peripheral + 'static>(&mut self, slotno: usize) -> Option<&mut T> {
        self.peripherals.slots[slotno]
            .as_deref_mut()?
            .as_any_mut()
            .downcast_mut::<T>()
    }

    pub fn peripheral_ref<T: Peripheral + 'static>(&self, slotno: usize) -> Option<&T> {
        self.peripherals.slots[slotno]
            .as_deref()?
            .as_any()
            .downcast_ref::<T>()
    }

    /// Returns a byte at the given address, if any.
    ///
    /// This guarantees no side-effects (such as the toggling of soft-switches) and bypasses the bus.
    ///
    /// If the given address is within the peripheral space, the returned data depends on which,
    /// if any, peripheral owns the given address.
    ///
    /// If the given address is within the ROM space, and a peripheral is read-inhibiting ROM, the
    /// peripheral card will have a chance to return data if it wishes instead of ROM.
    ///
    /// If you want to explicitly peek ROM or RAM, it may be better to call [`Self::rom`]
    /// or [`Self::ram`] respectively to avoid inhibition.
    ///
    /// This does NOT honor floating-bus behavior. So in the case this returns `None`,
    /// you may wish to then read [`Bus::data`] to get the last value on the bus (though a return
    /// of `None` does not guarantee that the CPU would have read the floating bus during normal
    /// execution).
    pub fn peek(&self, addr: u16) -> Option<u8> {
        match addr {
            mem_map::RAM..mem_map::BUILTIN_IO => self.ram.peek(addr),
            mem_map::BUILTIN_IO..mem_map::PERIPHERAL_IO => self.io.peek(addr),
            mem_map::PERIPHERAL_IO..mem_map::ROM => self.peripherals.peek(addr),

            // If a peripheral card is inhibiting ROM, we should peek from there instead
            // of motherboard ROM directly.
            mem_map::ROM.. => self
                .peripherals
                .peek_inh(addr)
                .or_else(|| self.rom.peek(addr)),
        }
    }

    /// Sets a byte at the given address, if any.
    ///
    /// This guarantees no side-effects (such as the toggling of soft-switches) and bypasses the bus.
    ///
    /// If the given address is within the peripheral space, the byte set depends on which,
    /// if any, peripheral owns the given address.
    ///
    /// If the given address is within the ROM space, and a peripheral is write-inhibiting ROM, the
    /// peripheral card will have a chance to set a byte if it wishes instead of ROM.
    ///
    /// If you want to explicitly poke ROM or RAM, it may be better to call [`Self::rom_mut`]
    /// or [`Self::ram_mut`] respectively to avoid inhibition.
    pub fn poke(&mut self, addr: u16, data: u8) -> Option<()> {
        match addr {
            mem_map::RAM..mem_map::BUILTIN_IO => self.ram.poke(addr, data),
            mem_map::BUILTIN_IO..mem_map::PERIPHERAL_IO => self.io.poke(addr, data),
            mem_map::PERIPHERAL_IO..mem_map::ROM => self.peripherals.poke(addr, data),

            // If a peripheral card is inhibiting ROM, we should poke there instead
            // of motherboard ROM directly.
            mem_map::ROM.. => self
                .peripherals
                .poke_inh(addr, data)
                .or_else(|| self.rom.poke(addr, data)),
        }
    }

    fn decode(&mut self) {
        match self.bus.addr() {
            mem_map::RAM..mem_map::BUILTIN_IO => self.ram.decode(&mut self.bus),
            mem_map::BUILTIN_IO..mem_map::PERIPHERAL_IO => self.io.decode(&mut self.bus),
            mem_map::PERIPHERAL_IO..mem_map::ROM => self.peripherals.decode(&mut self.bus),
            mem_map::ROM.. => self.rom.decode(&mut self.bus, &mut self.peripherals.pins),
        }
    }
}
