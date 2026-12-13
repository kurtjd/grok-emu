pub(crate) mod game;
pub(crate) mod keyboard;
pub(crate) mod speaker;
pub(crate) mod video;

use crate::mem_map;
use grok_6502::bus::Bus;

pub(crate) struct Io {
    pub(crate) keyboard: keyboard::Keyboard,
    pub(crate) video: video::Video,
    pub(crate) speaker: speaker::Speaker,
    pub(crate) game: game::Game,
}

impl Io {
    pub(crate) fn decode(&mut self, bus: &mut dyn Bus) {
        match bus.addr() {
            mem_map::KEYBOARD_EN..mem_map::KEYBOARD_CLR => self.keyboard.decode(bus),
            mem_map::KEYBOARD_CLR..mem_map::CASSETTE_TOGGLE => self.keyboard.decode(bus),
            mem_map::CASSETTE_TOGGLE..mem_map::SPEAKER => (),
            mem_map::SPEAKER..mem_map::UTIL_STROBE => self.speaker.decode(),
            mem_map::UTIL_STROBE..mem_map::SCREEN_MODE => (),
            mem_map::SCREEN_MODE..mem_map::ANNUNCIATOR => self.video.decode(bus),
            mem_map::ANNUNCIATOR..mem_map::CASSETTE_IN => self.game.decode(bus),
            mem_map::CASSETTE_IN..mem_map::PUSHBTN_IN => (),
            mem_map::PUSHBTN_IN..mem_map::CONTROLLER_IN => self.game.decode(bus),
            mem_map::CONTROLLER_IN..mem_map::CASSETTE_IN_ALT => self.game.decode(bus),
            mem_map::CASSETTE_IN_ALT..mem_map::PUSHBTN_IN_ALT => (),
            mem_map::PUSHBTN_IN_ALT..mem_map::CONTROLLER_IN_ALT => self.game.decode(bus),
            mem_map::CONTROLLER_IN_ALT..mem_map::TIMER_TRIGGER => self.game.decode(bus),
            mem_map::TIMER_TRIGGER.. => self.game.decode(bus),
            _ => unreachable!(),
        }
    }

    pub(crate) fn peek(&self, addr: u16) -> Option<u8> {
        match addr {
            mem_map::KEYBOARD_EN..mem_map::KEYBOARD_CLR => self.keyboard.peek(addr),
            mem_map::KEYBOARD_CLR..mem_map::CASSETTE_TOGGLE => self.keyboard.peek(addr),
            mem_map::CASSETTE_TOGGLE..mem_map::SPEAKER => None,
            mem_map::SPEAKER..mem_map::UTIL_STROBE => self.speaker.peek(addr),
            mem_map::UTIL_STROBE..mem_map::SCREEN_MODE => None,
            mem_map::SCREEN_MODE..mem_map::ANNUNCIATOR => self.video.peek(addr),
            mem_map::ANNUNCIATOR..mem_map::CASSETTE_IN => self.game.peek(addr),
            mem_map::CASSETTE_IN..mem_map::PUSHBTN_IN => None,
            mem_map::PUSHBTN_IN..mem_map::CONTROLLER_IN => self.game.peek(addr),
            mem_map::CONTROLLER_IN..mem_map::CASSETTE_IN_ALT => self.game.peek(addr),
            mem_map::CASSETTE_IN_ALT..mem_map::PUSHBTN_IN_ALT => None,
            mem_map::PUSHBTN_IN_ALT..mem_map::CONTROLLER_IN_ALT => self.game.peek(addr),
            mem_map::CONTROLLER_IN_ALT..mem_map::TIMER_TRIGGER => self.game.peek(addr),
            mem_map::TIMER_TRIGGER.. => self.game.peek(addr),
            _ => unreachable!(),
        }
    }

    pub(crate) fn poke(&mut self, addr: u16, data: u8) -> Option<()> {
        match addr {
            mem_map::KEYBOARD_EN..mem_map::KEYBOARD_CLR => self.keyboard.poke(addr, data),
            mem_map::KEYBOARD_CLR..mem_map::CASSETTE_TOGGLE => self.keyboard.poke(addr, data),
            mem_map::CASSETTE_TOGGLE..mem_map::SPEAKER => None,
            mem_map::SPEAKER..mem_map::UTIL_STROBE => self.speaker.poke(addr, data),
            mem_map::UTIL_STROBE..mem_map::SCREEN_MODE => None,
            mem_map::SCREEN_MODE..mem_map::ANNUNCIATOR => self.video.poke(addr, data),
            mem_map::ANNUNCIATOR..mem_map::CASSETTE_IN => self.game.poke(addr, data),
            mem_map::CASSETTE_IN..mem_map::PUSHBTN_IN => None,
            mem_map::PUSHBTN_IN..mem_map::CONTROLLER_IN => self.game.poke(addr, data),
            mem_map::CONTROLLER_IN..mem_map::CASSETTE_IN_ALT => self.game.poke(addr, data),
            mem_map::CASSETTE_IN_ALT..mem_map::PUSHBTN_IN_ALT => None,
            mem_map::PUSHBTN_IN_ALT..mem_map::CONTROLLER_IN_ALT => self.game.poke(addr, data),
            mem_map::CONTROLLER_IN_ALT..mem_map::TIMER_TRIGGER => self.game.poke(addr, data),
            mem_map::TIMER_TRIGGER.. => self.game.poke(addr, data),
            _ => unreachable!(),
        }
    }
}
