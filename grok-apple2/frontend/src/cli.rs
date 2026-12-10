use clap::Parser;
use grok_apple2_core::Apple2;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "grok-apple2", version, about = "Apple II emulator")]
pub struct Cli {
    #[arg(
        long,
        value_name = "FILE",
        help = "Load and execute a binary at startup; defaults to DOS 3.3 header format"
    )]
    binary: Option<PathBuf>,
    #[arg(long, value_name = "ADDRESS", requires = "binary", value_parser = parse_address,
        help = "Load the entire file as a raw binary and execute at this address (decimal, 0xHEX, or $HEX)")]
    address: Option<u16>,
}

impl Cli {
    pub fn read_binary(self) -> Result<Option<StartupBinary>, String> {
        self.binary
            .map(|path| {
                let data = std::fs::read(&path)
                    .map_err(|error| format!("Unable to read {}: {error}", path.display()))?;
                StartupBinary::new(path, data, self.address)
            })
            .transpose()
    }
}

pub struct StartupBinary {
    path: PathBuf,
    data: Vec<u8>,
    address: u16,
    dos33: bool,
}

impl StartupBinary {
    fn new(path: PathBuf, data: Vec<u8>, address: Option<u16>) -> Result<Self, String> {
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
        })
    }

    pub fn load_and_reset(&self, machine: &mut Apple2<'_>) -> Result<(), String> {
        let result = if self.dos33 {
            machine.load_ram_dos33(&self.data)
        } else {
            machine.load_ram_direct(usize::from(self.address), &self.data)
        };
        result.map_err(|_| format!("Unable to load {} into main RAM", self.path.display()))?;
        machine.reset_at(Some(self.address));
        Ok(())
    }
}

fn parse_address(text: &str) -> Result<u16, String> {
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
    fn cli_without_binary_preserves_normal_startup() {
        let args = Cli::try_parse_from(["grok-apple2"]).unwrap();
        assert!(args.read_binary().unwrap().is_none());
    }

    #[test]
    fn cli_accepts_decimal_and_hex_addresses() {
        for address in ["768", "0x300", "0X0300", "$0300"] {
            let args =
                Cli::try_parse_from(["grok-apple2", "--binary", "test.bin", "--address", address])
                    .unwrap();
            assert_eq!(args.address, Some(0x0300));
        }
        let args = Cli::try_parse_from(["grok-apple2", "--binary", "test.bin"]).unwrap();
        assert_eq!(args.address, None);
    }

    #[test]
    fn cli_rejects_missing_binary_and_invalid_addresses() {
        assert!(Cli::try_parse_from(["grok-apple2", "--address", "768"]).is_err());
        assert!(Cli::try_parse_from(["grok-apple2", "--binary"]).is_err());
        for address in ["", "-1", "65536", "0x10000", "$", "xyz"] {
            assert!(
                Cli::try_parse_from(["grok-apple2", "--binary", "test.bin", "--address", address,])
                    .is_err()
            );
        }
    }

    #[test]
    fn cli_rejects_empty_truncated_and_out_of_bounds_binaries() {
        for data in [vec![], vec![0], vec![0, 3], vec![0, 3, 1], vec![0, 3, 0, 0]] {
            assert!(StartupBinary::new("test.bin".into(), data, None).is_err());
        }
        assert!(StartupBinary::new("test.bin".into(), vec![], Some(0x300)).is_err());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60], Some(0xBFFF)).is_ok());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60; 2], Some(0xBFFF)).is_err());
        assert!(StartupBinary::new("test.bin".into(), vec![0x60], Some(0xC000)).is_err());
        assert!(StartupBinary::new("test.bin".into(), vec![0xFF, 0xBF, 1, 0, 0x60], None).is_ok());
        assert!(
            StartupBinary::new("test.bin".into(), vec![0xFF, 0xBF, 2, 0, 0x60, 0x60], None)
                .is_err()
        );
    }

    #[test]
    fn cli_binary_executes_after_startup_and_repeated_reset_in_both_formats() {
        let mut rom = [0x02; 0x3000];
        rom[0x2FFC..0x2FFE].copy_from_slice(&0xD000_u16.to_le_bytes());
        let mut machine = Apple2::new(rom, [0; 0x800]);
        machine.reset();
        let silent = machine.run_frame().audio.to_vec();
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
            )
            .unwrap();
            let mut machine = Apple2::new(rom, [0; 0x800]);
            binary.load_and_reset(&mut machine).unwrap();
            for _ in 0..3 {
                let samples = machine.run_frame().audio;
                assert!(samples.iter().any(|sample| *sample));
                assert!(samples.iter().any(|sample| !*sample));
                machine.reset();
            }
        }
    }
}
