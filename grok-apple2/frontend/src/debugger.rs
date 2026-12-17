//! Frontend execution policy and inspection data, independent of egui and transport.
//! Edits require pause and use side-effect-free core APIs; PC edits also require an instruction boundary.
//! Execution totals track completed instructions and frames since power-on, across CPU resets.
//! Raster steps stop at the next scanline boundary or blanking entry, even when starting in blanking.

use grok_6502::{
    State, StatusFlags,
    bus::{self, Bus},
    disassembler::Disassembler,
};
use grok_apple2_core::{Apple2, settings};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Cycle,
    Instruction,
    Scanline,
    Frame,
    Hbl,
    Vbl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    User,
    StepComplete(StepKind),
    Breakpoint(u16),
    CpuHalted,
    Reset,
    PowerCycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionState {
    Running,
    Stepping(StepKind),
    Paused(StopReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugCommand {
    Pause,
    Resume,
    Step(StepKind),
    Reset,
    AddBreakpoint(u16),
    EnableBreakpoint { address: u16, enabled: bool },
    RemoveBreakpoint(u16),
    Edit(DebugEdit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteRegister {
    S,
    A,
    X,
    Y,
    P,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFlag {
    N,
    V,
    E,
    B,
    D,
    I,
    Z,
    C,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusSignal {
    Sync,
    Rdy,
    Irq,
    Nmi,
    Res,
    So,
}

/// Validated write requests, applied only when dispatched to the paused machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugEdit {
    Pc(u16),
    Register {
        register: ByteRegister,
        value: u8,
    },
    StatusFlag {
        flag: StatusFlag,
        active: bool,
    },
    BusAddress(u16),
    BusData(u8),
    BusSignal {
        signal: BusSignal,
        active: bool,
    },
    BusRead(bool),
    Poke {
        space: MemorySpace,
        address: u16,
        value: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugError {
    NotPaused,
    DuplicateBreakpoint(u16),
    MissingBreakpoint(u16),
    EditRequiresPause,
    PcRequiresInstructionBoundary,
    PokeUnsupported(u16),
    MemoryOutOfBounds { space: MemorySpace, address: u16 },
}

impl fmt::Display for DebugError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPaused => write!(f, "Pause execution before stepping."),
            Self::DuplicateBreakpoint(address) => {
                write!(f, "A breakpoint at ${address:04X} already exists.")
            }
            Self::MissingBreakpoint(address) => {
                write!(f, "There is no breakpoint at ${address:04X}.")
            }
            Self::EditRequiresPause => write!(f, "Pause execution before editing machine state."),
            Self::PcRequiresInstructionBoundary => {
                write!(f, "Step to an instruction boundary before editing PC.")
            }
            Self::PokeUnsupported(address) => write!(
                f,
                "Side-effect-free poke is unsupported at ${address:04X}; no changes were made."
            ),
            Self::MemoryOutOfBounds { space, address } => write!(
                f,
                "Address ${address:04X} is outside {}.",
                match space {
                    MemorySpace::Mapped => "CPU-mapped memory",
                    MemorySpace::Ram => "physical RAM",
                    MemorySpace::Rom => "physical ROM",
                }
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemorySpace {
    Mapped,
    Ram,
    Rom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RegisterSnapshot {
    pub pc: u16,
    pub s: u8,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub p: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuState {
    Run,
    Reset,
    Halt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BusSnapshot {
    pub address: u16,
    pub data: u8,
    pub reading: bool,
    pub sync: bool,
    pub rdy: bool,
    pub irq: bool,
    pub nmi: bool,
    pub res: bool,
    pub so: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewKind {
    Next,
    Current,
    Fetching,
    Reset,
    Halted,
}

/// A CPU-mapped instruction row; decoded text is absent if any instruction byte is unreadable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CodeRow {
    pub address: u16,
    pub bytes: Vec<Option<u8>>,
    pub disassembly: Option<String>,
}

pub(crate) fn byte_text(byte: Option<u8>) -> String {
    byte.map_or_else(|| "??".to_owned(), |byte| format!("{byte:02X}"))
}

#[derive(Clone, Debug, Serialize)]
pub struct DebugSnapshot {
    pub execution: ExecutionState,
    pub total_cycles: u64,
    pub total_instructions: u64,
    pub total_frames: u64,
    pub registers: RegisterSnapshot,
    pub cpu_state: CpuState,
    pub half_cycle: u8,
    pub instruction_boundary: bool,
    pub instruction_address: Option<u16>,
    pub preview_kind: PreviewKind,
    pub bus: BusSnapshot,
    pub breakpoints: Vec<(u16, bool)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AdvanceResult {
    pub cycles: u32,
    pub frame_complete: bool,
    pub stopped: Option<StopReason>,
}

pub struct DebugController {
    execution: ExecutionState,
    total_cycles: u64,
    total_instructions: u64,
    total_frames: u64,
    breakpoints: BTreeMap<u16, bool>,
    skip_breakpoint: Option<u16>,
}

impl Default for DebugController {
    fn default() -> Self {
        Self {
            execution: ExecutionState::Running,
            total_cycles: 0,
            total_instructions: 0,
            total_frames: 0,
            breakpoints: BTreeMap::new(),
            skip_breakpoint: None,
        }
    }
}

impl DebugController {
    pub fn state(&self) -> ExecutionState {
        self.execution
    }

    pub fn is_running(&self) -> bool {
        self.execution == ExecutionState::Running
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.execution, ExecutionState::Paused(_))
    }

    pub fn command(
        &mut self,
        machine: &mut Apple2<'_>,
        command: DebugCommand,
    ) -> Result<(), DebugError> {
        match command {
            DebugCommand::Pause => self.execution = ExecutionState::Paused(StopReason::User),
            DebugCommand::Resume => {
                if !self.is_running() {
                    self.start(machine, ExecutionState::Running);
                }
            }
            DebugCommand::Step(kind) => {
                if !self.is_paused() {
                    return Err(DebugError::NotPaused);
                }
                self.start(machine, ExecutionState::Stepping(kind));
            }
            DebugCommand::Reset => {
                machine.reset();
                self.skip_breakpoint = None;
                if !self.is_running() {
                    self.execution = ExecutionState::Paused(StopReason::Reset);
                }
            }
            DebugCommand::AddBreakpoint(address) => {
                if self.breakpoints.contains_key(&address) {
                    return Err(DebugError::DuplicateBreakpoint(address));
                }
                self.breakpoints.insert(address, true);
            }
            DebugCommand::EnableBreakpoint { address, enabled } => {
                *self
                    .breakpoints
                    .get_mut(&address)
                    .ok_or(DebugError::MissingBreakpoint(address))? = enabled;
            }
            DebugCommand::RemoveBreakpoint(address) => {
                self.breakpoints
                    .remove(&address)
                    .ok_or(DebugError::MissingBreakpoint(address))?;
            }
            DebugCommand::Edit(edit) => {
                if !self.is_paused() {
                    return Err(DebugError::EditRequiresPause);
                }
                match edit {
                    DebugEdit::Pc(pc) => {
                        if !machine.cpu().is_instruction_boundary() {
                            return Err(DebugError::PcRequiresInstructionBoundary);
                        }
                        machine.cpu_mut().registers_mut().set_pc(pc);
                    }
                    DebugEdit::Register { register, value } => {
                        let registers = machine.cpu_mut().registers_mut();
                        match register {
                            ByteRegister::S => registers.set_s(value),
                            ByteRegister::A => registers.set_a(value),
                            ByteRegister::X => registers.set_x(value),
                            ByteRegister::Y => registers.set_y(value),
                            ByteRegister::P => {
                                registers.set_p(StatusFlags::from_bits_retain(value))
                            }
                        }
                    }
                    DebugEdit::StatusFlag { flag, active } => {
                        let registers = machine.cpu_mut().registers_mut();
                        let mut status = registers.p();
                        status.set(
                            match flag {
                                StatusFlag::N => StatusFlags::N,
                                StatusFlag::V => StatusFlags::V,
                                StatusFlag::E => StatusFlags::E,
                                StatusFlag::B => StatusFlags::B,
                                StatusFlag::D => StatusFlags::D,
                                StatusFlag::I => StatusFlags::I,
                                StatusFlag::Z => StatusFlags::Z,
                                StatusFlag::C => StatusFlags::C,
                            },
                            active,
                        );
                        registers.set_p(status);
                    }
                    DebugEdit::BusAddress(address) => machine.bus_mut().set_addr(address),
                    DebugEdit::BusData(data) => machine.bus_mut().set_data(data),
                    DebugEdit::BusRead(reading) => machine.bus_mut().set_op(if reading {
                        bus::Op::Read
                    } else {
                        bus::Op::Write
                    }),
                    DebugEdit::BusSignal { signal, active } => match signal {
                        BusSignal::Sync => machine.bus_mut().set_sync(active),
                        BusSignal::Rdy => machine.bus_mut().set_rdy(active),
                        BusSignal::Irq => machine.bus_mut().set_irq(active),
                        BusSignal::Nmi => machine.bus_mut().set_nmi(active),
                        BusSignal::Res => machine.bus_mut().set_res(active),
                        BusSignal::So => machine.bus_mut().set_so(active),
                    },
                    DebugEdit::Poke {
                        space,
                        address,
                        value,
                    } => {
                        let written = match space {
                            MemorySpace::Ram => machine.ram_mut().poke(address, value),
                            MemorySpace::Rom => machine.rom_mut().poke(address, value),
                            MemorySpace::Mapped => machine.poke(address, value),
                        };
                        written.ok_or(if space == MemorySpace::Mapped {
                            DebugError::PokeUnsupported(address)
                        } else {
                            DebugError::MemoryOutOfBounds { space, address }
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    fn start(&mut self, machine: &Apple2<'_>, execution: ExecutionState) {
        // Leave the stopped-at boundary once; a branch back to it must still break.
        self.skip_breakpoint = machine
            .cpu()
            .is_instruction_boundary()
            .then(|| machine.cpu().registers().pc());
        self.execution = execution;
    }

    pub fn power_cycled(&mut self) {
        self.total_cycles = 0;
        self.total_instructions = 0;
        self.total_frames = 0;
        self.skip_breakpoint = None;
        if !self.is_running() {
            self.execution = ExecutionState::Paused(StopReason::PowerCycle);
        }
    }

    fn breakpoint_at(&self, machine: &Apple2<'_>) -> Option<u16> {
        let cpu = machine.cpu();
        let pc = cpu.registers().pc();
        (cpu.is_instruction_boundary()
            && self.skip_breakpoint != Some(pc)
            && self.breakpoints.get(&pc) == Some(&true))
        .then_some(pc)
    }

    /// Advance at most one frame's worth of cycles, never rendering.
    /// Unfinished steps yield at frame boundaries and remain cancellable.
    pub fn advance(&mut self, machine: &mut Apple2<'_>) -> AdvanceResult {
        self.advance_with(machine, |_| {})
    }

    pub fn advance_with(
        &mut self,
        machine: &mut Apple2<'_>,
        mut before_cycle: impl FnMut(&mut Apple2<'_>),
    ) -> AdvanceResult {
        let mut result = AdvanceResult::default();
        if self.is_paused() {
            return result;
        }
        let mode = self.execution;
        for _ in 0..settings::CYCLES_PER_FRAME {
            let before = self
                .breakpoint_at(machine)
                .map(StopReason::Breakpoint)
                .or_else(|| {
                    (mode == ExecutionState::Stepping(StepKind::Instruction)
                        && machine.cpu().state() == State::Halt)
                        .then_some(StopReason::CpuHalted)
                });
            if let Some(reason) = before {
                result.stopped = Some(reason);
                break;
            }

            let timing_before = matches!(
                mode,
                ExecutionState::Stepping(StepKind::Scanline | StepKind::Hbl | StepKind::Vbl)
            )
            .then(|| machine.video().timing(machine.frame_cycle()));
            self.skip_breakpoint = None;
            let cpu_was_running = machine.cpu().state() == State::Run;
            before_cycle(machine);
            result.frame_complete = machine.step_cycle();
            result.cycles += 1;
            self.total_cycles += 1;
            if cpu_was_running && machine.cpu().is_instruction_boundary() {
                self.total_instructions += 1;
            }
            if result.frame_complete {
                self.total_frames += 1;
            }
            let video_step_complete = timing_before.is_some_and(|before| {
                let after = machine.video().timing(machine.frame_cycle());
                match mode {
                    ExecutionState::Stepping(StepKind::Scanline) => {
                        after.scanline != before.scanline
                    }
                    ExecutionState::Stepping(StepKind::Hbl) => !before.in_hbl && after.in_hbl,
                    ExecutionState::Stepping(StepKind::Vbl) => !before.in_vbl && after.in_vbl,
                    _ => false,
                }
            });

            result.stopped = self
                .breakpoint_at(machine)
                .map(StopReason::Breakpoint)
                .or_else(|| match mode {
                    ExecutionState::Stepping(StepKind::Cycle) => {
                        Some(StopReason::StepComplete(StepKind::Cycle))
                    }
                    ExecutionState::Stepping(StepKind::Instruction)
                        if machine.cpu().state() == State::Halt =>
                    {
                        Some(StopReason::CpuHalted)
                    }
                    ExecutionState::Stepping(StepKind::Instruction)
                        if machine.cpu().is_instruction_boundary() =>
                    {
                        Some(StopReason::StepComplete(StepKind::Instruction))
                    }
                    ExecutionState::Stepping(StepKind::Frame) if result.frame_complete => {
                        Some(StopReason::StepComplete(StepKind::Frame))
                    }
                    ExecutionState::Stepping(kind) if video_step_complete => {
                        Some(StopReason::StepComplete(kind))
                    }
                    _ => None,
                });
            if result.stopped.is_some() || result.frame_complete {
                break;
            }
        }
        if let Some(reason) = result.stopped {
            self.execution = ExecutionState::Paused(reason);
        }
        result
    }

    /// Read-only inspection; missing or unsupported bytes remain `None`.
    /// Mapped reads wrap at the end of the 16-bit CPU address space.
    pub fn read_memory(
        machine: &Apple2<'_>,
        space: MemorySpace,
        start: u16,
        count: u32,
    ) -> Vec<Option<u8>> {
        (0..count)
            .map(|offset| {
                let address = start.wrapping_add(offset as u16);
                match space {
                    MemorySpace::Mapped => machine.peek(address),
                    MemorySpace::Ram => machine.ram().peek(address),
                    MemorySpace::Rom => machine.rom().peek(address),
                }
            })
            .collect()
    }

    pub(crate) fn code_rows(machine: &Apple2<'_>, mut address: u16, count: usize) -> Vec<CodeRow> {
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let mut bytes = Vec::with_capacity(3);
            let mut binary = Vec::with_capacity(3);
            let mut decoded = None;
            // Read only until the core disassembler has a complete instruction.
            for offset in 0..3 {
                let byte = machine.peek(address.wrapping_add(offset));
                bytes.push(byte);
                let Some(byte) = byte else {
                    break;
                };
                binary.push(byte);
                if let Some(opcode) = Disassembler::disassemble(address, &binary)
                    .opcodes
                    .into_iter()
                    .next()
                {
                    decoded = Some(opcode);
                    break;
                }
            }
            let Some(opcode) = decoded else {
                rows.push(CodeRow {
                    address,
                    bytes,
                    disassembly: None,
                });
                // Do not guess the next boundary after an unreadable instruction.
                break;
            };
            let length =
                u16::try_from(opcode.length).expect("6502 instruction lengths fit in 16 bits");
            address = opcode.address.wrapping_add(length);
            rows.push(CodeRow {
                address: opcode.address,
                bytes,
                disassembly: Some(opcode.text),
            });
        }
        rows
    }

    pub fn snapshot(&self, machine: &Apple2<'_>) -> DebugSnapshot {
        let cpu = machine.cpu();
        let registers = cpu.registers();
        let (instruction_address, preview_kind) = match cpu.state() {
            State::Reset => (None, PreviewKind::Reset),
            State::Run if cpu.is_instruction_boundary() => {
                (Some(registers.pc()), PreviewKind::Next)
            }
            State::Run if cpu.half_cycle() == 1 => {
                (Some(registers.pc().wrapping_sub(1)), PreviewKind::Fetching)
            }
            state => (
                registers.ir().as_ref().map(|ir| ir.address()),
                if state == State::Halt {
                    PreviewKind::Halted
                } else {
                    PreviewKind::Current
                },
            ),
        };
        let bus = machine.bus();
        DebugSnapshot {
            execution: self.execution,
            total_cycles: self.total_cycles,
            total_instructions: self.total_instructions,
            total_frames: self.total_frames,
            registers: RegisterSnapshot {
                pc: registers.pc(),
                s: registers.s(),
                a: registers.a(),
                x: registers.x(),
                y: registers.y(),
                p: registers.p().bits(),
            },
            cpu_state: match cpu.state() {
                State::Run => CpuState::Run,
                State::Reset => CpuState::Reset,
                State::Halt => CpuState::Halt,
            },
            half_cycle: cpu.half_cycle(),
            instruction_boundary: cpu.is_instruction_boundary(),
            instruction_address,
            preview_kind,
            bus: BusSnapshot {
                address: bus.addr(),
                data: bus.data(),
                reading: bus.op() == grok_6502::bus::Op::Read,
                sync: bus.sync(),
                rdy: bus.rdy(),
                irq: bus.irq(),
                nmi: bus.nmi(),
                res: bus.res(),
                so: bus.so(),
            },
            breakpoints: self
                .breakpoints
                .iter()
                .map(|(&address, &enabled)| (address, enabled))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grok_apple2_core::peripheral::{Peripheral, Pins, language::LanguageCard};

    fn setup(program: &[u8]) -> (Box<Apple2<'static>>, DebugController) {
        let mut machine = Box::new(Apple2::new([0xea; 0x3000], [0; 0x800]));
        machine.load_ram_direct(0x800, program).unwrap();
        machine.reset_at(Some(0x800));
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 7);
        (machine, debugger)
    }

    fn code_rows(machine: &Apple2<'_>, debugger: &DebugController) -> Vec<CodeRow> {
        match debugger.snapshot(machine).instruction_address {
            Some(address) => DebugController::code_rows(machine, address, 6),
            None => Vec::new(),
        }
    }

    #[test]
    fn code_rows_decode_forward_from_the_current_or_next_instruction() {
        let program = [
            0xad, 0x34, 0x12, 0xa9, 0x42, 0xea, 0x4c, 0x00, 0x08, 0x20, 0x10, 0x30, 0xa2, 0x11,
            0x60, 0xd0, 0xfc, 0x00,
        ];
        let (mut machine, mut debugger) = setup(&program);
        let rows = code_rows(&machine, &debugger);
        assert_eq!(
            rows.iter().map(|row| row.address).collect::<Vec<_>>(),
            [0x800, 0x803, 0x805, 0x806, 0x809, 0x80c],
        );
        for (row, (bytes, text)) in rows.iter().zip([
            (&program[0..3], "LDA $1234"),
            (&program[3..5], "LDA #$42"),
            (&program[5..6], "NOP"),
            (&program[6..9], "JMP $0800"),
            (&program[9..12], "JSR $3010"),
            (&program[12..14], "LDX #$11"),
        ]) {
            assert_eq!(
                row.bytes,
                bytes.iter().copied().map(Some).collect::<Vec<_>>()
            );
            assert_eq!(row.disassembly.as_deref(), Some(text));
        }
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        debugger.advance(&mut machine);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.registers.pc, 0x801);
        assert_eq!(code_rows(&machine, &debugger)[0].address, 0x800);
        assert_eq!(snapshot.preview_kind, PreviewKind::Current);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(code_rows(&machine, &debugger)[0].address, 0x803);
        assert_eq!(snapshot.preview_kind, PreviewKind::Next);
    }

    #[test]
    fn code_rows_wrap_addresses_and_leave_unavailable_reads_and_machine_state_untouched() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        machine.load_ram_direct(0, &[0x11, 0x22, 0x33]).unwrap();
        machine.reset_at(Some(0xffff));
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let rows = code_rows(&machine, &debugger);
        assert_eq!(
            rows.iter().map(|row| row.address).collect::<Vec<_>>(),
            [0xffff, 0x0000, 0x0002, 0x0004, 0x0005, 0x0006],
        );
        assert_eq!(rows[0].bytes, [Some(0xea)]);
        assert_eq!(rows[1].bytes, [Some(0x11), Some(0x22)]);
        assert_eq!(rows[1].disassembly.as_deref(), Some("ORA ($22),Y"));

        machine.input(b'A', false, false);
        machine.reset_at(Some(0xc010));
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let before = (
            machine.frame_cycle(),
            machine.bus().addr(),
            machine.bus().data(),
        );
        let rows = code_rows(&machine, &debugger);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].address, 0xc010);
        assert_eq!(rows[0].bytes, [None]);
        assert!(rows[0].disassembly.is_none());
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(
            before,
            (
                machine.frame_cycle(),
                machine.bus().addr(),
                machine.bus().data()
            )
        );
    }

    #[test]
    fn disassembly_formats_merlin_operands_and_undocumented_mnemonics() {
        let cases: &[(&[u8], &str)] = &[
            (&[0x0a], "ASL"),
            (&[0xea], "NOP"),
            (&[0x00], "BRK"),
            (&[0xad, 0x34, 0x12], "LDA $1234"),
            (&[0xbd, 0x34, 0x12], "LDA $1234,X"),
            (&[0xb9, 0x34, 0x12], "LDA $1234,Y"),
            (&[0xa9, 0x42], "LDA #$42"),
            (&[0x6c, 0x34, 0x12], "JMP ($1234)"),
            (&[0xa1, 0x20], "LDA ($20,X)"),
            (&[0xb1, 0x20], "LDA ($20),Y"),
            (&[0xd0, 0xfc], "BNE $07FE"),
            (&[0xa5, 0x20], "LDA $20"),
            (&[0xb5, 0x20], "LDA $20,X"),
            (&[0xb6, 0x20], "LDX $20,Y"),
            (&[0x20, 0x34, 0x12], "JSR $1234"),
            (&[0x03, 0x20], "SLO ($20,X)"),
            (&[0x02], "JAM"),
            (&[0x1c, 0x34, 0x12], "NOP $1234,X"),
        ];
        for &(bytes, expected) in cases {
            let (machine, debugger) = setup(bytes);
            let rows = code_rows(&machine, &debugger);
            assert_eq!(rows[0].disassembly.as_deref(), Some(expected));
            assert_eq!(
                rows[0].bytes,
                bytes.iter().copied().map(Some).collect::<Vec<_>>()
            );
            assert_eq!(rows[1].address, 0x800 + bytes.len() as u16);
        }
    }

    #[test]
    fn disassembly_operands_and_signed_branch_targets_wrap_at_16_bits() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        machine.rom_mut().poke(0xffff, 0x20).unwrap();
        machine.load_ram_direct(0, &[0x34, 0x12, 0xea]).unwrap();
        debugger
            .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(0xffff)))
            .unwrap();
        let rows = code_rows(&machine, &debugger);
        assert_eq!(rows[0].bytes, [Some(0x20), Some(0x34), Some(0x12)]);
        assert_eq!(rows[0].disassembly.as_deref(), Some("JSR $1234"));
        assert_eq!(rows[1].address, 2);
        assert_eq!(rows[1].disassembly.as_deref(), Some("NOP"));
        for (address, offset, expected) in [
            (0x0800_u16, 0x7f, "BNE $0881"),
            (0x0800, 0x80, "BNE $0782"),
            (0xfffe, 0x01, "BNE $0001"),
            (0x0000, 0xfd, "BNE $FFFF"),
        ] {
            machine.poke(address, 0xd0).unwrap();
            machine.poke(address.wrapping_add(1), offset).unwrap();
            debugger
                .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(address)))
                .unwrap();
            assert_eq!(
                code_rows(&machine, &debugger)[0].disassembly.as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn disassembly_preserves_missing_operands_without_guessing_bytes_or_clocking_io() {
        for (address, byte, expected) in [
            (0xc00e, 0xad, vec![Some(0xad), Some(0xad), None]),
            (0xc00f, 0xad, vec![Some(0xad), None]),
            (0xc00f, 0xa9, vec![Some(0xa9), None]),
            (0xc00f, 0xd0, vec![Some(0xd0), None]),
        ] {
            let (mut machine, mut debugger) = setup(&[0xea]);
            machine.poke(0xc000, byte).unwrap();
            debugger
                .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(address)))
                .unwrap();
            let before = (
                machine.frame_cycle(),
                machine.bus().addr(),
                machine.bus().data(),
                debugger.total_cycles,
            );
            let rows = code_rows(&machine, &debugger);
            assert!(rows[0].disassembly.is_none());
            assert_eq!(rows[0].bytes, expected);
            assert_eq!(rows.len(), 1);
            assert_eq!(machine.peek(0xc000), Some(byte));
            assert_eq!(
                before,
                (
                    machine.frame_cycle(),
                    machine.bus().addr(),
                    machine.bus().data(),
                    debugger.total_cycles
                )
            );
        }
    }

    #[test]
    fn disassembly_keeps_complete_instructions_before_unreadable_memory() {
        for (address, byte, expected) in [
            (0xc00f, 0xea, "NOP"),
            (0xc00e, 0xa9, "LDA #$A9"),
            (0xc00d, 0xad, "LDA $ADAD"),
        ] {
            let (mut machine, mut debugger) = setup(&[0xea]);
            machine.poke(0xc000, byte).unwrap();
            debugger
                .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(address)))
                .unwrap();
            let rows = code_rows(&machine, &debugger);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].address, address);
            assert_eq!(rows[0].disassembly.as_deref(), Some(expected));
            assert_eq!(
                rows[0].bytes,
                vec![Some(byte); usize::from(0xc010 - address)]
            );
            assert_eq!(rows[1].address, 0xc010);
            assert_eq!(rows[1].bytes, [None]);
            assert!(rows[1].disassembly.is_none());
            assert_eq!(machine.peek(0xc000), Some(byte));
        }
    }

    #[test]
    fn cycle_instruction_and_frame_steps_count_exact_cycles_and_render_only_on_request() {
        let (mut machine, mut debugger) = setup(&[0xa9, 0x42, 0xea]);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 0);
        assert_eq!(debugger.snapshot(&machine).total_frames, 0);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert_eq!(result.cycles, 1);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.total_cycles, 8);
        assert_eq!(snapshot.total_instructions, 0);
        assert_eq!(snapshot.total_frames, 0);
        assert_eq!(snapshot.instruction_address, Some(0x800));
        assert_eq!(snapshot.registers.pc, 0x801);
        assert_eq!(snapshot.preview_kind, PreviewKind::Current);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 1);
        assert_eq!(machine.cpu().registers().a(), 0x42);
        assert_eq!(debugger.snapshot(&machine).instruction_address, Some(0x802));
        assert_eq!(debugger.snapshot(&machine).preview_kind, PreviewKind::Next);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 1);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        let remaining = settings::CYCLES_PER_FRAME - machine.frame_cycle();
        let result = debugger.advance(&mut machine);
        assert_eq!(result.cycles, u32::from(remaining));
        assert!(result.frame_complete);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.total_frames, 1);
        assert_eq!(
            debugger.snapshot(&machine).total_cycles,
            u64::from(settings::CYCLES_PER_FRAME)
        );
        assert!(debugger.is_paused());
        assert_eq!(debugger.advance(&mut machine).cycles, 0);
        assert_eq!(
            debugger.snapshot(&machine).total_instructions,
            snapshot.total_instructions
        );
        assert_eq!(debugger.snapshot(&machine).total_frames, 1);
    }

    #[test]
    fn raster_steps_stop_at_exact_boundaries_including_blanking_and_frame_wrap() {
        let frame = settings::CYCLES_PER_FRAME;
        for (kind, start, target, expected_cycles) in [
            (StepKind::Scanline, 0, 65, 65),
            (StepKind::Scanline, 6 * 65, 7 * 65, 65),
            (StepKind::Scanline, 6 * 65 + 24, 7 * 65, 41),
            (StepKind::Scanline, frame - 1, 0, 1),
            (StepKind::Hbl, 0, 64, 64),
            (StepKind::Hbl, 24, 64, 40),
            (StepKind::Hbl, 63, 64, 1),
            (StepKind::Hbl, 64, 65 + 64, 65),
            (StepKind::Hbl, frame - 2, frame - 1, 1),
            (StepKind::Hbl, frame - 1, 64, 65),
            (StepKind::Vbl, 0, 198 * 65, 198 * 65),
            (StepKind::Vbl, 6 * 65, 198 * 65, 192 * 65),
            (StepKind::Vbl, 198 * 65 - 1, 198 * 65, 1),
            (StepKind::Vbl, 198 * 65, 198 * 65, frame),
            (StepKind::Vbl, frame - 1, 198 * 65, 198 * 65 + 1),
        ] {
            let (mut machine, mut debugger) = setup(&[0xe8, 0x4c, 0x00, 0x08]);
            while machine.frame_cycle() != start {
                machine.step_cycle();
            }
            let before = debugger.snapshot(&machine);
            debugger
                .command(&mut machine, DebugCommand::Step(kind))
                .unwrap();
            assert_eq!(machine.frame_cycle(), start);
            let mut cycles = 0;
            let mut frames = 0;
            for _ in 0..2 {
                let result = debugger.advance(&mut machine);
                cycles += result.cycles;
                frames += u64::from(result.frame_complete);
                if debugger.is_paused() {
                    assert_eq!(result.stopped, Some(StopReason::StepComplete(kind)));
                    break;
                }
                assert!(result.frame_complete);
                assert_eq!(result.stopped, None);
            }
            assert_eq!(cycles, u32::from(expected_cycles), "{kind:?} from {start}");
            assert_eq!(machine.frame_cycle(), target, "{kind:?} from {start}");
            assert_eq!(
                debugger.state(),
                ExecutionState::Paused(StopReason::StepComplete(kind))
            );
            let after = debugger.snapshot(&machine);
            assert_eq!(
                after.total_cycles - before.total_cycles,
                u64::from(expected_cycles)
            );
            assert_eq!(after.total_frames - before.total_frames, frames);
            assert_eq!(
                frames,
                (u64::from(start) + u64::from(expected_cycles)) / u64::from(frame)
            );
            assert_eq!(debugger.advance(&mut machine).cycles, 0);
        }
    }

    #[test]
    fn raster_steps_honor_breakpoints_even_at_the_requested_boundary() {
        for (kind, start, expected_cycles) in [
            (StepKind::Scanline, 7, 2),
            (StepKind::Hbl, 7, 2),
            (StepKind::Vbl, 7, 2),
            (StepKind::Hbl, 61, 3),
        ] {
            let (mut machine, mut debugger) = setup(&[0xea, 0x4c, 0x00, 0x08]);
            while machine.frame_cycle() != start {
                machine.step_cycle();
            }
            debugger
                .command(&mut machine, DebugCommand::AddBreakpoint(0x801))
                .unwrap();
            debugger
                .command(&mut machine, DebugCommand::Step(kind))
                .unwrap();
            let result = debugger.advance(&mut machine);
            assert_eq!(result.cycles, expected_cycles);
            assert_eq!(result.stopped, Some(StopReason::Breakpoint(0x801)));
            assert_eq!(
                debugger.state(),
                ExecutionState::Paused(StopReason::Breakpoint(0x801))
            );
            assert!(machine.cpu().is_instruction_boundary());
            assert_eq!(machine.cpu().registers().pc(), 0x801);
        }
    }

    #[test]
    fn vbl_step_yields_at_frame_wrap_and_can_be_cancelled_or_restarted() {
        let (mut machine, mut debugger) = setup(&[0xea, 0x4c, 0x00, 0x08]);
        let vbl_start = 198 * 65;
        while machine.frame_cycle() != vbl_start {
            machine.step_cycle();
        }
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Vbl))
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert_eq!(
            result.cycles,
            u32::from(settings::CYCLES_PER_FRAME - vbl_start)
        );
        assert!(result.frame_complete);
        assert_eq!(result.stopped, None);
        assert_eq!(debugger.state(), ExecutionState::Stepping(StepKind::Vbl));
        assert_eq!(machine.frame_cycle(), 0);
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 0);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Vbl))
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert_eq!(result.cycles, u32::from(vbl_start));
        assert!(!result.frame_complete);
        assert_eq!(
            result.stopped,
            Some(StopReason::StepComplete(StepKind::Vbl))
        );
        assert_eq!(machine.frame_cycle(), vbl_start);
    }

    #[test]
    fn running_counts_completed_instructions_exactly_across_frame_boundaries() {
        let (mut machine, mut debugger) = setup(&[0xea, 0x4c, 0x00, 0x08]);
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        for frames in 1..=2 {
            assert!(debugger.advance(&mut machine).frame_complete);
            let snapshot = debugger.snapshot(&machine);
            let instruction_cycles = snapshot.total_cycles - 7;
            let completed_loops = instruction_cycles / 5;
            let trailing_nop = u64::from(instruction_cycles % 5 >= 2);
            assert_eq!(
                snapshot.total_instructions,
                completed_loops * 2 + trailing_nop
            );
            assert_eq!(snapshot.total_frames, frames);
            assert_eq!(
                snapshot.total_cycles,
                frames * u64::from(settings::CYCLES_PER_FRAME)
            );
        }
    }

    #[test]
    fn breakpoints_ignore_operand_pc_and_stop_before_executing_target() {
        let (mut machine, mut debugger) = setup(&[0xa9, 0x42, 0xe8, 0x4c, 0x02, 0x08]);
        for address in [0x801, 0x802] {
            debugger
                .command(&mut machine, DebugCommand::AddBreakpoint(address))
                .unwrap();
        }
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert_eq!(result.cycles, 2);
        assert_eq!(result.stopped, Some(StopReason::Breakpoint(0x802)));
        assert_eq!(machine.cpu().registers().a(), 0x42);
        assert_eq!(machine.cpu().registers().x(), 0);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 1);
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert_eq!(result.cycles, 5);
        assert_eq!(result.stopped, Some(StopReason::Breakpoint(0x802)));
        assert_eq!(machine.cpu().registers().x(), 1);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 3);
    }

    #[test]
    fn frame_steps_honor_breakpoints_and_disabled_breakpoints_do_not_stop() {
        let (mut machine, mut debugger) = setup(&[0xea, 0x4c, 0x00, 0x08]);
        debugger
            .command(&mut machine, DebugCommand::AddBreakpoint(0x801))
            .unwrap();
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert_eq!(
            debugger.advance(&mut machine).stopped,
            Some(StopReason::Breakpoint(0x801))
        );
        debugger
            .command(
                &mut machine,
                DebugCommand::EnableBreakpoint {
                    address: 0x801,
                    enabled: false,
                },
            )
            .unwrap();
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert!(debugger.advance(&mut machine).frame_complete);
        assert_eq!(
            debugger.state(),
            ExecutionState::Paused(StopReason::StepComplete(StepKind::Frame))
        );
    }

    #[test]
    fn reset_preserves_execution_totals_and_power_cycle_preserves_breakpoints() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert!(debugger.advance(&mut machine).frame_complete);
        let before = debugger.snapshot(&machine);
        assert!(before.total_instructions > 0);
        assert_eq!(before.total_frames, 1);
        debugger
            .command(&mut machine, DebugCommand::AddBreakpoint(0x800))
            .unwrap();
        debugger.command(&mut machine, DebugCommand::Reset).unwrap();
        let reset = debugger.snapshot(&machine);
        assert_eq!(reset.total_cycles, before.total_cycles);
        assert_eq!(reset.total_instructions, before.total_instructions);
        assert_eq!(reset.total_frames, before.total_frames);
        assert_eq!(reset.preview_kind, PreviewKind::Reset);
        assert!(code_rows(&machine, &debugger).is_empty());
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 7);
        assert_eq!(
            debugger.snapshot(&machine).total_instructions,
            before.total_instructions
        );
        assert_eq!(
            debugger.snapshot(&machine).total_frames,
            before.total_frames
        );
        debugger.power_cycled();
        assert_eq!(debugger.snapshot(&machine).total_cycles, 0);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 0);
        assert_eq!(debugger.snapshot(&machine).total_frames, 0);
        assert_eq!(debugger.snapshot(&machine).breakpoints, vec![(0x800, true)]);
        assert!(debugger.is_paused());
    }

    #[test]
    fn edits_require_pause_and_do_not_mutate_a_running_or_stepping_machine() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        let mut edits = vec![
            DebugEdit::Pc(0xabcd),
            DebugEdit::BusAddress(0xc030),
            DebugEdit::BusData(0xff),
            DebugEdit::BusRead(false),
            DebugEdit::BusRead(true),
        ];
        edits.extend(
            [
                ByteRegister::S,
                ByteRegister::A,
                ByteRegister::X,
                ByteRegister::Y,
                ByteRegister::P,
            ]
            .map(|register| DebugEdit::Register {
                register,
                value: 0x55,
            }),
        );
        edits.extend(
            [
                StatusFlag::N,
                StatusFlag::V,
                StatusFlag::E,
                StatusFlag::B,
                StatusFlag::D,
                StatusFlag::I,
                StatusFlag::Z,
                StatusFlag::C,
            ]
            .map(|flag| DebugEdit::StatusFlag { flag, active: true }),
        );
        edits.extend(
            [
                BusSignal::Sync,
                BusSignal::Rdy,
                BusSignal::Irq,
                BusSignal::Nmi,
                BusSignal::Res,
                BusSignal::So,
            ]
            .map(|signal| DebugEdit::BusSignal {
                signal,
                active: false,
            }),
        );
        edits.extend(
            [MemorySpace::Mapped, MemorySpace::Ram, MemorySpace::Rom].map(|space| {
                DebugEdit::Poke {
                    space,
                    address: 0xd000,
                    value: 0x42,
                }
            }),
        );
        let before = debugger.snapshot(&machine);
        let ram = machine.ram()[..].to_vec();
        let rom = machine.rom()[..].to_vec();
        let frame_cycle = machine.frame_cycle();
        let before_rows = code_rows(&machine, &debugger);
        for mode in [
            ExecutionState::Running,
            ExecutionState::Stepping(StepKind::Instruction),
        ] {
            debugger.execution = mode;
            for &edit in &edits {
                assert_eq!(
                    debugger.command(&mut machine, DebugCommand::Edit(edit)),
                    Err(DebugError::EditRequiresPause)
                );
                assert_eq!(debugger.state(), mode);
                let after = debugger.snapshot(&machine);
                assert_eq!(after.registers, before.registers);
                assert_eq!(after.bus, before.bus);
                assert_eq!(after.half_cycle, before.half_cycle);
                assert_eq!(after.total_cycles, before.total_cycles);
                assert_eq!(machine.frame_cycle(), frame_cycle);
                assert_eq!(code_rows(&machine, &debugger), before_rows);
                assert_eq!(machine.ram()[..], ram);
                assert_eq!(machine.rom()[..], rom);
            }
        }
    }

    #[test]
    fn pc_edits_require_boundaries_and_next_step_uses_the_new_address() {
        let (mut machine, mut debugger) = setup(&[0xa9, 0x42]);
        machine.load_ram_direct(0x900, &[0xea]).unwrap();
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        debugger
            .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(0x900)))
            .unwrap();
        let after = debugger.snapshot(&machine);
        assert_eq!(after.registers.pc, 0x900);
        assert_eq!(after.instruction_address, Some(0x900));
        assert_eq!(code_rows(&machine, &debugger)[0].address, 0x900);
        assert_eq!(after.bus, before.bus);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(machine.frame_cycle(), frame_cycle);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 2);
        assert_eq!(machine.cpu().registers().pc(), 0x901);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        debugger.advance(&mut machine);
        for state in [State::Run, State::Reset, State::Halt] {
            match state {
                State::Run => {}
                State::Reset => machine.reset(),
                State::Halt => machine.cpu_mut().halt(),
            }
            let before = debugger.snapshot(&machine);
            let frame_cycle = machine.frame_cycle();
            assert_eq!(
                debugger.command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(0xabcd))),
                Err(DebugError::PcRequiresInstructionBoundary)
            );
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
            assert_eq!(after.cpu_state, before.cpu_state);
            assert_eq!(after.half_cycle, before.half_cycle);
            assert_eq!(after.instruction_address, before.instruction_address);
            assert_eq!(after.total_cycles, before.total_cycles);
            assert_eq!(machine.frame_cycle(), frame_cycle);
        }
    }

    #[test]
    fn mapped_pokes_dispatch_to_storage_without_clocking_or_io_side_effects() {
        use grok_apple2_core::peripheral::disk::ControllerCard;

        let (mut machine, mut debugger) = setup(&[0xea]);
        machine.insert_peripheral(
            Box::new(ControllerCard::new(
                [0xea; 0x100],
                settings::CPU_CLK_SPEED as usize,
            )),
            6,
        );
        machine.input(b'A', false, false);
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        for (address, value) in [
            (0x20, 0xa7),
            (0xbfff, 0xb6),
            (0xc000, 0xc2),
            (0xd000, 0xc5),
            (0xffff, 0xd4),
            (0xc6aa, 0x5a),
        ] {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space: MemorySpace::Mapped,
                        address,
                        value,
                    }),
                )
                .unwrap();
            assert_eq!(machine.peek(address), Some(value));
        }
        let ram = machine.ram()[..].to_vec();
        let rom = machine.rom()[..].to_vec();
        for address in [0xc010, 0xc030, 0xc050, 0xc0e0, 0xcfff] {
            assert_eq!(
                debugger.command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space: MemorySpace::Mapped,
                        address,
                        value: 0xff,
                    })
                ),
                Err(DebugError::PokeUnsupported(address))
            );
        }
        let after = debugger.snapshot(&machine);
        assert_eq!(after.registers, before.registers);
        assert_eq!(after.bus, before.bus);
        assert_eq!(after.half_cycle, before.half_cycle);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(after.total_instructions, before.total_instructions);
        assert_eq!(after.total_frames, before.total_frames);
        assert_eq!(machine.frame_cycle(), frame_cycle);
        assert_eq!(machine.peek(0xc000), Some(0xc2));
        assert_eq!(machine.ram()[..], ram);
        assert_eq!(machine.rom()[..], rom);
        assert_eq!(machine.peek(0xc6aa), Some(0x5a));
    }

    #[test]
    fn mapped_pokes_follow_language_card_write_mapping_and_physical_rom_bypasses_it() {
        let (mut machine, mut debugger) = setup(&[0xad, 0x83, 0xc0, 0xad, 0x83, 0xc0]);
        machine.insert_peripheral(Box::new(LanguageCard::new()), 0);
        for _ in 0..2 {
            debugger
                .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
                .unwrap();
            debugger.advance(&mut machine);
        }
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        for (space, address, value) in [
            (MemorySpace::Mapped, 0xd000, 0x55),
            (MemorySpace::Rom, 0xd000, 0xa7),
        ] {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space,
                        address,
                        value,
                    }),
                )
                .unwrap();
        }
        assert_eq!(machine.peek(0xd000), Some(0x55));
        assert_eq!(machine.rom().peek(0xd000), Some(0xa7));
        assert_eq!(
            debugger.command(
                &mut machine,
                DebugCommand::Edit(DebugEdit::Poke {
                    space: MemorySpace::Mapped,
                    address: 0xc080,
                    value: 0,
                })
            ),
            Err(DebugError::PokeUnsupported(0xc080))
        );
        debugger
            .command(
                &mut machine,
                DebugCommand::Edit(DebugEdit::Poke {
                    space: MemorySpace::Mapped,
                    address: 0xd001,
                    value: 0x66,
                }),
            )
            .unwrap();
        assert_eq!(machine.peek(0xd000), Some(0x55));
        assert_eq!(machine.peek(0xd001), Some(0x66));
        assert_eq!(machine.rom().peek(0xd001), Some(0xea));
        let after = debugger.snapshot(&machine);
        assert_eq!(after.registers, before.registers);
        assert_eq!(after.bus, before.bus);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(machine.frame_cycle(), frame_cycle);
    }

    #[test]
    fn paused_register_and_flag_edits_apply_without_advancing_the_instruction() {
        let (mut machine, mut debugger) = setup(&[0xa9, 0x42]);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        debugger.advance(&mut machine);
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        for (register, value) in [
            (ByteRegister::S, 0x80),
            (ByteRegister::A, 0x11),
            (ByteRegister::X, 0x22),
            (ByteRegister::Y, 0x33),
            (ByteRegister::P, 0xa5),
        ] {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Register { register, value }),
                )
                .unwrap();
        }
        assert_eq!(
            debugger.snapshot(&machine).registers,
            RegisterSnapshot {
                pc: before.registers.pc,
                s: 0x80,
                a: 0x11,
                x: 0x22,
                y: 0x33,
                p: 0xa5,
            }
        );
        let mut expected = 0xa5_u8;
        for (flag, mask) in [
            (StatusFlag::N, 0x80),
            (StatusFlag::V, 0x40),
            (StatusFlag::E, 0x20),
            (StatusFlag::B, 0x10),
            (StatusFlag::D, 0x08),
            (StatusFlag::I, 0x04),
            (StatusFlag::Z, 0x02),
            (StatusFlag::C, 0x01),
        ] {
            for active in [false, true] {
                debugger
                    .command(
                        &mut machine,
                        DebugCommand::Edit(DebugEdit::StatusFlag { flag, active }),
                    )
                    .unwrap();
                if active {
                    expected |= mask;
                } else {
                    expected &= !mask;
                }
                assert_eq!(machine.cpu().registers().p().bits(), expected);
            }
        }
        let after = debugger.snapshot(&machine);
        assert_eq!(after.execution, before.execution);
        assert_eq!(after.cpu_state, before.cpu_state);
        assert_eq!(after.half_cycle, before.half_cycle);
        assert_eq!(after.instruction_address, before.instruction_address);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(after.total_instructions, before.total_instructions);
        assert_eq!(after.total_frames, before.total_frames);
        assert_eq!(machine.frame_cycle(), frame_cycle);
    }

    #[test]
    fn paused_bus_edits_apply_without_clocking_or_writing_memory() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        let reset_edge = machine.bus().res_edge();
        for edit in [
            DebugEdit::BusAddress(0x20),
            DebugEdit::BusData(0x5a),
            DebugEdit::BusRead(false),
        ] {
            debugger
                .command(&mut machine, DebugCommand::Edit(edit))
                .unwrap();
        }
        let signals = [
            BusSignal::Sync,
            BusSignal::Rdy,
            BusSignal::Irq,
            BusSignal::Nmi,
            BusSignal::Res,
            BusSignal::So,
        ];
        for signal in signals {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::BusSignal {
                        signal,
                        active: true,
                    }),
                )
                .unwrap();
        }
        assert_eq!(
            debugger.snapshot(&machine).bus,
            BusSnapshot {
                address: 0x20,
                data: 0x5a,
                reading: false,
                sync: true,
                rdy: true,
                irq: true,
                nmi: true,
                res: true,
                so: true,
            }
        );
        for signal in signals {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::BusSignal {
                        signal,
                        active: false,
                    }),
                )
                .unwrap();
        }
        debugger
            .command(&mut machine, DebugCommand::Edit(DebugEdit::BusRead(true)))
            .unwrap();
        let after = debugger.snapshot(&machine);
        assert!(after.bus.reading);
        assert!(!after.bus.sync && !after.bus.rdy && !after.bus.irq);
        assert!(!after.bus.nmi && !after.bus.res && !after.bus.so);
        assert_eq!(after.registers, before.registers);
        assert_eq!(after.half_cycle, before.half_cycle);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(after.total_instructions, before.total_instructions);
        assert_eq!(after.total_frames, before.total_frames);
        assert_eq!(machine.frame_cycle(), frame_cycle);
        assert_eq!(machine.bus().res_edge(), reset_edge);
        assert_eq!(machine.ram().peek(0x20), Some(0));
    }

    #[test]
    fn paused_physical_pokes_use_cpu_addresses_and_reject_out_of_bounds() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        let before = debugger.snapshot(&machine);
        let frame_cycle = machine.frame_cycle();
        for (space, address, value) in [
            (MemorySpace::Ram, 0x0000, 0xa7),
            (MemorySpace::Ram, 0xbfff, 0xb6),
            (MemorySpace::Rom, 0xd000, 0xc5),
            (MemorySpace::Rom, 0xffff, 0xd4),
        ] {
            debugger
                .command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space,
                        address,
                        value,
                    }),
                )
                .unwrap();
            assert_eq!(
                DebugController::read_memory(&machine, space, address, 1),
                [Some(value)]
            );
        }
        let ram = machine.ram()[..].to_vec();
        let rom = machine.rom()[..].to_vec();
        for (space, address) in [
            (MemorySpace::Ram, 0xc000),
            (MemorySpace::Ram, 0xffff),
            (MemorySpace::Rom, 0x0000),
            (MemorySpace::Rom, 0xcfff),
        ] {
            assert_eq!(
                debugger.command(
                    &mut machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space,
                        address,
                        value: 0xff
                    }),
                ),
                Err(DebugError::MemoryOutOfBounds { space, address })
            );
        }
        let after = debugger.snapshot(&machine);
        assert_eq!(after.registers, before.registers);
        assert_eq!(after.bus, before.bus);
        assert_eq!(after.half_cycle, before.half_cycle);
        assert_eq!(after.total_cycles, before.total_cycles);
        assert_eq!(after.total_instructions, before.total_instructions);
        assert_eq!(after.total_frames, before.total_frames);
        assert_eq!(machine.frame_cycle(), frame_cycle);
        assert_eq!(machine.ram()[..], ram);
        assert_eq!(machine.rom()[..], rom);
    }

    #[test]
    fn command_errors_do_not_change_execution_or_breakpoint_state() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        for kind in [
            StepKind::Cycle,
            StepKind::Instruction,
            StepKind::Scanline,
            StepKind::Frame,
            StepKind::Hbl,
            StepKind::Vbl,
        ] {
            assert_eq!(
                debugger.command(&mut machine, DebugCommand::Step(kind)),
                Err(DebugError::NotPaused)
            );
        }
        assert!(debugger.is_running());
        debugger
            .command(&mut machine, DebugCommand::AddBreakpoint(0x800))
            .unwrap();
        assert_eq!(
            debugger.command(&mut machine, DebugCommand::AddBreakpoint(0x800)),
            Err(DebugError::DuplicateBreakpoint(0x800))
        );
        assert_eq!(
            debugger.command(&mut machine, DebugCommand::RemoveBreakpoint(0x801)),
            Err(DebugError::MissingBreakpoint(0x801))
        );
        assert_eq!(debugger.snapshot(&machine).breakpoints, vec![(0x800, true)]);
    }

    struct HoldReady;

    impl Peripheral for HoldReady {
        fn tick(&mut self, bus: &mut dyn Bus, _: &mut Pins) {
            bus.set_rdy(false);
        }
        fn io_select(&mut self, _: &mut dyn Bus, _: &mut Pins) {}
        fn device_select(&mut self, _: &mut dyn Bus, _: &mut Pins) {}
        fn io_strobe(&mut self, _: &mut dyn Bus, _: &mut Pins) {}
        fn peek_rom(&self, _: u16) -> Option<u8> {
            None
        }
        fn peek_io(&self, _: u16) -> Option<u8> {
            None
        }
        fn peek_strobe(&self, _: u16) -> Option<u8> {
            None
        }
        fn peek_inh(&self, _: u16) -> Option<u8> {
            None
        }
        fn poke_rom(&mut self, _: u16, _: u8) -> Option<()> {
            None
        }
        fn poke_io(&mut self, _: u16, _: u8) -> Option<()> {
            None
        }
        fn poke_strobe(&mut self, _: u16, _: u8) -> Option<()> {
            None
        }
        fn poke_inh(&mut self, _: u16, _: u8) -> Option<()> {
            None
        }
    }

    #[test]
    fn raster_steps_keep_hardware_clocking_with_a_halted_or_stalled_cpu() {
        for stalled in [false, true] {
            let (mut machine, mut debugger) = setup(&[0x02]);
            if stalled {
                machine.insert_peripheral(Box::new(HoldReady), 1);
            } else {
                debugger
                    .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
                    .unwrap();
                assert_eq!(
                    debugger.advance(&mut machine).stopped,
                    Some(StopReason::CpuHalted)
                );
            }
            let instructions = debugger.snapshot(&machine).total_instructions;
            for kind in [StepKind::Scanline, StepKind::Hbl, StepKind::Vbl] {
                debugger
                    .command(&mut machine, DebugCommand::Step(kind))
                    .unwrap();
                let result = debugger.advance(&mut machine);
                assert!(result.cycles > 0);
                assert_eq!(result.stopped, Some(StopReason::StepComplete(kind)));
                assert_eq!(debugger.snapshot(&machine).total_instructions, instructions);
                let timing = machine.video().timing(machine.frame_cycle());
                match kind {
                    StepKind::Scanline => assert_eq!(timing.cycle, 0),
                    StepKind::Hbl => assert_eq!(timing.cycle, 64),
                    StepKind::Vbl => assert_eq!(timing.scanline, 198),
                    _ => unreachable!(),
                }
            }
        }
    }

    #[test]
    fn stalled_instruction_yields_and_can_be_cancelled() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        machine.insert_peripheral(Box::new(HoldReady), 1);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        let result = debugger.advance(&mut machine);
        assert!(result.cycles <= u32::from(settings::CYCLES_PER_FRAME));
        assert!(result.frame_complete);
        assert_eq!(result.stopped, None);
        assert_eq!(debugger.snapshot(&machine).total_instructions, 0);
        assert_eq!(debugger.snapshot(&machine).total_frames, 1);
        assert_eq!(
            debugger.state(),
            ExecutionState::Stepping(StepKind::Instruction)
        );
        assert_eq!(
            debugger.snapshot(&machine).preview_kind,
            PreviewKind::Fetching
        );
        assert_eq!(debugger.snapshot(&machine).instruction_address, Some(0x800));
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 0);
    }

    #[test]
    fn halted_cpu_finishes_instruction_step_but_frame_step_keeps_hardware_clocking() {
        let (mut machine, mut debugger) = setup(&[0x02]);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        assert_eq!(
            debugger.advance(&mut machine).stopped,
            Some(StopReason::CpuHalted)
        );
        let instructions = debugger.snapshot(&machine).total_instructions;
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert!(debugger.advance(&mut machine).frame_complete);
        assert_eq!(debugger.snapshot(&machine).total_instructions, instructions);
        assert_eq!(debugger.snapshot(&machine).total_frames, 1);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert!(debugger.advance(&mut machine).frame_complete);
        assert_eq!(debugger.snapshot(&machine).total_instructions, instructions);
        assert_eq!(debugger.snapshot(&machine).total_frames, 2);
    }

    #[test]
    fn memory_queries_distinguish_physical_rom_and_overlay_and_preserve_keyboard() {
        let (mut machine, mut debugger) = setup(&[
            0xad, 0x83, 0xc0, 0xad, 0x83, 0xc0, 0xa9, 0x55, 0x8d, 0x00, 0xd0, 0x4c, 0x0b, 0x08,
        ]);
        machine.insert_peripheral(Box::new(LanguageCard::new()), 0);
        for _ in 0..4 {
            debugger
                .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
                .unwrap();
            debugger.advance(&mut machine);
        }
        assert_eq!(
            DebugController::read_memory(&machine, MemorySpace::Mapped, 0xd000, 1),
            vec![Some(0x55)]
        );
        assert_eq!(
            DebugController::read_memory(&machine, MemorySpace::Rom, 0xd000, 1),
            vec![Some(0xea)]
        );
        assert_eq!(
            DebugController::read_memory(&machine, MemorySpace::Ram, 0xd000, 1),
            vec![None]
        );
        machine.reset_at(Some(0xd000));
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let rows = code_rows(&machine, &debugger);
        assert_eq!(rows[0].address, 0xd000);
        assert_eq!(rows[0].bytes, [Some(0x55), Some(0)]);
        assert_eq!(rows[0].disassembly.as_deref(), Some("EOR $00,X"));
        machine.input(b'A', false, false);
        let before = debugger.snapshot(&machine).total_cycles;
        assert_eq!(
            DebugController::read_memory(&machine, MemorySpace::Mapped, 0xc010, 1),
            vec![None]
        );
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(debugger.snapshot(&machine).total_cycles, before);
    }
}
