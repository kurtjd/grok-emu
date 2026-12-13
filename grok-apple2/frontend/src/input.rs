use crate::audio::Machine;
use crate::debugger::StepKind;
use eframe::egui;

/// Carriage return — what the Apple II expects from the Return key.
const RETURN: u8 = b'\r';
/// ASCII backspace — the Apple II's delete/rubout code.
const BACKSPACE: u8 = 0x08;
/// ASCII escape — the Apple II's Esc key.
const ESCAPE: u8 = 0x1B;

/// Map an egui key to the *base* (unshifted) ASCII byte the core expects.
/// The core handles uppercasing and shift-symbol resolution itself, so we only
/// pass the raw key plus the shift/ctrl flags.
fn key_to_ascii(key: egui::Key) -> Option<u8> {
    use egui::Key::*;
    let c = match key {
        A => b'a',
        B => b'b',
        C => b'c',
        D => b'd',
        E => b'e',
        F => b'f',
        G => b'g',
        H => b'h',
        I => b'i',
        J => b'j',
        K => b'k',
        L => b'l',
        M => b'm',
        N => b'n',
        O => b'o',
        P => b'p',
        Q => b'q',
        R => b'r',
        S => b's',
        T => b't',
        U => b'u',
        V => b'v',
        W => b'w',
        X => b'x',
        Y => b'y',
        Z => b'z',
        Num0 => b'0',
        Num1 => b'1',
        Num2 => b'2',
        Num3 => b'3',
        Num4 => b'4',
        Num5 => b'5',
        Num6 => b'6',
        Num7 => b'7',
        Num8 => b'8',
        Num9 => b'9',
        Minus => b'-',
        Equals => b'=',
        OpenBracket => b'[',
        CloseBracket => b']',
        Semicolon => b';',
        Quote => b'\'',
        Comma => b',',
        Period => b'.',
        Slash => b'/',
        Backslash => b'\\',
        Space => b' ',
        Enter => RETURN,
        Backspace => BACKSPACE,
        _ => return None,
    };
    Some(c)
}

/// Translate this frame's egui keyboard events into emulator input.
///
/// Skipped while egui itself wants the keyboard (e.g. a focused text field) so
/// UI typing doesn't leak into the emulated machine.
///
/// Host-side actions requested via keyboard shortcuts that the app (not the
/// machine) must carry out. Menu shortcuts stay live even while paused.
#[derive(Default)]
pub struct HostRequests {
    /// F2 - reset the CPU through the execution controller.
    pub reset: bool,
    /// F3 — power cycle (rebuilds the whole machine).
    pub power_cycle: bool,
    /// F5 — toggle pause.
    pub toggle_pause: bool,
    /// F4 - show/hide the debugger.
    pub toggle_debugger: bool,
    /// F8 / F10 / Shift+F10 - cycle / instruction / frame step.
    pub step: Option<StepKind>,
    /// F6 — toggle 4x fast-forward.
    pub toggle_fast_forward: bool,
    /// F7 — toggle audio mute.
    pub toggle_mute: bool,
    /// F12 — save the current screen to disk as a PNG.
    pub take_screenshot: bool,
    /// F11 — toggle borderless fullscreen.
    pub toggle_fullscreen: bool,
}

/// Translate this frame's egui keyboard events into emulator input, returning
/// any host-side shortcuts the caller must act on.
///
/// Emulated input is skipped while egui wants the keyboard (e.g. a focused text
/// field). Host function-key shortcuts remain available.
///
/// While `paused`, emulated keys are swallowed (not forwarded to the frozen
/// machine), but the host/menu shortcuts (F2 reset, F3 power cycle, F4 debugger, F5 pause,
/// F6 fast-forward, F7 mute, F11 fullscreen, F12 screenshot) stay live — otherwise
/// F5 couldn't resume.
pub fn handle_input(machine: &mut Machine, ctx: &egui::Context, paused: bool) -> HostRequests {
    let mut requests = HostRequests::default();
    let emulated_input = !paused && !ctx.egui_wants_keyboard_input();

    let events = ctx.input(|i| i.events.clone());
    for event in events {
        match event {
            // Printable characters, already shift/layout-resolved by egui. This
            // covers letters, digits, and shifted symbols (+, @, :, ?, ...) that
            // egui delivers as distinct logical keys we'd otherwise have to remap.
            egui::Event::Text(text) if emulated_input => {
                for ch in text.chars() {
                    if ch.is_ascii() {
                        machine.input(ch as u8, false, false);
                    }
                }
            }
            // Control keys (no Text is emitted for these) and Ctrl-combinations.
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key {
                // Host/menu shortcuts stay live regardless of pause state.
                // F2 is a host-side reset shortcut, not an emulated key.
                egui::Key::F2 => requests.reset = true,
                // F3 is a host-side power-cycle shortcut, handled by the app.
                egui::Key::F3 => requests.power_cycle = true,
                egui::Key::F4 => requests.toggle_debugger = true,
                egui::Key::F5 => requests.toggle_pause = true,
                egui::Key::F6 => requests.toggle_fast_forward = true,
                egui::Key::F7 => requests.toggle_mute = true,
                egui::Key::F8 => requests.step = Some(StepKind::Cycle),
                egui::Key::F10 => {
                    requests.step = Some(if modifiers.shift {
                        StepKind::Frame
                    } else {
                        StepKind::Instruction
                    });
                }
                // F12 is a host-side screenshot shortcut, handled by the app.
                egui::Key::F12 => requests.take_screenshot = true,
                // F11 toggles fullscreen, handled by the app.
                egui::Key::F11 => requests.toggle_fullscreen = true,
                // Emulated keys are only forwarded while running.
                egui::Key::ArrowRight if emulated_input => machine.input_arrow(true),
                egui::Key::ArrowLeft if emulated_input => machine.input_arrow(false),
                egui::Key::Escape if emulated_input => machine.input(ESCAPE, false, false),
                egui::Key::Enter if emulated_input => machine.input(RETURN, false, false),
                egui::Key::Backspace if emulated_input => machine.input(BACKSPACE, false, false),
                // Printables come through Event::Text above; here we only forward
                // Ctrl+key (Text is suppressed while ctrl/cmd is held).
                _ if emulated_input && modifiers.ctrl => {
                    if let Some(ascii) = key_to_ascii(key) {
                        machine.input(ascii, false, true);
                    }
                }
                _ => {}
            },
            // egui swallows Ctrl+C/X/V into these before emitting a Key event, so
            // translate them back into emulator Ctrl-key presses (Ctrl+C is the
            // BASIC break, so this one actually matters).
            egui::Event::Copy if emulated_input => machine.input(b'c', false, true),
            egui::Event::Cut if emulated_input => machine.input(b'x', false, true),
            egui::Event::Paste(_) if emulated_input => machine.input(b'v', false, true),
            _ => {}
        }
    }

    requests
}

#[cfg(test)]
mod tests {
    use super::*;
    use grok_apple2_core::Apple2;

    fn key(key: egui::Key, shift: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        }
    }

    #[test]
    fn focused_debug_fields_keep_host_shortcuts_but_do_not_type_into_the_apple2() {
        let mut machine = Box::new(Apple2::new([0xea; 0x3000], [0; 0x800]));
        let ctx = egui::Context::default();
        let mut text = String::new();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id_salt("address"))
                .request_focus();
        });
        let mut requests = HostRequests::default();
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::Text("ABC".to_owned()),
                    key(egui::Key::F5, false),
                ],
                ..Default::default()
            },
            |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id_salt("address"));
                requests = handle_input(&mut machine, ui.ctx(), false);
            },
        );
        assert_eq!(text, "ABC");
        assert!(requests.toggle_pause);
        assert_eq!(machine.peek(0xc000), Some(0));
    }

    #[test]
    fn stepping_and_reset_shortcuts_are_requests_not_direct_execution() {
        let mut machine = Box::new(Apple2::new([0xea; 0x3000], [0; 0x800]));
        let ctx = egui::Context::default();
        for (event, kind) in [
            (key(egui::Key::F8, false), StepKind::Cycle),
            (key(egui::Key::F10, false), StepKind::Instruction),
            (key(egui::Key::F10, true), StepKind::Frame),
        ] {
            let mut requests = HostRequests::default();
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![key(egui::Key::F2, false), key(egui::Key::F4, false), event],
                    ..Default::default()
                },
                |ui| {
                    requests = handle_input(&mut machine, ui.ctx(), true);
                },
            );
            assert_eq!(requests.step, Some(kind));
            assert!(requests.reset);
            assert!(requests.toggle_debugger);
            assert!(machine.cpu().state() == grok_6502::State::Run);
            assert_eq!(machine.frame_cycle(), 0);
        }
    }
}
