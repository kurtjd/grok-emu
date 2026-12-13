//! Frontend execution policy and inspection data, independent of egui and transport.
//! Edit commands are paused-only requests and return `WriteUnsupported` until core writes exist.
//! Execution totals track completed instructions and frames since power-on, across CPU resets.

use grok_6502::{State, bus::Bus};
use grok_apple2_core::{Apple2, settings};
use std::collections::BTreeMap;
use std::fmt;

const CODE_ROWS: u16 = 6;
// Temporary byte windows, not decoded instruction boundaries.
const CODE_ROW_BYTES: u16 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    Cycle,
    Instruction,
    Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    User,
    StepComplete(StepKind),
    Breakpoint(u16),
    CpuHalted,
    Reset,
    PowerCycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Validated write requests. These must never be treated as applied until the core supports them.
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
    WriteUnsupported,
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
            Self::WriteUnsupported => {
                write!(
                    f,
                    "Core write support is not implemented yet; no changes were made."
                )
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemorySpace {
    Mapped,
    Ram,
    Rom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterSnapshot {
    pub pc: u16,
    pub s: u8,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub p: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuState {
    Run,
    Reset,
    Halt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Next,
    Current,
    Fetching,
    Reset,
    Halted,
}

/// A memory-mapped code row, with optional decoded text for future disassembly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeRow {
    pub address: u16,
    pub bytes: Vec<Option<u8>>,
    pub disassembly: Option<String>,
}

#[derive(Clone, Debug)]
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
    pub code_rows: Vec<CodeRow>,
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
            DebugCommand::Edit(_edit) => {
                if !self.is_paused() {
                    return Err(DebugError::EditRequiresPause);
                }
                // TODO: Apply register, flag, bus, and mapped/physical memory edits via core poke APIs.
                // Do not simulate a write with bus cycles, RAM loading, or changes to UI snapshots.
                return Err(DebugError::WriteUnsupported);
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
    /// Long instruction steps yield at frame boundaries and remain cancellable.
    pub fn advance(&mut self, machine: &mut Apple2<'_>) -> AdvanceResult {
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

            self.skip_breakpoint = None;
            let cpu_was_running = machine.cpu().state() == State::Run;
            result.frame_complete = machine.step_cycle();
            result.cycles += 1;
            self.total_cycles += 1;
            if cpu_was_running && machine.cpu().is_instruction_boundary() {
                self.total_instructions += 1;
            }
            if result.frame_complete {
                self.total_frames += 1;
            }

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
        count: u16,
    ) -> Vec<Option<u8>> {
        (0..count)
            .map(|offset| {
                let address = start.wrapping_add(offset);
                match space {
                    MemorySpace::Mapped => machine.peek(address),
                    MemorySpace::Ram => machine.ram().peek(address),
                    MemorySpace::Rom => machine.rom().peek(address),
                }
            })
            .collect()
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
            code_rows: match instruction_address {
                Some(start) => (0..CODE_ROWS)
                    .map(|row| {
                        let address = start.wrapping_add(row * CODE_ROW_BYTES);
                        CodeRow {
                            address,
                            bytes: Self::read_memory(
                                machine,
                                MemorySpace::Mapped,
                                address,
                                CODE_ROW_BYTES,
                            ),
                            disassembly: None,
                        }
                    })
                    .collect(),
                None => Vec::new(),
            },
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

    #[test]
    fn code_rows_follow_the_instruction_start_in_forward_three_byte_chunks() {
        let program = [
            0xad, 0x34, 0x12, 0xa9, 0x42, 0xea, 0x4c, 0x00, 0x08, 0x20, 0x10, 0x30, 0xa2, 0x11,
            0x60, 0xd0, 0xfc, 0x00,
        ];
        let (mut machine, mut debugger) = setup(&program);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(
            snapshot
                .code_rows
                .iter()
                .map(|row| row.address)
                .collect::<Vec<_>>(),
            [0x800, 0x803, 0x806, 0x809, 0x80c, 0x80f],
        );
        for (row, bytes) in snapshot.code_rows.iter().zip(program.chunks(3)) {
            assert_eq!(
                row.bytes,
                bytes.iter().copied().map(Some).collect::<Vec<_>>()
            );
            assert!(row.disassembly.is_none());
        }
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        debugger.advance(&mut machine);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.registers.pc, 0x801);
        assert_eq!(snapshot.code_rows[0].address, 0x800);
        assert_eq!(snapshot.preview_kind, PreviewKind::Current);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.code_rows[0].address, 0x803);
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
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(
            snapshot
                .code_rows
                .iter()
                .map(|row| row.address)
                .collect::<Vec<_>>(),
            [0xffff, 0x0002, 0x0005, 0x0008, 0x000b, 0x000e],
        );
        assert_eq!(
            snapshot.code_rows[0].bytes,
            [Some(0xea), Some(0x11), Some(0x22)]
        );
        assert_eq!(snapshot.code_rows[1].bytes, [Some(0x33), Some(0), Some(0)]);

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
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.code_rows.len(), 6);
        assert!(
            snapshot
                .code_rows
                .iter()
                .all(|row| row.bytes.iter().all(Option::is_none))
        );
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
        assert!(reset.code_rows.is_empty());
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
    fn pending_edits_are_pause_guarded_and_never_mutate_the_machine() {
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
        for mode in [
            ExecutionState::Running,
            ExecutionState::Paused(StopReason::User),
            ExecutionState::Stepping(StepKind::Instruction),
        ] {
            debugger.execution = mode;
            for &edit in &edits {
                let expected = if debugger.is_paused() {
                    DebugError::WriteUnsupported
                } else {
                    DebugError::EditRequiresPause
                };
                assert_eq!(
                    debugger.command(&mut machine, DebugCommand::Edit(edit)),
                    Err(expected)
                );
                assert_eq!(debugger.state(), mode);
                let after = debugger.snapshot(&machine);
                assert_eq!(after.registers, before.registers);
                assert_eq!(after.bus, before.bus);
                assert_eq!(after.half_cycle, before.half_cycle);
                assert_eq!(after.total_cycles, before.total_cycles);
                assert_eq!(machine.frame_cycle(), frame_cycle);
                assert_eq!(after.code_rows, before.code_rows);
                assert_eq!(machine.ram()[..], ram);
                assert_eq!(machine.rom()[..], rom);
            }
        }
    }

    #[test]
    fn command_errors_do_not_change_execution_or_breakpoint_state() {
        let (mut machine, mut debugger) = setup(&[0xea]);
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        assert_eq!(
            debugger.command(&mut machine, DebugCommand::Step(StepKind::Cycle)),
            Err(DebugError::NotPaused)
        );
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
        let snapshot = debugger.snapshot(&machine);
        assert_eq!(snapshot.code_rows[0].address, 0xd000);
        assert_eq!(snapshot.code_rows[0].bytes, [Some(0x55), Some(0), Some(0)]);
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
