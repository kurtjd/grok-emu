use crate::gui::{CardKind, NUM_SLOTS, SerialConfig, SerialPortSource};
use clap::{ArgGroup, CommandFactory, Parser, error::ErrorKind};
use grok_apple2_core::Apple2;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "grok-apple2", version, about = "Apple II emulator")]
#[command(group(ArgGroup::new("binary").args(["load", "run"])))]
pub struct Cli {
    #[arg(
        long,
        value_name = "FILE",
        help = "Load a binary and follow normal ROM startup; defaults to DOS 3.3 header format"
    )]
    load: Option<PathBuf>,
    #[arg(
        long,
        value_name = "FILE",
        help = "Load and execute a binary at startup; defaults to DOS 3.3 header format"
    )]
    run: Option<PathBuf>,
    #[arg(long, value_name = "ADDRESS", requires = "binary", value_parser = parse_address,
        help = "Load the entire file as a raw binary at this address (decimal, 0xHEX, or $HEX); --run also executes there")]
    address: Option<u16>,
    #[arg(
        long,
        value_name = "NUMBER=CARD",
        value_parser = parse_slot,
        help = "Override a slot (0-7): none, language, disk2, or ssc. Repeat for different slots; defaults: 0=language, 6=disk2"
    )]
    slot: Vec<SlotAssignment>,
    #[arg(
        long,
        value_name = "PTY|PATH",
        value_parser = clap::builder::NonEmptyStringValueParser::new(),
        help = "Serial source for SSC cards: an existing port (e.g. COM3 on Windows), or 'pty' (Unix only); required with --slot NUMBER=ssc"
    )]
    serial_port: Option<String>,
    #[arg(long, num_args = 0..=1, default_missing_value = "127.0.0.1:6503", value_name = "ADDRESS",
        help = "Start the debug TCP socket (loopback only; default 127.0.0.1:6503)")]
    debug_socket: Option<SocketAddr>,
    #[arg(long, num_args = 0..=1, default_missing_value = "127.0.0.1:6502", value_name = "ADDRESS",
        help = "Start the MCP HTTP endpoint at /mcp (loopback only; default 127.0.0.1:6502)")]
    debug_mcp: Option<SocketAddr>,
}

impl Cli {
    pub fn debug_server(&self) -> Result<Option<grok_dbg::ServerConfig>, clap::Error> {
        if self.debug_socket.is_none() && self.debug_mcp.is_none() {
            return Ok(None);
        }
        if self
            .debug_socket
            .iter()
            .chain(self.debug_mcp.iter())
            .any(|address| !address.ip().is_loopback())
        {
            return Err(Self::command().error(
                ErrorKind::InvalidValue,
                "Debug endpoints must bind to loopback addresses",
            ));
        }
        Ok(Some(grok_dbg::ServerConfig {
            socket: self.debug_socket,
            mcp: self.debug_mcp,
        }))
    }

    pub fn peripherals(
        &self,
    ) -> Result<([Option<CardKind>; NUM_SLOTS], SerialConfig), clap::Error> {
        let mut slots = [None; NUM_SLOTS];
        slots[0] = Some(CardKind::LanguageCard);
        slots[6] = Some(CardKind::DiskController);
        let mut assigned = [false; NUM_SLOTS];
        for assignment in &self.slot {
            if assigned[assignment.slot] {
                return Err(Self::command().error(
                    ErrorKind::ArgumentConflict,
                    format!("slot {} was assigned more than once", assignment.slot),
                ));
            }
            assigned[assignment.slot] = true;
            slots[assignment.slot] = assignment.card;
        }

        let mut serial = SerialConfig::default();
        match (&self.serial_port, slots.contains(&Some(CardKind::Serial))) {
            (Some(port), true) => {
                serial.source = match port.as_str() {
                    #[cfg(unix)]
                    "pty" => SerialPortSource::Pty,
                    #[cfg(not(unix))]
                    "pty" => {
                        return Err(Self::command().error(
                            ErrorKind::InvalidValue,
                            "PTY serial ports are only supported on Unix; use an existing port such as COM3 on Windows",
                        ));
                    }
                    _ => {
                        serial.path_input = port.clone();
                        SerialPortSource::Path(port.clone())
                    }
                };
            }
            (None, true) => {
                return Err(Self::command().error(
                    ErrorKind::MissingRequiredArgument,
                    "--serial-port <PTY|PATH> is required with an SSC slot",
                ));
            }
            (Some(_), false) => {
                return Err(Self::command().error(
                    ErrorKind::ArgumentConflict,
                    "--serial-port requires an SSC slot (--slot NUMBER=ssc)",
                ));
            }
            (None, false) => {}
        }
        Ok((slots, serial))
    }

    pub fn read_binary(self) -> Result<Option<StartupBinary>, String> {
        let run = self.run.is_some();
        self.run
            .or(self.load)
            .map(|path| {
                let data = std::fs::read(&path)
                    .map_err(|error| format!("Unable to read {}: {error}", path.display()))?;
                StartupBinary::new(path, data, self.address, run)
            })
            .transpose()
    }
}

#[derive(Clone, Debug)]
struct SlotAssignment {
    slot: usize,
    card: Option<CardKind>,
}

fn parse_slot(text: &str) -> Result<SlotAssignment, String> {
    let (slot, card) = text
        .split_once('=')
        .ok_or("expected NUMBER=CARD, for example 6=none or 2=ssc")?;
    let slot = match slot.parse::<usize>() {
        Ok(slot) if slot < NUM_SLOTS => slot,
        _ => {
            return Err(format!(
                "slot number must be between 0 and {}",
                NUM_SLOTS - 1
            ));
        }
    };
    let card = match card {
        "none" => None,
        "language" => Some(CardKind::LanguageCard),
        "disk2" => Some(CardKind::DiskController),
        "ssc" => Some(CardKind::Serial),
        _ => {
            return Err(format!(
                "unknown card '{card}'; expected none, language, disk2, or ssc"
            ));
        }
    };
    Ok(SlotAssignment { slot, card })
}

pub struct StartupBinary {
    path: PathBuf,
    data: Vec<u8>,
    address: u16,
    dos33: bool,
    run: bool,
}

impl StartupBinary {
    fn new(path: PathBuf, data: Vec<u8>, address: Option<u16>, run: bool) -> Result<Self, String> {
        let dos33 = address.is_none();
        let address = match address {
            Some(address) => address,
            None => {
                let header = data.get(..4).ok_or_else(|| {
                    format!("{}: DOS 3.3 header requires 4 bytes", path.display())
                })?;
                u16::from_le_bytes([header[0], header[1]])
            }
        };
        let payload_size = data.len() - if dos33 { 4 } else { 0 };
        if payload_size == 0 {
            return Err(format!("{}: binary contains no payload", path.display()));
        }
        if usize::from(address) + payload_size > 0xC000 {
            return Err(format!(
                "{}: {payload_size} bytes at ${address:04X} do not fit in main RAM ($0000-$BFFF)",
                path.display(),
            ));
        }
        Ok(Self {
            path,
            data,
            address,
            dos33,
            run,
        })
    }

    pub fn load_and_reset(&self, machine: &mut Apple2<'_>) -> Result<(), String> {
        let result = if self.dos33 {
            machine.load_ram_dos33(&self.data)
        } else {
            machine.load_ram_direct(self.address, &self.data)
        };
        result.map_err(|_| format!("Unable to load {} into main RAM", self.path.display()))?;
        machine.reset_at(self.run.then_some(self.address));
        Ok(())
    }
}

pub(crate) fn parse_address(text: &str) -> Result<u16, String> {
    let text = text.trim();
    let hexadecimal = text
        .strip_prefix('$')
        .or_else(|| text.strip_prefix("0x"))
        .or_else(|| text.strip_prefix("0X"));
    let (digits, radix) = match hexadecimal {
        Some(digits) => (digits, 16),
        None => (text, 10),
    };
    u16::from_str_radix(digits, radix)
        .map_err(|_| "expected a 16-bit address in decimal, 0xHEX, or $HEX".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_endpoints_are_opt_in_without_credentials_and_loopback_only() {
        let cli = Cli::try_parse_from(["grok-apple2"]).unwrap();
        assert!(cli.debug_server().unwrap().is_none());
        let cli = Cli::try_parse_from(["grok-apple2", "--debug-socket", "--debug-mcp"]).unwrap();
        let config = cli.debug_server().unwrap().unwrap();
        assert_eq!(config.socket.unwrap().port(), 6503);
        assert_eq!(config.mcp.unwrap().port(), 6502);
        let cli = Cli::try_parse_from(["grok-apple2", "--debug-mcp", "0.0.0.0:6502"]).unwrap();
        assert!(cli.debug_server().is_err());
    }

    #[test]
    fn cli_without_binary_preserves_normal_startup() {
        let args = Cli::try_parse_from(["grok-apple2"]).unwrap();
        let (slots, _) = args.peripherals().unwrap();
        let mut expected = [None; NUM_SLOTS];
        expected[0] = Some(CardKind::LanguageCard);
        expected[6] = Some(CardKind::DiskController);
        assert_eq!(slots, expected);
        assert!(args.read_binary().unwrap().is_none());
    }

    #[test]
    fn cli_slot_overrides_preserve_other_slots_and_compose_with_binary_flags() {
        for flag in ["--load", "--run"] {
            let args = Cli::try_parse_from([
                "grok-apple2",
                "--slot",
                "6=none",
                "--slot",
                "5=disk2",
                flag,
                "game.bin",
                "--address",
                "$0800",
            ])
            .unwrap();
            let (slots, _) = args.peripherals().unwrap();
            let mut expected = [None; NUM_SLOTS];
            expected[0] = Some(CardKind::LanguageCard);
            expected[5] = Some(CardKind::DiskController);
            assert_eq!(slots, expected);
            assert_eq!(args.address, Some(0x0800));
            assert_eq!(args.run.is_some(), flag == "--run");
        }
    }

    #[test]
    fn cli_slots_can_be_emptied_or_replaced_at_both_boundaries() {
        let args = Cli::try_parse_from([
            "grok-apple2",
            "--slot",
            "0=none",
            "--slot",
            "6=language",
            "--slot",
            "7=disk2",
        ])
        .unwrap();
        let (slots, _) = args.peripherals().unwrap();
        let mut expected = [None; NUM_SLOTS];
        expected[6] = Some(CardKind::LanguageCard);
        expected[7] = Some(CardKind::DiskController);
        assert_eq!(slots, expected);
    }

    #[test]
    fn cli_rejects_invalid_and_duplicate_slot_assignments() {
        for assignment in [
            "6",
            "=disk2",
            "-1=none",
            "8=none",
            "x=none",
            "6=",
            "6=unknown",
        ] {
            assert!(
                Cli::try_parse_from(["grok-apple2", "--slot", assignment]).is_err(),
                "{assignment}"
            );
        }
        for duplicate in ["6=none", "06=disk2"] {
            let args =
                Cli::try_parse_from(["grok-apple2", "--slot", "6=none", "--slot", duplicate])
                    .unwrap();
            let error = args.peripherals().err().unwrap();
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
            assert!(
                error
                    .to_string()
                    .contains("slot 6 was assigned more than once")
            );
        }
    }

    #[test]
    fn cli_ssc_requires_an_explicit_port_and_rejects_unused_ports() {
        let args = Cli::try_parse_from(["grok-apple2", "--slot", "2=ssc"]).unwrap();
        let error = args.peripherals().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        assert!(error.to_string().contains("--serial-port"));

        let args = Cli::try_parse_from(["grok-apple2", "--serial-port", "pty"]).unwrap();
        assert_eq!(
            args.peripherals().err().unwrap().kind(),
            ErrorKind::ArgumentConflict
        );
        assert!(
            Cli::try_parse_from(["grok-apple2", "--slot", "2=ssc", "--serial-port", ""]).is_err()
        );
    }

    #[test]
    fn cli_ssc_accepts_device_paths_and_populates_menu_settings() {
        for port in ["/dev/ttyUSB0", "COM3"] {
            let args =
                Cli::try_parse_from(["grok-apple2", "--slot", "6=ssc", "--serial-port", port])
                    .unwrap();
            let (slots, serial) = args.peripherals().unwrap();
            let mut expected = [None; NUM_SLOTS];
            expected[0] = Some(CardKind::LanguageCard);
            expected[6] = Some(CardKind::Serial);
            assert_eq!(slots, expected);
            assert!(matches!(serial.source, SerialPortSource::Path(ref path) if path == port));
            assert_eq!(serial.path_input, port);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cli_ssc_accepts_pty_on_unix() {
        let args = Cli::try_parse_from(["grok-apple2", "--slot", "2=ssc", "--serial-port", "pty"])
            .unwrap();
        let (_, serial) = args.peripherals().unwrap();
        assert!(matches!(serial.source, SerialPortSource::Pty));
        assert!(serial.path_input.is_empty());
    }

    #[cfg(not(unix))]
    #[test]
    fn cli_ssc_rejects_pty_on_non_unix_platforms() {
        let args = Cli::try_parse_from(["grok-apple2", "--slot", "2=ssc", "--serial-port", "pty"])
            .unwrap();
        let error = args.peripherals().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("only supported on Unix"));
    }

    #[test]
    fn cli_accepts_decimal_and_hex_addresses() {
        for flag in ["--load", "--run"] {
            for address in ["768", "0x300", "0X0300", "$0300"] {
                let args =
                    Cli::try_parse_from(["grok-apple2", flag, "test.bin", "--address", address])
                        .unwrap();
                assert_eq!(args.address, Some(0x0300));
                assert_eq!(args.run.is_some(), flag == "--run");
                assert_eq!(args.load.is_some(), flag == "--load");
            }
            let args = Cli::try_parse_from(["grok-apple2", flag, "test.bin"]).unwrap();
            assert_eq!(args.address, None);
        }
    }

    #[test]
    fn cli_rejects_missing_binary_and_invalid_addresses() {
        assert!(Cli::try_parse_from(["grok-apple2", "--address", "768"]).is_err());
        assert!(Cli::try_parse_from(["grok-apple2", "--binary", "test.bin"]).is_err());
        assert!(
            Cli::try_parse_from(["grok-apple2", "--load", "one.bin", "--run", "two.bin"]).is_err()
        );
        for flag in ["--load", "--run"] {
            assert!(Cli::try_parse_from(["grok-apple2", flag]).is_err());
            for address in ["", "-1", "65536", "0x10000", "$", "xyz"] {
                assert!(
                    Cli::try_parse_from(["grok-apple2", flag, "test.bin", "--address", address])
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn cli_rejects_empty_truncated_and_out_of_bounds_binaries() {
        for data in [vec![], vec![0], vec![0, 3], vec![0, 3, 1], vec![0, 3, 0, 0]] {
            assert!(StartupBinary::new("test.bin".into(), data, None, true).is_err());
        }
        assert!(StartupBinary::new("test.bin".into(), vec![], Some(0x300), true).is_err());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60], Some(0xBFFF), true).is_ok());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60; 2], Some(0xBFFF), true).is_err());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60], Some(0xC000), true).is_err());
        assert!(
            StartupBinary::new("test.bin".into(), vec![0xFF, 0xBF, 1, 0, 0x60], None, true).is_ok()
        );
        assert!(
            StartupBinary::new(
                "test.bin".into(),
                vec![0xFF, 0xBF, 2, 0, 0x60, 0x60],
                None,
                true
            )
            .is_err()
        );
    }

    #[test]
    fn cli_run_executes_after_startup_and_repeated_reset_in_both_formats() {
        let mut rom = [0x02; 0x3000];
        rom[0x2FFC..0x2FFE].copy_from_slice(&0xD000_u16.to_le_bytes());
        let mut machine = Apple2::new(rom, [0; 0x800]);
        machine.reset();
        while !machine.step_cycle() {}
        let silent = machine.render_frame().audio.to_vec();
        assert!(!silent.is_empty());
        assert!(silent.iter().all(|sample| *sample == silent[0]));

        let program = [0xAD, 0x30, 0xC0, 0x4C, 0x00, 0x03];
        for dos33 in [false, true] {
            let mut data = Vec::new();
            if dos33 {
                data.extend_from_slice(&[0x00, 0x03, 0x06, 0x00]);
            }
            data.extend_from_slice(&program);
            let binary = StartupBinary::new(
                "test.bin".into(),
                data,
                if dos33 { None } else { Some(0x300) },
                true,
            )
            .unwrap();
            let mut machine = Apple2::new(rom, [0; 0x800]);
            binary.load_and_reset(&mut machine).unwrap();
            for _ in 0..3 {
                while !machine.step_cycle() {}
                let samples = machine.render_frame().audio;
                assert!(samples.iter().any(|sample| *sample));
                assert!(samples.iter().any(|sample| !*sample));
                machine.reset();
            }
        }
    }

    #[test]
    fn cli_load_preserves_rom_startup_and_payload_across_resets_in_both_formats() {
        let mut rom = [0x02; 0x3000];
        rom[..6].copy_from_slice(&[0xAD, 0x30, 0xC0, 0x4C, 0x03, 0xD0]);
        rom[0x2FFC..0x2FFE].copy_from_slice(&0xD000_u16.to_le_bytes());
        let program = [0xAD, 0x30, 0xC0, 0x4C, 0x00, 0x03];

        for dos33 in [false, true] {
            let mut data = Vec::new();
            if dos33 {
                data.extend_from_slice(&[0x00, 0x03, 0x06, 0x00]);
            }
            data.extend_from_slice(&program);
            let binary = StartupBinary::new(
                "test.bin".into(),
                data,
                if dos33 { None } else { Some(0x300) },
                false,
            )
            .unwrap();
            let mut machine = Apple2::new(rom, [0; 0x800]);
            machine.reset_at(Some(0x300));
            binary.load_and_reset(&mut machine).unwrap();
            for reset in 0..3 {
                while !machine.step_cycle() {}
                let samples = machine.render_frame().audio;
                assert!(!samples.is_empty());
                assert!(samples.iter().all(|sample| *sample == (reset % 2 == 0)));
                machine.reset();
            }

            machine.reset_at(Some(0x300));
            while !machine.step_cycle() {}
            let samples = machine.render_frame().audio;
            assert!(samples.iter().any(|sample| *sample));
            assert!(samples.iter().any(|sample| !*sample));
        }
    }
}
