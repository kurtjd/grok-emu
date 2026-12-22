//! MOS 6502 emulator.
#![cfg_attr(not(any(feature = "std", test)), no_std)]

pub mod bus;
#[cfg(feature = "std")]
pub mod disassembler;
mod dispatch;
mod instructions;
pub mod opcodes;
#[cfg(test)]
mod tests;

use bitflags::bitflags;
use bus::Bus;

const STACK_OFFSET: u16 = 0x0100;
const RESET_VECTOR: u16 = 0xFFFC;
const INTR_VECTOR: u16 = 0xFFFE;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Reset,
    #[default]
    Run,
    Halt,
}

bitflags! {
    #[derive(Default, Clone, Copy)]
    pub struct StatusFlags: u8 {
        const N = 1 << 7;   // Negative
        const V = 1 << 6;   // Overflow
        const E = 1 << 5;   // Extension (unused, but initialized to 1)
        const B = 1 << 4;   // Break
        const D = 1 << 3;   // Decimal
        const I = 1 << 2;   // Interrupt Disable
        const Z = 1 << 1;   // Zero
        const C = 1 << 0;   // Carry
    }
}

/// Instruction register to hold the current opcode being executed,
/// as well as the address of the beginning of the instruction.
#[derive(Clone, Copy)]
pub struct InstructionReg {
    pub(crate) addr: u16,
    pub(crate) opcode: &'static opcodes::Opcode,
}

impl InstructionReg {
    /// Returns the address pointing to the beginning (first byte)
    /// of the currently executing instruction.
    pub fn address(&self) -> u16 {
        self.addr
    }
}

// Stuff just used by the emulator internally, but not used by instructions directly
#[derive(Default, Clone, Copy)]
struct Internal {
    // Scratch mainly for holding intermediate values between ticks during instruction execution
    scratch: [u8; 2],
    scratch2: [u8; 2],

    ir: Option<InstructionReg>,

    // Holds the last set reset address
    rstaddr: Option<u16>,
}

/// All registers of the 6502.
#[derive(Clone, Copy, Default)]
pub struct Registers {
    pc: u16,            // Program counter
    s: u8,              // Stack pointer
    a: u8,              // Accumulator
    x: u8,              // X register
    y: u8,              // Y register
    p: StatusFlags,     // Status
    internal: Internal, // Private registers not used by instructions
}

impl Registers {
    /// Return the contents of the `PC` register (Program Counter).
    pub fn pc(&self) -> u16 {
        self.pc
    }

    /// Set the contents of the `PC` register (Program Counter).
    pub fn set_pc(&mut self, pc: u16) {
        self.pc = pc
    }

    /// Return the contents of the `S` register (Stack Pointer).
    pub fn s(&self) -> u8 {
        self.s
    }

    /// Set the contents of the `S` register (Stack Pointer).
    pub fn set_s(&mut self, s: u8) {
        self.s = s
    }

    /// Return the contents of the `A` register (Accumulator).
    pub fn a(&self) -> u8 {
        self.a
    }

    /// Set the contents of the `A` register (Accumulator).
    pub fn set_a(&mut self, a: u8) {
        self.a = a
    }

    /// Return the contents of the `X` register (X Index).
    pub fn x(&self) -> u8 {
        self.x
    }

    /// Set the contents of the `X` register (X Index).
    pub fn set_x(&mut self, x: u8) {
        self.x = x
    }

    /// Return the contents of the `Y` register (Y Index).
    pub fn y(&self) -> u8 {
        self.y
    }

    /// Set the contents of the `Y` register (Y Index).
    pub fn set_y(&mut self, y: u8) {
        self.y = y
    }

    /// Return the contents of the `P` register (Status Flags).
    pub fn p(&self) -> StatusFlags {
        self.p
    }

    /// Set the contents of the `P` register (Status Flags).
    pub fn set_p(&mut self, p: StatusFlags) {
        self.p = p
    }

    /// Return a reference to the contents of the internal instruction register.
    ///
    /// **Note**: This is not an actual 6502 register, but is useful to callers.
    pub fn ir(&self) -> &Option<InstructionReg> {
        &self.internal.ir
    }
}

/// A clock-phase stepped MOS 6502 emulator.
#[derive(Default)]
pub struct Cpu {
    state: State,
    registers: Registers,
    hcycle: u8,
}

impl Cpu {
    /// Create a new instance of the CPU in the [`State::Run`] state.
    ///
    /// The reset sequence should be performed to initialize CPU.
    pub fn new() -> Self {
        Self::default()
    }

    /// Put the CPU in the [`State::Reset`] state, which will cause it
    /// to begin the 7 cycle (14 tick) reset sequence on next tick.
    ///
    /// This is also called automatically if the RES pin on the bus transitions from
    /// the active state to inactive state.
    ///
    /// This will jump to the last set address via [`Self::reset_at`].
    pub fn reset(&mut self, bus: &mut dyn Bus) {
        self.state = State::Reset;
        self.hcycle = 0;
        self.registers.internal.ir = None;

        // Disable interrupts flag and extension bit should be set
        self.registers.p = StatusFlags::E | StatusFlags::I;

        bus.set_sync(false);
    }

    /// Similar to [`Self::reset`], but specifies an address to jump to upon reset.
    ///
    /// If not specified, the CPU will fetch the reset vector from the typical location in ROM.
    pub fn reset_at(&mut self, bus: &mut dyn Bus, addr: Option<u16>) {
        self.registers.internal.rstaddr = addr;
        self.reset(bus);
    }

    /// Put the CPU in the [`State::Halt`] state, which will cause it to do nothing every tick.
    ///
    /// The only way to recover from the halt state is to reset the CPU
    /// (either from a reset signal on the bus or by calling `reset()` directly).
    pub fn halt(&mut self) {
        self.state = State::Halt;
    }

    /// Advance the CPU state by one clock phase (half-cycle).
    ///
    /// Bus activity can be observed after the first clock phase by other hardware
    /// (such as memory placing data on the bus) which the CPU can then react to
    /// in the second clock phase.
    pub fn tick(&mut self, bus: &mut dyn Bus) {
        // When RST goes active, the CPU enters a halt state
        // Only when it goes back inactive does the reset sequence actually begin
        match bus.res_edge() {
            Some(true) => self.halt(),
            Some(false) => self.reset(bus),
            None => (),
        }

        // An active edge of SO tells us we should set the overflow flag
        if bus.so_edge() == Some(true) {
            self.registers.p.insert(StatusFlags::V);
        }

        // If RDY is inactive and we are on the second clock phase of a read cycle,
        // we need to pause until it goes active again
        if !self.hcycle.is_multiple_of(2) && !bus.rdy() && bus.op() == bus::Op::Read {
            return;
        }

        // We start T0 at hcycle 1 (instead of 0) really for ergonomic reasons
        self.hcycle += 1;

        match self.state {
            State::Reset => match self.hcycle {
                // T0 (Dummy fetch)
                1..=2 => self.fetch(bus),

                // T1 (Dummy read)
                3 => self.fetch_pc(bus),
                4 => (),

                // T2 (Fake push)
                5 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
                6 => self.registers.s = self.registers.s.wrapping_sub(1),

                // T3 (Fake push)
                7 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
                8 => self.registers.s = self.registers.s.wrapping_sub(1),

                // T4 (Fake push)
                9 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
                10 => self.registers.s = self.registers.s.wrapping_sub(1),

                // T5 (Fetch reset vector low byte)
                11 => bus.start_read(RESET_VECTOR),
                12 => self.registers.internal.scratch[0] = bus.data(),

                // T6 (Fetch reset vector high byte + jump)
                13 => bus.start_read(RESET_VECTOR + 1),
                14 => {
                    self.registers.internal.scratch[1] = bus.data();
                    // If reset requested a specific address, discard the reset vector and jump
                    self.registers.pc = self
                        .registers
                        .internal
                        .rstaddr
                        .unwrap_or(u16::from_le_bytes(self.registers.internal.scratch));
                    self.state = State::Run;
                    self.end_instruction();
                }

                _ => unreachable!(),
            },
            State::Run => {
                // SYNC should be active for the first cycle (half-cycles 1 and 2)
                // then go inactive on the next cycle (3rd half-cycle)
                if self.hcycle == 1 {
                    bus.set_sync(true);
                } else if self.hcycle == 3 {
                    bus.set_sync(false);
                }

                match self.hcycle {
                    // T0 (Fetch opcode)
                    1..=2 => self.fetch(bus),

                    // T1+
                    3.. => self.dispatch(bus),
                    _ => unreachable!(),
                }
            }
            State::Halt => self.hcycle = 0,
        }
    }

    /// Returns the current [`State`] of the CPU.
    pub fn state(&self) -> State {
        self.state
    }

    /// Returns a reference to the [`Registers`] of the CPU.
    pub fn registers(&self) -> &Registers {
        &self.registers
    }

    /// Returns a mutable reference to the [`Registers`] of the CPU.
    pub fn registers_mut(&mut self) -> &mut Registers {
        &mut self.registers
    }

    /// Returns the half-cycle of the currently executing instruction of the CPU.
    pub fn half_cycle(&self) -> u8 {
        self.hcycle
    }

    /// Returns `true` if the CPU is currently at an instruction boundary
    /// (as in, it has just completed the previous instruction and is about to start a new one).
    pub fn is_instruction_boundary(&self) -> bool {
        self.state == State::Run && self.hcycle == 0
    }

    fn end_instruction(&mut self) {
        self.hcycle = 0;
    }

    fn stack_push(&mut self, bus: &mut dyn Bus, data: u8) {
        bus.start_write(STACK_OFFSET + self.registers.s as u16, data);
        self.registers.s = self.registers.s.wrapping_sub(1);
    }

    fn stack_pop(&mut self, bus: &mut dyn Bus) {
        self.registers.s = self.registers.s.wrapping_add(1);
        bus.start_read(STACK_OFFSET + self.registers.s as u16);
    }

    fn fetch_pc(&mut self, bus: &mut dyn Bus) {
        bus.start_read(self.registers.pc);
        self.registers.pc = self.registers.pc.wrapping_add(1);
    }

    fn fetch(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T0 (Fetch opcode)
            1 => self.fetch_pc(bus),
            2 => {
                if self.state == State::Run {
                    self.registers.internal.ir = Some(InstructionReg {
                        addr: self.registers.pc.wrapping_sub(1),
                        opcode: &opcodes::OPCODES[bus.data() as usize],
                    })
                }
            }
            _ => unreachable!(),
        }
    }
}
