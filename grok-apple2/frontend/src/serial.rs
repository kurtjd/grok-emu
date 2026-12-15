use grok_apple2_core::peripheral::serial;
use serialport::SerialPort;
#[cfg(unix)]
use serialport::TTYPort;
#[cfg(unix)]
use std::process::Command;
use std::time::Duration;

pub struct StdSerialPort(Box<dyn SerialPort>);
impl StdSerialPort {
    /// Remote control never invokes privileged setup or falls back to another port.
    #[cfg(unix)]
    pub fn try_pty() -> Result<Self, String> {
        let (mut master, slave) = TTYPort::pair().map_err(|error| error.to_string())?;
        master
            .set_timeout(Duration::ZERO)
            .map_err(|error| error.to_string())?;
        if let Some(name) = slave.name() {
            eprintln!("Super Serial Card available at {name}");
        }
        Ok(Self(Box::new(master)))
    }

    pub fn try_open(path: &str) -> Result<Self, String> {
        serialport::new(path, 9600)
            .timeout(Duration::ZERO)
            .open()
            .map(Self)
            .map_err(|error| format!("Unable to open serial port {path}: {error}"))
    }

    /// Create a virtual serial port backed by a fresh PTY pair, sudo-linking it
    /// to a stable `/dev/ttyUSB9` path so tools like ADTPro can find it.
    #[cfg(unix)]
    pub fn pty() -> Self {
        const VIRTUAL_PORT_LINK: &str = "/dev/ttyUSB9";

        let (mut master, slave) = TTYPort::pair().expect("Failed to create virtual serial port");

        master
            .set_timeout(Duration::from_millis(0))
            .expect("Failed to configure virtual serial port");

        if let Some(name) = slave.name() {
            // Revisit: Get rid of this
            //
            // Specifically here because ADTPro is annoying and doesn't let you enter port manually,
            // and only scans /dev/ttyUSB*, etc (but never /dev/pts/n) so we have to do this
            // nasty hack
            let linked = Command::new("sudo")
                .args(["ln", "-sf", &name, VIRTUAL_PORT_LINK])
                .status()
                .is_ok_and(|status| status.success());

            if linked {
                println!("Super Serial Card available at {VIRTUAL_PORT_LINK} (-> {name})");
            } else {
                println!(
                    "Super Serial Card available at {name} \
                     (couldn't sudo-link {VIRTUAL_PORT_LINK})"
                );
            }
        }

        Self(Box::new(master))
    }

    /// Open an existing serial device at `path` (e.g. `/dev/ttyUSB0` or `COM3`).
    /// On Unix, fall back to a virtual PTY (with a warning) if opening fails.
    /// On other platforms, report the failure without attempting a PTY fallback.
    pub fn open(path: &str) -> Self {
        match serialport::new(path, 9600)
            .timeout(Duration::from_millis(0))
            .open()
        {
            Ok(port) => {
                println!("Super Serial Card connected to {path}");
                Self(port)
            }
            Err(e) => {
                #[cfg(unix)]
                {
                    eprintln!(
                        "Failed to open serial port {path}: {e}; falling back to virtual PTY"
                    );
                    Self::pty()
                }
                #[cfg(not(unix))]
                {
                    panic!("Failed to open serial port {path}: {e}");
                }
            }
        }
    }
}

impl serial::SerialPort for StdSerialPort {
    fn read(&mut self) -> Option<u8> {
        let mut buf = [0];
        match self.0.read(&mut buf) {
            Ok(1) => Some(buf[0]),
            _ => None,
        }
    }

    fn write(&mut self, data: u8) {
        let _ = self.0.write(&[data]);
    }

    fn set_baud(&mut self, baud: serial::Baud) {
        let _ = self.0.set_baud_rate(baud.into());
    }

    fn set_word_length(&mut self, word_length: serial::WordLength) {
        let d = match word_length {
            serial::WordLength::_5 => serialport::DataBits::Five,
            serial::WordLength::_6 => serialport::DataBits::Six,
            serial::WordLength::_7 => serialport::DataBits::Seven,
            serial::WordLength::_8 => serialport::DataBits::Eight,
        };
        let _ = self.0.set_data_bits(d);
    }

    fn set_stop_bits(&mut self, stop_bits: serial::StopBits) {
        let s = match stop_bits {
            serial::StopBits::_1 => serialport::StopBits::One,
            serial::StopBits::_2 => serialport::StopBits::Two,
        };
        let _ = self.0.set_stop_bits(s);
    }

    fn set_parity(&mut self, parity: serial::Parity) {
        let p = match parity {
            serial::Parity::None | serial::Parity::Mark | serial::Parity::Space => {
                serialport::Parity::None
            }
            serial::Parity::Odd => serialport::Parity::Odd,
            serial::Parity::Even => serialport::Parity::Even,
        };
        let _ = self.0.set_parity(p);
    }

    fn rts_assert(&mut self, _assert: bool) {
        // Do nothing
    }

    fn brk_assert(&mut self, _assert: bool) {
        // Do nothing
    }

    fn cts_asserted(&mut self) -> bool {
        true
    }

    fn dtr_assert(&mut self, _assert: bool) {
        // Do nothing
    }

    fn dsr_asserted(&mut self) -> bool {
        true
    }

    fn dcd_asserted(&mut self) -> bool {
        true
    }

    fn parity_err(&mut self) -> bool {
        false
    }

    fn framing_err(&mut self) -> bool {
        false
    }

    fn overrun(&mut self) -> bool {
        false
    }
}
