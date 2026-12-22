#[cfg(feature = "std")]
pub mod disk;
pub mod language;
pub mod serial;

use crate::mem_map;
use grok_6502::bus::Bus;

// Owning the peripheral is more ergonomic, but this requires
// boxing since it is a trait object. So in no_std,
// fall back to borrowing which is less ergonomic but
// necessary to avoid heap allocation.

/// Handle to a peripheral card.
#[cfg(feature = "std")]
pub type PeripheralHandle<'a> = Box<dyn Peripheral + 'a>;
#[cfg(not(feature = "std"))]
pub type PeripheralHandle<'a> = &'a mut dyn Peripheral;

const NUM_SLOTS: usize = 8;

/// Shared pins between all peripherals and the motherboard.
pub struct Pins {
    inh: bool,
}

impl Pins {
    /// Returns whether the INH (inhibit) pin is currently active.
    ///
    /// If active, motherboard ROM should not drive the data bus.
    pub fn inh(&self) -> bool {
        self.inh
    }

    /// Sets the INH (inhibit) pin active, preventing motherboard ROM from driving the data bus.
    ///
    /// Peripherals will never manually release the INH pin (that is the core's responsibility).
    /// Thus, peripherals should always set INH active every cycle if they wish to inhibit ROM.
    pub fn set_inh_active(&mut self) {
        self.inh = true;
    }

    pub(crate) fn new() -> Self {
        Self { inh: false }
    }
}

pub(crate) struct Peripherals<'a> {
    pub(crate) pins: Pins,
    pub(crate) slots: [Option<PeripheralHandle<'a>>; NUM_SLOTS],
    active_slot: usize,
}

impl Default for Peripherals<'_> {
    fn default() -> Self {
        Peripherals {
            pins: Pins::new(),
            slots: [const { None }; NUM_SLOTS],
            active_slot: 0,
        }
    }
}

impl Peripherals<'_> {
    pub(crate) fn tick(&mut self, bus: &mut dyn Bus) {
        // Clear INH first, then peripherals can decide if they want to drive it again.
        self.pins.inh = false;

        for peripheral in self.slots.iter_mut().flatten() {
            peripheral.tick(bus, &mut self.pins);
        }
    }

    pub(crate) fn device_select(&mut self, bus: &mut dyn Bus) {
        let slot = Self::slot_from_io(bus.addr());

        if let Some(peripheral) = &mut self.slots[slot] {
            // Sather 6-4: Device select can also enable extended ROM
            self.active_slot = slot;
            peripheral.device_select(bus, &mut self.pins);
        }
    }

    pub(crate) fn io_select(&mut self, bus: &mut dyn Bus) {
        let slot = Self::slot_from_rom(bus.addr());

        if let Some(peripheral) = &mut self.slots[slot] {
            // Sather 6-4
            self.active_slot = slot;
            peripheral.io_select(bus, &mut self.pins);
        }
    }

    pub(crate) fn decode(&mut self, bus: &mut dyn Bus) {
        match bus.addr() {
            mem_map::DEVICE_SELECT..mem_map::IO_SELECT => self.device_select(bus),
            mem_map::IO_SELECT..mem_map::IO_STROBE => self.io_select(bus),
            mem_map::IO_STROBE.. => {
                if let Some(peripheral) = &mut self.slots[self.active_slot] {
                    // Note: Not checking for the magic value of $CFFF because we are not leaving it
                    // up to each peripheral to decide if it will respond to IO strobe or not
                    // (though on real hardware a card could misbehave and cause conflicts)
                    peripheral.io_strobe(bus, &mut self.pins);
                }
            }
            _ => unreachable!(),
        }
    }

    fn slot_from_rom(rom_addr: u16) -> usize {
        // Slot 0 does not have ROM space
        (((rom_addr - mem_map::IO_SELECT) / 0x100) + 1) as usize
    }

    fn slot_from_io(io_addr: u16) -> usize {
        ((io_addr - mem_map::DEVICE_SELECT) / 0x10) as usize
    }

    fn peek_io(&self, addr: u16) -> Option<u8> {
        self.slots
            .get(Self::slot_from_io(addr))?
            .as_ref()?
            .peek_io(addr)
    }

    fn poke_io(&mut self, addr: u16, data: u8) -> Option<()> {
        self.slots
            .get_mut(Self::slot_from_io(addr))?
            .as_mut()?
            .poke_io(addr, data)
    }

    fn peek_rom(&self, addr: u16) -> Option<u8> {
        self.slots
            .get(Self::slot_from_rom(addr))?
            .as_ref()?
            .peek_rom(addr)
    }

    fn poke_rom(&mut self, addr: u16, data: u8) -> Option<()> {
        self.slots
            .get_mut(Self::slot_from_rom(addr))?
            .as_mut()?
            .poke_rom(addr, data)
    }

    pub(crate) fn peek_inh(&self, addr: u16) -> Option<u8> {
        // We iterate in reverse because in normal execution, in the rare case where two cards
        // might try to inhibit ROM, the last card to tick will overwrite the data bus,
        // so we mirror that here.
        for peripheral in self.slots.iter().rev().flatten() {
            if let Some(data) = peripheral.peek_inh(addr) {
                return Some(data);
            }
        }

        None
    }

    pub(crate) fn poke_inh(&mut self, addr: u16, data: u8) -> Option<()> {
        // Unlike peek_inh, we want to broadcast the poke to all peripheral cards
        // But if any accepts, that means ROM write is inhibited so we need to pass that up
        self.slots
            .iter_mut()
            .flatten()
            .map(|peripheral| peripheral.poke_inh(addr, data))
            .fold(None, Option::or)
    }

    pub(crate) fn peek(&self, addr: u16) -> Option<u8> {
        match addr {
            mem_map::DEVICE_SELECT..mem_map::IO_SELECT => self.peek_io(addr),
            mem_map::IO_SELECT..mem_map::IO_STROBE => self.peek_rom(addr),
            mem_map::IO_STROBE.. => self
                .slots
                .get(self.active_slot)?
                .as_ref()?
                .peek_strobe(addr),
            _ => unreachable!(),
        }
    }

    pub(crate) fn poke(&mut self, addr: u16, data: u8) -> Option<()> {
        match addr {
            mem_map::DEVICE_SELECT..mem_map::IO_SELECT => self.poke_io(addr, data),
            mem_map::IO_SELECT..mem_map::IO_STROBE => self.poke_rom(addr, data),
            mem_map::IO_STROBE.. => self
                .slots
                .get_mut(self.active_slot)?
                .as_mut()?
                .poke_strobe(addr, data),
            _ => unreachable!(),
        }
    }
}

/// Interface for various Apple II peripheral cards that aren't built directly into the motherboard.
///
/// This can be used to emulate a wide range of peripherals.
#[allow(private_bounds)]
pub trait Peripheral: AsAny {
    /// Called every CPU cycle, regardless of whether the peripheral is selected or not.
    ///
    /// Useful for updating internal state on a consistent basis.
    fn tick(&mut self, bus: &mut dyn Bus, pins: &mut Pins);

    /// Called when the peripheral's ROM space ($Cnxx) is selected.
    ///
    /// In this case, the peripheral should drive the data bus with the appropriate ROM data.
    fn io_select(&mut self, bus: &mut dyn Bus, pins: &mut Pins);

    /// Called when the peripheral's I/O space ($C0nx) is selected.
    fn device_select(&mut self, bus: &mut dyn Bus, pins: &mut Pins);

    /// Called when an address in range $C800-$CFFF is put on the bus,
    /// and this peripheral was the last to be addressed by IO Select or Device Select.
    ///
    /// This allows the peripheral to make use of the extended ROM range.
    fn io_strobe(&mut self, bus: &mut dyn Bus, pins: &mut Pins);

    /// Returns a byte from the peripheral's ROM at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn peek_rom(&self, addr: u16) -> Option<u8>;

    /// Sets a byte in the peripheral's ROM at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn poke_rom(&mut self, addr: u16, data: u8) -> Option<()>;

    /// Returns a byte from the peripheral's MMIO at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn peek_io(&self, addr: u16) -> Option<u8>;

    /// Sets a byte in the peripheral's MMIO at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn poke_io(&mut self, addr: u16, data: u8) -> Option<()>;

    /// Returns a byte from the peripheral's extended ROM at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn peek_strobe(&self, addr: u16) -> Option<u8>;

    /// Sets a byte in the peripheral's extended ROM at the given address, if any.
    ///
    /// Implementations MUST remain side-effect free.
    fn poke_strobe(&mut self, addr: u16, data: u8) -> Option<()>;

    /// Returns a byte from the peripheral's ROM overlay at the given address, if any.
    ///
    /// Returns `None` if the peripheral is not currently read-inhibiting ROM.
    ///
    /// Implementations MUST remain side-effect free.
    fn peek_inh(&self, addr: u16) -> Option<u8>;

    /// Sets a byte in the peripheral's ROM overlay at the given address, if any.
    ///
    /// Returns `None` if the peripheral is not currently write-inhibiting ROM.
    ///
    /// Implementations MUST remain side-effect free.
    fn poke_inh(&mut self, addr: u16, data: u8) -> Option<()>;
}

// This allows user/frontend to downcast the peripheral back into a concrete type.
//
// Yeah, downcasting might be considered a code smell, but I consider it valid for this case
// since the core needs to own/hold mutable references to a heterogeneous collection of peripherals
// for calling the `Peripheral` trait methods, but the user might still need to dynamically
// call concrete methods on a specific peripheral (such as inserting a disk into the disk drive).
//
// Considered maybe a message passing interface or something, but doesn't really buy us anything
// over simple downcasting.
pub(crate) trait AsAny {
    fn as_any(&self) -> &dyn core::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any;
}

impl<T: 'static> AsAny for T {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}
