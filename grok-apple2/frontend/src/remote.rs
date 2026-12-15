use crate::audio::Machine;
use crate::debugger::{
    BusSignal, ByteRegister, DebugCommand, DebugController, DebugEdit, DebugError, MemorySpace,
    StatusFlag, StepKind,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use grok_6502::StatusFlags;
use grok_apple2_core::{Apple2, settings};
use grok_dbg::{Command, CommandResult, CommandSpec, DebugError as RemoteError, Image, Reply};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::Cursor;

const MAX_INPUT: usize = 4096;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub unit: StepKind,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BreakpointAddress {
    pub address: u16,
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CpuFlagsWrite {
    pub n: Option<bool>,
    pub v: Option<bool>,
    pub e: Option<bool>,
    pub b: Option<bool>,
    pub d: Option<bool>,
    pub i: Option<bool>,
    pub z: Option<bool>,
    pub c: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CpuWrite {
    pub pc: Option<u16>,
    pub s: Option<u8>,
    pub a: Option<u8>,
    pub x: Option<u8>,
    pub y: Option<u8>,
    /// Full status byte; mutually exclusive with individual flag changes.
    pub p: Option<u8>,
    #[serde(default)]
    pub flags: CpuFlagsWrite,
}

impl CpuWrite {
    fn edits(self) -> Result<Vec<DebugEdit>, RemoteError> {
        let flags: Vec<_> = [
            (StatusFlag::N, self.flags.n),
            (StatusFlag::V, self.flags.v),
            (StatusFlag::E, self.flags.e),
            (StatusFlag::B, self.flags.b),
            (StatusFlag::D, self.flags.d),
            (StatusFlag::I, self.flags.i),
            (StatusFlag::Z, self.flags.z),
            (StatusFlag::C, self.flags.c),
        ]
        .into_iter()
        .filter_map(|(flag, active)| active.map(|active| DebugEdit::StatusFlag { flag, active }))
        .collect();
        if self.p.is_some() && !flags.is_empty() {
            return Err(RemoteError::invalid(
                "Specify either p or individual flags, not both",
            ));
        }
        let mut edits = Vec::new();
        if let Some(pc) = self.pc {
            edits.push(DebugEdit::Pc(pc));
        }
        for (register, value) in [
            (ByteRegister::S, self.s),
            (ByteRegister::A, self.a),
            (ByteRegister::X, self.x),
            (ByteRegister::Y, self.y),
            (ByteRegister::P, self.p),
        ] {
            if let Some(value) = value {
                edits.push(DebugEdit::Register { register, value });
            }
        }
        edits.extend(flags);
        Ok(edits)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusWrite {
    pub address: Option<u16>,
    pub data: Option<u8>,
    pub reading: Option<bool>,
    pub sync: Option<bool>,
    pub rdy: Option<bool>,
    pub irq: Option<bool>,
    pub nmi: Option<bool>,
    pub res: Option<bool>,
    pub so: Option<bool>,
}

impl BusWrite {
    fn edits(self) -> Vec<DebugEdit> {
        let mut edits = Vec::new();
        if let Some(address) = self.address {
            edits.push(DebugEdit::BusAddress(address));
        }
        if let Some(data) = self.data {
            edits.push(DebugEdit::BusData(data));
        }
        if let Some(reading) = self.reading {
            edits.push(DebugEdit::BusRead(reading));
        }
        for (signal, active) in [
            (BusSignal::Sync, self.sync),
            (BusSignal::Rdy, self.rdy),
            (BusSignal::Irq, self.irq),
            (BusSignal::Nmi, self.nmi),
            (BusSignal::Res, self.res),
            (BusSignal::So, self.so),
        ] {
            if let Some(active) = active {
                edits.push(DebugEdit::BusSignal { signal, active });
            }
        }
        edits
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryRead {
    pub space: MemorySpace,
    pub address: u16,
    /// Number of bytes, at most 65536. Reads must not wrap.
    pub count: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryWrite {
    pub space: MemorySpace,
    pub address: u16,
    /// One or more bytes. The entire range must fit without wrapping.
    pub bytes: Vec<u8>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Disassemble {
    pub address: u16,
    /// Number of instructions, from 1 through 256.
    pub count: u16,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BinaryFormat {
    Raw,
    Dos33,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BinaryLoad {
    pub format: BinaryFormat,
    /// Required for raw binaries; omitted for DOS 3.3 headered binaries.
    pub address: Option<u16>,
    pub data_base64: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareRole {
    System,
    Character,
    Disk2,
    Ssc,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwareLoad {
    pub role: FirmwareRole,
    pub data_base64: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeripheralKind {
    Language,
    Disk2,
    Ssc,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SerialSettings {
    pub sw1: u8,
    pub sw2: u8,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeripheralInsert {
    pub slot: u8,
    pub kind: PeripheralKind,
    /// Optional DIP switch values for an SSC. No remote host-path access.
    pub serial: Option<SerialSettings>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub slot: u8,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaFormat {
    Dsk,
    Po,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaInsert {
    pub slot: u8,
    pub name: String,
    pub format: MediaFormat,
    /// Exactly 143360 decoded bytes (35 tracks, 16 sectors).
    pub data_base64: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextInput {
    pub text: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyInput {
    /// One printable Apple II key, or enter, escape, backspace, left, right.
    pub key: String,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub ctrl: bool,
}

#[derive(Deserialize)]
#[serde(tag = "name", content = "arguments", rename_all = "snake_case")]
pub enum Request {
    MachineDescribe(Empty),
    MachineInspect(Empty),
    MachineReset(Empty),
    MachinePowerCycle(Empty),
    ExecutionPause(Empty),
    ExecutionResume(Empty),
    ExecutionStep(Step),
    CpuRead(Empty),
    CpuWrite(CpuWrite),
    BusRead(Empty),
    BusWrite(BusWrite),
    BreakpointList(Empty),
    BreakpointAdd(BreakpointAddress),
    BreakpointRemove(BreakpointAddress),
    BreakpointEnable(BreakpointAddress),
    BreakpointDisable(BreakpointAddress),
    MemoryRead(MemoryRead),
    MemoryWrite(MemoryWrite),
    CodeDisassemble(Disassemble),
    BinaryLoad(BinaryLoad),
    FirmwareLoad(FirmwareLoad),
    PeripheralList(Empty),
    PeripheralInsert(PeripheralInsert),
    PeripheralRemove(Slot),
    MediaInsert(MediaInsert),
    InputType(TextInput),
    InputPress(KeyInput),
    InputClear(Empty),
    VideoRead(Empty),
    DisplayCapture(Empty),
    DisplayReadText(Empty),
}

impl Request {
    pub fn parse(command: Command) -> Result<Self, RemoteError> {
        parse(json!({"name": command.name, "arguments": command.arguments}))
    }

    pub fn debug_command(&self) -> Option<DebugCommand> {
        match self {
            Self::ExecutionPause(_) => Some(DebugCommand::Pause),
            Self::ExecutionResume(_) => Some(DebugCommand::Resume),
            Self::MachineReset(_) => Some(DebugCommand::Reset),
            Self::ExecutionStep(args) => Some(DebugCommand::Step(args.unit)),
            Self::BreakpointAdd(args) => Some(DebugCommand::AddBreakpoint(args.address)),
            Self::BreakpointRemove(args) => Some(DebugCommand::RemoveBreakpoint(args.address)),
            Self::BreakpointEnable(args) => Some(DebugCommand::EnableBreakpoint {
                address: args.address,
                enabled: true,
            }),
            Self::BreakpointDisable(args) => Some(DebugCommand::EnableBreakpoint {
                address: args.address,
                enabled: false,
            }),
            _ => None,
        }
    }
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, RemoteError> {
    serde_json::from_value(value).map_err(|error| RemoteError::invalid(error.to_string()))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new::<Empty>(
            "machine_describe",
            "Describe the machine, firmware, slots, media, memory spaces, and supported capabilities.",
            true,
        ),
        CommandSpec::new::<Empty>(
            "machine_inspect",
            "Read CPU registers, flags, bus, instruction phase, execution state, counters, breakpoints, and queued input.",
            true,
        ),
        CommandSpec::new::<Empty>(
            "machine_reset",
            "Reset the CPU and clear queued input, preserving RAM, peripherals, and execution totals.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "machine_power_cycle",
            "Power cycle, clearing volatile state and queued input but retaining configured firmware/cards/media.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "execution_pause",
            "Pause execution or cancel a stalled step.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "execution_resume",
            "Resume execution, honoring enabled breakpoints.",
            false,
        ),
        CommandSpec::new::<Step>(
            "execution_step",
            "While paused, start one cycle/instruction/scanline/frame/HBL/VBL step. Accepted is not completed: poll machine_inspect until paused; breakpoints can interrupt. execution_pause cancels a stalled step.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "cpu_read",
            "Read CPU registers, individual flags, CPU state, instruction phase, and instruction-boundary status without advancing.",
            true,
        ),
        CommandSpec::new::<CpuWrite>(
            "cpu_write",
            "While paused, patch specified CPU registers/flags and return cpu_read data. Unspecified fields are unchanged. PC requires an instruction boundary; p and individual flags are mutually exclusive.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "bus_read",
            "Read the CPU bus address, data, direction, and signals without side effects.",
            true,
        ),
        CommandSpec::new::<BusWrite>(
            "bus_write",
            "While paused, patch specified bus fields and return bus_read data. Does not execute a bus transaction or advance time.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "breakpoint_list",
            "List execution breakpoint addresses and enabled states.",
            true,
        ),
        CommandSpec::new::<BreakpointAddress>(
            "breakpoint_add",
            "Add an enabled execution breakpoint at an address.",
            false,
        ),
        CommandSpec::new::<BreakpointAddress>(
            "breakpoint_remove",
            "Remove an execution breakpoint at an address.",
            false,
        ),
        CommandSpec::new::<BreakpointAddress>(
            "breakpoint_enable",
            "Enable an existing execution breakpoint.",
            false,
        ),
        CommandSpec::new::<BreakpointAddress>(
            "breakpoint_disable",
            "Disable an existing execution breakpoint.",
            false,
        ),
        CommandSpec::new::<MemoryRead>(
            "memory_read",
            "Read CPU-mapped or physical RAM/ROM without side effects. Unreadable bytes are null. Addresses/counts are decimal JSON integers.",
            true,
        ),
        CommandSpec::new::<MemoryWrite>(
            "memory_write",
            "While paused, write a byte array to mapped or physical RAM/ROM without clocking I/O. Ranges never wrap. Physical ranges are validated before writing. Unsupported mapped writes return an error with bytes_written and failed_address details; earlier bytes may already have changed.",
            false,
        ),
        CommandSpec::new::<Disassemble>(
            "code_disassemble",
            "Decode CPU-mapped instructions without side effects, stopping at unreadable bytes.",
            true,
        ),
        CommandSpec::new::<BinaryLoad>(
            "binary_load",
            "While paused, load a base64 raw or DOS 3.3 binary into main RAM. Does not reset, change PC, or resume.",
            false,
        ),
        CommandSpec::new::<FirmwareLoad>(
            "firmware_load",
            "While paused, replace firmware and power cycle. Sizes: system=12288, character=2048, disk2=256, ssc=2048 bytes. Retained across later power cycles.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "peripheral_list",
            "List peripheral slots, installed card kinds, and media.",
            true,
        ),
        CommandSpec::new::<PeripheralInsert>(
            "peripheral_insert",
            "While paused, insert/replace a card in slot 0-7, optionally configuring SSC DIP switches. Replacing removes its media and resets that card. Remote SSC insertion is Unix-only and uses a non-privileged PTY.",
            false,
        ),
        CommandSpec::new::<Slot>(
            "peripheral_remove",
            "While paused, remove a card and any inserted media from a slot.",
            false,
        ),
        CommandSpec::new::<MediaInsert>(
            "media_insert",
            "While paused, insert a 143360-byte DSK/PO into a Disk II card's drive 1. WOZ and true disk eject are not exposed by this adapter.",
            false,
        ),
        CommandSpec::new::<TextInput>(
            "input_type",
            "Queue up to 4096 supported Apple II characters. Newlines become Return. Delivery waits for the keyboard latch to be consumed; never implicitly resumes.",
            false,
        ),
        CommandSpec::new::<KeyInput>(
            "input_press",
            "Queue one Apple II key with optional Shift/Ctrl. Delivery requires advancing the machine.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "input_clear",
            "Clear undelivered queued input; does not alter a key already in the hardware latch.",
            false,
        ),
        CommandSpec::new::<Empty>(
            "video_read",
            "Inspect text/graphics switches, selected page, raster timing, blanking, and next video fetch.",
            true,
        ),
        CommandSpec::new::<Empty>(
            "display_capture",
            "Capture native 280x192 PNG pixels at the current cycle without advancing. Mid-frame captures can be partially updated.",
            true,
        ),
        CommandSpec::new::<Empty>(
            "display_read_text",
            "Decode active text rows and inverse/flash attributes using standard Apple II character codes; not OCR or authoritative for a custom character ROM.",
            true,
        ),
    ]
}

pub fn debug_error(error: DebugError) -> RemoteError {
    let code = match error {
        DebugError::NotPaused | DebugError::EditRequiresPause => "requires_pause",
        DebugError::PcRequiresInstructionBoundary => "requires_instruction_boundary",
        DebugError::DuplicateBreakpoint(_) => "duplicate_breakpoint",
        DebugError::MissingBreakpoint(_) => "missing_breakpoint",
        DebugError::PokeUnsupported(_) => "unsupported",
        DebugError::MemoryOutOfBounds { .. } => "out_of_bounds",
    };
    RemoteError::new(code, error.to_string())
}

pub fn require_pause(debugger: &DebugController) -> Result<(), RemoteError> {
    if !debugger.is_paused() {
        return Err(RemoteError::new(
            "requires_pause",
            "Pause execution before changing machine state",
        ));
    }
    Ok(())
}

pub fn decode_data(data: &str, max: usize) -> Result<Vec<u8>, RemoteError> {
    if data.len() > max.div_ceil(3) * 4 {
        return Err(RemoteError::invalid(
            "Encoded data exceeds the operation's size limit",
        ));
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|error| RemoteError::invalid(format!("Invalid base64: {error}")))?;
    if bytes.len() > max {
        return Err(RemoteError::invalid(
            "Decoded data exceeds the operation's size limit",
        ));
    }
    Ok(bytes)
}

#[derive(Default)]
pub struct InputQueue(VecDeque<QueuedKey>);

enum QueuedKey {
    Character { byte: u8, shift: bool, ctrl: bool },
    Arrow { right: bool },
}

impl InputQueue {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn deliver(&mut self, machine: &mut Apple2<'_>) {
        if self.0.is_empty() {
            return;
        }
        if machine.peek(0xc000).is_some_and(|byte| byte & 0x80 == 0) {
            match self.0.pop_front() {
                Some(QueuedKey::Character { byte, shift, ctrl }) => {
                    machine.input(byte, shift, ctrl)
                }
                Some(QueuedKey::Arrow { right }) => machine.input_arrow(right),
                None => {}
            }
        }
    }

    fn push(&mut self, keys: Vec<QueuedKey>) -> Result<(), RemoteError> {
        if self.0.len() + keys.len() > MAX_INPUT {
            return Err(RemoteError::new(
                "busy",
                "Input queue limit is 4096 keys; no input was queued",
            ));
        }
        self.0.extend(keys);
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), RemoteError> {
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        let mut keys = Vec::new();
        for ch in normalized.chars() {
            if !ch.is_ascii() || !supported_character(ch as u8) {
                return Err(RemoteError::invalid(format!(
                    "Unsupported Apple II character: {ch:?}; no input was queued"
                )));
            }
            keys.push(QueuedKey::Character {
                byte: ch as u8,
                shift: false,
                ctrl: false,
            });
            if keys.len() > MAX_INPUT {
                return Err(RemoteError::invalid(
                    "Text exceeds 4096 keys; no input was queued",
                ));
            }
        }
        self.push(keys)
    }

    fn key(&mut self, args: KeyInput) -> Result<(), RemoteError> {
        let key = match args.key.as_str() {
            "left" | "right" if !args.shift && !args.ctrl => QueuedKey::Arrow {
                right: args.key == "right",
            },
            "enter" => QueuedKey::Character {
                byte: b'\r',
                shift: args.shift,
                ctrl: args.ctrl,
            },
            "escape" => QueuedKey::Character {
                byte: 0x1b,
                shift: args.shift,
                ctrl: args.ctrl,
            },
            "backspace" => QueuedKey::Character {
                byte: 0x08,
                shift: args.shift,
                ctrl: args.ctrl,
            },
            text if text.len() == 1 && text.is_ascii() => {
                let byte = text.as_bytes()[0];
                // These shifted keys become unsupported punctuation in the core.
                if !supported_character(byte) || (args.shift && matches!(byte, b'[' | b']' | b'\\'))
                {
                    return Err(RemoteError::invalid("Unsupported Apple II key"));
                }
                QueuedKey::Character {
                    byte,
                    shift: args.shift,
                    ctrl: args.ctrl,
                }
            }
            _ => {
                return Err(RemoteError::invalid(
                    "Expected one supported key or enter/escape/backspace/left/right",
                ));
            }
        };
        self.push(vec![key])
    }
}

fn supported_character(byte: u8) -> bool {
    matches!(byte.to_ascii_uppercase(), b' '..=b'_' | 0x08 | 0x1b | b'\r')
}

pub fn status(machine: &Machine, debugger: &DebugController, input: &InputQueue) -> Reply {
    Reply::json(json!({
        "snapshot": debugger.snapshot(machine),
        "queued_keys": input.len(),
    }))
}

fn cpu_read(machine: &Machine, debugger: &DebugController) -> Reply {
    let snapshot = debugger.snapshot(machine);
    let flags = StatusFlags::from_bits_retain(snapshot.registers.p);
    Reply::json(json!({
        "registers": snapshot.registers,
        "flags": {
            "n": flags.contains(StatusFlags::N), "v": flags.contains(StatusFlags::V),
            "e": flags.contains(StatusFlags::E), "b": flags.contains(StatusFlags::B),
            "d": flags.contains(StatusFlags::D), "i": flags.contains(StatusFlags::I),
            "z": flags.contains(StatusFlags::Z), "c": flags.contains(StatusFlags::C)
        },
        "cpu_state": snapshot.cpu_state, "half_cycle": snapshot.half_cycle,
        "instruction_boundary": snapshot.instruction_boundary,
        "instruction_address": snapshot.instruction_address,
        "preview_kind": snapshot.preview_kind,
    }))
}

fn bus_read(machine: &Machine, debugger: &DebugController) -> Reply {
    Reply::json(json!(debugger.snapshot(machine).bus))
}

fn apply_edits(
    edits: Vec<DebugEdit>,
    machine: &mut Machine,
    debugger: &mut DebugController,
) -> Result<(), RemoteError> {
    require_pause(debugger)?;
    if edits.is_empty() {
        return Err(RemoteError::invalid("Specify at least one field to write"));
    }
    if edits.iter().any(|edit| matches!(edit, DebugEdit::Pc(_)))
        && !machine.cpu().is_instruction_boundary()
    {
        return Err(debug_error(DebugError::PcRequiresInstructionBoundary));
    }
    for edit in edits {
        debugger
            .command(machine, DebugCommand::Edit(edit))
            .map_err(debug_error)?;
    }
    Ok(())
}

fn memory_range(address: u16, count: u32) -> Result<std::ops::Range<u32>, RemoteError> {
    if count == 0 || count > 65536 - u32::from(address) {
        return Err(RemoteError::invalid(
            "Memory ranges must contain 1-65536 bytes and not wrap the 16-bit address space",
        ));
    }
    Ok(u32::from(address)..u32::from(address) + count)
}

pub fn execute(
    request: Request,
    machine: &mut Machine,
    debugger: &mut DebugController,
    input: &mut InputQueue,
) -> CommandResult {
    match request {
        Request::MachineInspect(_) => Ok(status(machine, debugger, input)),
        Request::CpuRead(_) => Ok(cpu_read(machine, debugger)),
        Request::CpuWrite(args) => {
            apply_edits(args.edits()?, machine, debugger)?;
            Ok(cpu_read(machine, debugger))
        }
        Request::BusRead(_) => Ok(bus_read(machine, debugger)),
        Request::BusWrite(args) => {
            apply_edits(args.edits(), machine, debugger)?;
            Ok(bus_read(machine, debugger))
        }
        Request::BreakpointList(_) => {
            let breakpoints: Vec<_> = debugger
                .snapshot(machine)
                .breakpoints
                .into_iter()
                .map(|(address, enabled)| json!({"address": address, "enabled": enabled}))
                .collect();
            Ok(Reply::json(json!({"breakpoints": breakpoints})))
        }
        Request::MemoryRead(args) => {
            memory_range(args.address, args.count)?;
            let bytes = DebugController::read_memory(machine, args.space, args.address, args.count);
            Ok(Reply::json(
                json!({"space": args.space, "address": args.address, "bytes": bytes}),
            ))
        }
        Request::MemoryWrite(args) => {
            require_pause(debugger)?;
            let count = u32::try_from(args.bytes.len())
                .map_err(|_| RemoteError::invalid("Memory writes are limited to 65536 bytes"))?;
            let range = memory_range(args.address, count)?;
            let valid = match args.space {
                MemorySpace::Mapped => true,
                MemorySpace::Ram => range.end <= 0xc000,
                MemorySpace::Rom => range.start >= 0xd000,
            };
            if !valid {
                let mut error = RemoteError::new(
                    "out_of_bounds",
                    "The entire write must fit in the selected physical memory space; no bytes were written",
                );
                error.details = Some(json!({"bytes_written": 0}));
                return Err(error);
            }
            for (written, (address, value)) in range.zip(args.bytes).enumerate() {
                let address = u16::try_from(address).expect("Memory range validated");
                if let Err(error) = debugger.command(
                    machine,
                    DebugCommand::Edit(DebugEdit::Poke {
                        space: args.space,
                        address,
                        value,
                    }),
                ) {
                    let mut remote = debug_error(error);
                    remote.message = if matches!(error, DebugError::PokeUnsupported(_)) {
                        format!(
                            "Side-effect-free write unsupported at ${address:04X}; {written} earlier bytes were written"
                        )
                    } else {
                        format!("{}; {written} earlier bytes were written", remote.message)
                    };
                    remote.details =
                        Some(json!({"bytes_written": written, "failed_address": address}));
                    return Err(remote);
                }
            }
            Ok(Reply::json(
                json!({"space": args.space, "address": args.address, "bytes_written": count}),
            ))
        }
        Request::CodeDisassemble(args) => {
            if !(1..=256).contains(&args.count) {
                return Err(RemoteError::invalid(
                    "Instruction count must be between 1 and 256",
                ));
            }
            Ok(Reply::json(
                json!({"rows": DebugController::code_rows(machine, args.address, usize::from(args.count))}),
            ))
        }
        Request::BinaryLoad(args) => {
            require_pause(debugger)?;
            let bytes = decode_data(&args.data_base64, 0xc004)?;
            let (address, payload) = match args.format {
                BinaryFormat::Raw => (
                    args.address
                        .ok_or_else(|| RemoteError::invalid("Raw binaries require address"))?,
                    bytes.as_slice(),
                ),
                BinaryFormat::Dos33 => {
                    if args.address.is_some() {
                        return Err(RemoteError::invalid(
                            "DOS 3.3 binaries use the address in their header",
                        ));
                    }
                    let header = bytes.get(..4).ok_or_else(|| {
                        RemoteError::invalid("DOS 3.3 binary requires a 4-byte header")
                    })?;
                    (u16::from_le_bytes([header[0], header[1]]), &bytes[4..])
                }
            };
            if payload.is_empty() || usize::from(address) + payload.len() > 0xc000 {
                return Err(RemoteError::invalid(
                    "Binary must contain data and fit entirely in main RAM (0-49151)",
                ));
            }
            machine.load_ram_direct(address, payload).map_err(|_| {
                RemoteError::new("out_of_bounds", "Binary does not fit in main RAM")
            })?;
            Ok(Reply::json(
                json!({"address": address, "bytes_loaded": payload.len()}),
            ))
        }
        Request::InputType(args) => {
            input.text(&args.text)?;
            Ok(Reply::json(json!({"queued_keys": input.len()})))
        }
        Request::InputPress(args) => {
            input.key(args)?;
            Ok(Reply::json(json!({"queued_keys": input.len()})))
        }
        Request::InputClear(_) => {
            input.clear();
            Ok(Reply::json(json!({"queued_keys": 0})))
        }
        Request::VideoRead(_) => {
            let video = machine.video();
            let cycle = machine.frame_cycle();
            let modes = video.modes();
            let timing = video.timing(cycle);
            Ok(Reply::json(json!({
                "modes": {"text": modes.txt, "mixed": modes.mixed, "hires": modes.hires, "page2": modes.pg2},
                "scan_mode": match video.scan_mode(cycle) {
                    grok_apple2_core::io::video::ScanMode::Blank => "blank",
                    grok_apple2_core::io::video::ScanMode::Text => "text",
                    grok_apple2_core::io::video::ScanMode::Lores => "lores",
                    grok_apple2_core::io::video::ScanMode::Hires => "hires",
                },
                "scanline": timing.scanline, "cycle": timing.cycle,
                "in_hbl": timing.in_hbl, "in_vbl": timing.in_vbl,
                "next_fetch_address": video.read_addr(cycle),
            })))
        }
        Request::DisplayCapture(_) => {
            let frame_cycle = machine.frame_cycle();
            let snapshot = debugger.snapshot(machine);
            let pixels = machine.render_frame().video;
            let rgba: Vec<u8> = pixels
                .iter()
                .flat_map(|&pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8, 255])
                .collect();
            let image =
                image::RgbaImage::from_raw(settings::DISP_WIDTH, settings::DISP_HEIGHT, rgba)
                    .ok_or_else(|| {
                        RemoteError::new("capture_failed", "Unexpected framebuffer dimensions")
                    })?;
            let mut png = Cursor::new(Vec::new());
            image
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|error| RemoteError::new("capture_failed", error.to_string()))?;
            Ok(Reply {
                data: json!({"width": settings::DISP_WIDTH, "height": settings::DISP_HEIGHT, "frame_cycle": frame_cycle, "snapshot": snapshot, "partial": frame_cycle != 0}),
                image: Some(Image::png(png.get_ref())),
            })
        }
        Request::DisplayReadText(_) => {
            let modes = machine.video().modes();
            if !modes.txt && !modes.mixed {
                return Err(RemoteError::new(
                    "unsupported",
                    "The display has no active text rows; use display_capture for graphics",
                ));
            }
            let start_row = if modes.txt { 0 } else { 20 };
            let base = if modes.pg2 { 0x800 } else { 0x400 };
            let mut rows = Vec::new();
            for row in start_row..24_u16 {
                let address = base + (row & 7) * 128 + (row >> 3) * 40;
                let mut text = String::new();
                let mut cells = Vec::new();
                for column in 0..40 {
                    let byte = machine
                        .ram()
                        .peek(address + column)
                        .ok_or_else(|| RemoteError::new("unreadable", "Text RAM is unavailable"))?;
                    let code = byte & 0x3f;
                    let ch = char::from(if code < 0x20 { code + 0x40 } else { code });
                    text.push(ch);
                    cells.push(json!({"character": ch.to_string(), "inverse": byte < 0x40, "flashing": (0x40..0x80).contains(&byte)}));
                }
                rows.push(json!({"row": row, "text": text, "cells": cells}));
            }
            Ok(Reply::json(
                json!({"interpretation": "standard_apple2_character_codes", "rows": rows}),
            ))
        }
        _ => Err(RemoteError::new(
            "unsupported",
            "This command requires the frontend configuration handler",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debugger::{ExecutionState, StopReason};

    fn machine() -> (Box<Machine>, DebugController, InputQueue) {
        let machine = Box::new(Apple2::new([0xea; 0x3000], [0; 0x800]));
        (machine, DebugController::default(), InputQueue::default())
    }

    fn request(name: &str, arguments: Value) -> Request {
        Request::parse(Command {
            name: name.into(),
            arguments,
        })
        .unwrap()
    }

    #[test]
    fn cpu_read_write_preserve_pause_and_instruction_boundary_rules() {
        let (mut machine, mut debugger, mut input) = machine();
        machine.reset();
        let write = || request("cpu_write", json!({"a": 42, "flags": {"c": true}}));
        assert_eq!(
            execute(write(), &mut machine, &mut debugger, &mut input)
                .unwrap_err()
                .code,
            "requires_pause"
        );
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let before = machine.frame_cycle();
        let written = execute(write(), &mut machine, &mut debugger, &mut input).unwrap();
        let read = execute(
            request("cpu_read", json!({})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(read.data, written.data);
        assert_eq!(read.data["registers"]["a"], 42);
        assert_eq!(read.data["flags"]["c"], true);
        assert_eq!(machine.frame_cycle(), before);
        for args in [
            json!({}),
            json!({"p": 0, "flags": {"c": false}}),
            json!({"pc": 2048, "a": 99}),
        ] {
            assert!(
                execute(
                    request("cpu_write", args),
                    &mut machine,
                    &mut debugger,
                    &mut input
                )
                .is_err()
            );
            assert_eq!(machine.cpu().registers().a(), 42);
        }
        assert!(
            Request::parse(Command {
                name: "execution_step".into(),
                arguments: json!({"unit":"instruction","count":1})
            })
            .is_err()
        );
        assert!(
            Request::parse(Command {
                name: "peripheral_insert".into(),
                arguments: json!({"slot": 6}),
            })
            .is_err()
        );
        for _ in 0..7 {
            machine.step_cycle();
        }
        let written = execute(
            request("cpu_write", json!({"pc": 2048, "x": 7})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(written.data["registers"]["pc"], 2048);
        assert_eq!(written.data["registers"]["x"], 7);
    }

    #[test]
    fn bus_read_write_patch_fields_without_clocking_io() {
        let (mut machine, mut debugger, mut input) = machine();
        machine.input(b'A', false, false);
        let write = || {
            request(
                "bus_write",
                json!({"address": 49168, "data": 42, "reading": true, "irq": true}),
            )
        };
        assert_eq!(
            execute(write(), &mut machine, &mut debugger, &mut input)
                .unwrap_err()
                .code,
            "requires_pause"
        );
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let before = machine.frame_cycle();
        let written = execute(write(), &mut machine, &mut debugger, &mut input).unwrap();
        let read = execute(
            request("bus_read", json!({})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(written.data, read.data);
        assert_eq!(read.data["address"], 49168);
        assert_eq!(read.data["data"], 42);
        assert_eq!(read.data["irq"], true);
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(machine.frame_cycle(), before);
        assert!(
            execute(
                request("bus_write", json!({})),
                &mut machine,
                &mut debugger,
                &mut input
            )
            .is_err()
        );
    }

    #[test]
    fn memory_read_write_round_trip_each_space_and_validate_entire_ranges() {
        let (mut machine, mut debugger, mut input) = machine();
        let write = || {
            request(
                "memory_write",
                json!({"space":"ram","address":2048,"bytes":[169,42]}),
            )
        };
        assert_eq!(
            execute(write(), &mut machine, &mut debugger, &mut input)
                .unwrap_err()
                .code,
            "requires_pause"
        );
        assert_eq!(machine.peek(2048), Some(0));
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let before = machine.frame_cycle();
        for (space, address) in [("ram", 2048), ("rom", 53248), ("mapped", 2304)] {
            let written = execute(
                request(
                    "memory_write",
                    json!({"space":space,"address":address,"bytes":[169,42]}),
                ),
                &mut machine,
                &mut debugger,
                &mut input,
            )
            .unwrap();
            assert_eq!(written.data["bytes_written"], 2);
            let read = execute(
                request(
                    "memory_read",
                    json!({"space":space,"address":address,"count":2}),
                ),
                &mut machine,
                &mut debugger,
                &mut input,
            )
            .unwrap();
            assert_eq!(read.data["bytes"], json!([169, 42]));
        }
        for args in [
            json!({"space":"ram","address":49151,"bytes":[1,2]}),
            json!({"space":"rom","address":53247,"bytes":[1,2]}),
            json!({"space":"rom","address":65535,"bytes":[1,2]}),
            json!({"space":"ram","address":2048,"bytes":[]}),
        ] {
            assert!(
                execute(
                    request("memory_write", args),
                    &mut machine,
                    &mut debugger,
                    &mut input
                )
                .is_err()
            );
        }
        assert_eq!(machine.ram().peek(49151), Some(0));
        assert_eq!(machine.rom().peek(65535), Some(0xea));
        assert_eq!(machine.frame_cycle(), before);
        execute(
            request(
                "memory_write",
                json!({"space":"rom","address":65535,"bytes":[42]}),
            ),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(machine.rom().peek(65535), Some(42));
    }

    #[test]
    fn mapped_write_failure_reports_partial_progress_without_clocking() {
        let (mut machine, mut debugger, mut input) = machine();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let before = machine.frame_cycle();
        let error = execute(
            request(
                "memory_write",
                json!({"space":"mapped","address":49167,"bytes":[193,85]}),
            ),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap_err();
        assert_eq!(error.code, "unsupported");
        assert_eq!(
            error.details,
            Some(json!({"bytes_written":1,"failed_address":49168}))
        );
        assert_eq!(machine.peek(0xc000), Some(193));
        assert_eq!(machine.frame_cycle(), before);
    }

    #[test]
    fn named_breakpoint_actions_operate_on_the_same_list() {
        let (mut machine, mut debugger, mut input) = machine();
        for (name, enabled) in [
            ("breakpoint_add", true),
            ("breakpoint_disable", false),
            ("breakpoint_enable", true),
        ] {
            let command = request(name, json!({"address":2048}))
                .debug_command()
                .unwrap();
            debugger.command(&mut machine, command).unwrap();
            let list = execute(
                request("breakpoint_list", json!({})),
                &mut machine,
                &mut debugger,
                &mut input,
            )
            .unwrap();
            assert_eq!(
                list.data["breakpoints"],
                json!([{"address":2048,"enabled":enabled}])
            );
        }
        debugger
            .command(
                &mut machine,
                request("breakpoint_remove", json!({"address":2048}))
                    .debug_command()
                    .unwrap(),
            )
            .unwrap();
        let list = execute(
            request("breakpoint_list", json!({})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(list.data["breakpoints"], json!([]));
    }

    #[test]
    fn memory_reads_are_non_destructive_and_reject_wrapping() {
        let (mut machine, mut debugger, mut input) = machine();
        machine.input(b'A', false, false);
        let read = execute(
            request(
                "memory_read",
                json!({"space":"mapped","address":49152,"count":17}),
            ),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(read.data["bytes"][0], 193);
        assert!(read.data["bytes"][16].is_null());
        assert_eq!(machine.peek(0xc000), Some(193));
        assert!(
            execute(
                request(
                    "memory_read",
                    json!({"space":"mapped","address":65535,"count":2})
                ),
                &mut machine,
                &mut debugger,
                &mut input
            )
            .is_err()
        );
        assert!(
            execute(
                request(
                    "memory_read",
                    json!({"space":"mapped","address":1,"count":u32::MAX})
                ),
                &mut machine,
                &mut debugger,
                &mut input
            )
            .is_err()
        );
        let full = execute(
            request(
                "memory_read",
                json!({"space":"mapped","address":0,"count":65536}),
            ),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(full.data["bytes"].as_array().unwrap().len(), 65536);
    }

    #[test]
    fn binary_load_validates_before_writing() {
        let (mut machine, mut debugger, mut input) = machine();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let bad = request(
            "binary_load",
            json!({"format":"dos33","data_base64": STANDARD.encode([0,8,1])}),
        );
        assert!(execute(bad, &mut machine, &mut debugger, &mut input).is_err());
        let good = request(
            "binary_load",
            json!({"format":"raw","address":2048,"data_base64": STANDARD.encode([0xa9,0x42])}),
        );
        execute(good, &mut machine, &mut debugger, &mut input).unwrap();
        assert_eq!(machine.peek(2048), Some(0xa9));
        assert_eq!(machine.peek(2049), Some(0x42));
        assert_eq!(debugger.state(), ExecutionState::Paused(StopReason::User));
    }

    #[test]
    fn input_is_atomic_and_waits_for_latch_consumption() {
        let (mut machine, _, mut input) = machine();
        assert!(input.text("OK~").is_err());
        assert_eq!(input.len(), 0);
        input.text("ab\n").unwrap();
        input.deliver(&mut machine);
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        input.deliver(&mut machine);
        assert_eq!(input.len(), 2);
        machine.poke(0xc000, 0x41).unwrap();
        input.deliver(&mut machine);
        assert_eq!(machine.peek(0xc000), Some(0xc2));
        assert_eq!(input.len(), 1);
    }

    #[test]
    fn capture_is_png_and_does_not_advance_the_machine() {
        let (mut machine, mut debugger, mut input) = machine();
        let before = machine.frame_cycle();
        let reply = execute(
            request("display_capture", json!({})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        let png = STANDARD.decode(reply.image.unwrap().data).unwrap();
        let image = image::load_from_memory(&png).unwrap();
        assert_eq!((image.width(), image.height()), (280, 192));
        assert_eq!(machine.frame_cycle(), before);
    }

    #[test]
    fn queued_text_is_delivered_during_one_emulation_chunk() {
        let (mut machine, mut debugger, mut input) = machine();
        machine
            .load_ram_direct(
                0x800,
                &[
                    0xad, 0x00, 0xc0, // Poll the keyboard.
                    0x10, 0xfb, 0x9d, 0x00, 0x02, // Store the latched byte.
                    0xe8, 0x2c, 0x10, 0xc0, // Clear the strobe.
                    0xe0, 0x03, 0xd0, 0xf0, 0x02,
                ],
            )
            .unwrap();
        machine.reset_at(Some(0x800));
        input.text("abc").unwrap();
        debugger.advance_with(&mut machine, |machine| input.deliver(machine));
        assert_eq!(input.len(), 0);
        assert_eq!(
            DebugController::read_memory(&machine, MemorySpace::Ram, 0x200, 3),
            vec![Some(0xc1), Some(0xc2), Some(0xc3)]
        );
    }

    #[test]
    fn text_inspection_uses_selected_page_and_mixed_mode_rows() {
        let (mut machine, mut debugger, mut input) = machine();
        machine
            .load_ram_direct(
                0x800,
                &[
                    0xad, 0x55, 0xc0, 0xad, 0x50, 0xc0, 0xad, 0x53, 0xc0, 0x4c, 0x09, 0x08,
                ],
            )
            .unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..40 {
            machine.step_cycle();
        }
        machine.load_ram_direct(0xa50, &[0x01, 0x42, 0xc3]).unwrap();
        let before = machine.frame_cycle();
        let reply = execute(
            request("display_read_text", json!({})),
            &mut machine,
            &mut debugger,
            &mut input,
        )
        .unwrap();
        assert_eq!(reply.data["rows"].as_array().unwrap().len(), 4);
        assert_eq!(reply.data["rows"][0]["row"], 20);
        assert!(
            reply.data["rows"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("ABC")
        );
        assert_eq!(reply.data["rows"][0]["cells"][0]["inverse"], true);
        assert_eq!(reply.data["rows"][0]["cells"][1]["flashing"], true);
        assert_eq!(reply.data["rows"][0]["cells"][2]["flashing"], false);
        assert_eq!(machine.frame_cycle(), before);
    }
}
