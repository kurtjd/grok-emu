use core::ops::{Index, IndexMut};
use core::slice::SliceIndex;
use grok_6502::bus::{self, Bus};

const RAM_SIZE: usize = 48 * 1024;
pub(crate) const ROM_SIZE: usize = 12 * 1024;

/// Attempted to index into an out-of-bound memory region.
#[derive(Clone, Copy, Debug)]
pub struct OutOfBoundsError;

/// Apple II motherboard RAM.
pub struct Ram {
    data: [u8; RAM_SIZE],
}

impl Ram {
    pub(crate) fn new() -> Self {
        Ram {
            data: [0; RAM_SIZE],
        }
    }

    pub(crate) fn load(&mut self, addr: u16, data: &[u8]) -> Result<(), OutOfBoundsError> {
        let addr = addr as usize;
        let end = addr.checked_add(data.len()).ok_or(OutOfBoundsError)?;
        self.data
            .get_mut(addr..end)
            .ok_or(OutOfBoundsError)?
            .copy_from_slice(data);
        Ok(())
    }

    pub(crate) fn decode(&mut self, bus: &mut dyn Bus) {
        match bus.op() {
            bus::Op::Read => bus.set_data(self[bus.addr() as usize]),
            bus::Op::Write => self[bus.addr() as usize] = bus.data(),
        }
    }

    /// Returns the byte in RAM at the given address, if any.
    ///
    /// **NOTE**
    ///
    /// This takes a CPU address, not necessarily an index into the RAM buffer directly.
    pub fn peek(&self, addr: u16) -> Option<u8> {
        self.data.get(addr as usize).copied()
    }

    /// Sets the byte in RAM at the given address, if any.
    ///
    /// **NOTE**
    ///
    /// This takes a CPU address, not necessarily an index into the RAM buffer directly.
    pub fn poke(&mut self, addr: u16, data: u8) -> Option<()> {
        self.data.get_mut(addr as usize).map(|byte| *byte = data)
    }
}

impl<I: SliceIndex<[u8]>> Index<I> for Ram {
    type Output = I::Output;

    fn index(&self, index: I) -> &Self::Output {
        &self.data[index]
    }
}

impl<I: SliceIndex<[u8]>> IndexMut<I> for Ram {
    fn index_mut(&mut self, index: I) -> &mut Self::Output {
        &mut self.data[index]
    }
}

/// Apple II motherboard ROM.
pub struct Rom {
    data: [u8; ROM_SIZE],
}

impl Rom {
    pub(crate) fn new(data: [u8; ROM_SIZE]) -> Self {
        Rom { data }
    }

    fn read_data(&self, addr: u16) -> Option<u8> {
        let rom_addr = addr.checked_sub(crate::mem_map::ROM)?;
        self.data.get(rom_addr as usize).copied()
    }

    pub(crate) fn decode(&mut self, bus: &mut dyn Bus, periph_pins: &mut crate::peripheral::Pins) {
        // Don't want ROM driving the bus if a peripheral has set the INH pin active this cycle
        if !periph_pins.inh() {
            bus.set_data(
                self.read_data(bus.addr())
                    .expect("Will always be in bounds during normal execution"),
            );
        }
    }

    /// Returns the byte in ROM at the given address, if any.
    ///
    /// **NOTE**
    ///
    /// This takes a CPU address, not necessarily an index into the ROM buffer directly.
    pub fn peek(&self, addr: u16) -> Option<u8> {
        self.read_data(addr)
    }

    /// Sets the byte in ROM at the given address, if any.
    ///
    /// **NOTE**
    ///
    /// This takes a CPU address, not necessarily an index into the ROM buffer directly.
    pub fn poke(&mut self, addr: u16, data: u8) -> Option<()> {
        let addr = addr.checked_sub(crate::mem_map::ROM)?;
        self.data.get_mut(addr as usize).map(|byte| *byte = data)
    }
}

impl<I: SliceIndex<[u8]>> Index<I> for Rom {
    type Output = I::Output;

    fn index(&self, index: I) -> &Self::Output {
        &self.data[index]
    }
}

impl<I: SliceIndex<[u8]>> IndexMut<I> for Rom {
    fn index_mut(&mut self, index: I) -> &mut Self::Output {
        &mut self.data[index]
    }
}
