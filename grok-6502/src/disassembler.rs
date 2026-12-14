use crate::opcodes::*;

/// 6502 disassembler.
pub struct Disassembler {}

/// 6502 disassembly output.
#[derive(Default)]
pub struct Disassembly {
    /// If the binary slice contained remainder bytes that were unable to be decoded,
    /// this carries the index in the slice where they begin.
    pub remainder_offset: Option<usize>,
    /// List of disassembled opcodes.
    pub opcodes: Vec<Opcode>,
}

/// A disassembled opcode.
pub struct Opcode {
    /// The CPU address of the opcode.
    pub address: u16,
    /// The length of the opcode.
    pub length: usize,
    /// The assembly text of the opcode.
    pub text: String,
}

impl Disassembler {
    /// Disassembles a binary slice containing raw 6502 machine code and returns the [`Disassembly`].
    ///
    /// `origin` denotes the address in memory where the binary would start.
    ///
    /// This makes no attempt to distinguish data from code, so if your slice contains data,
    /// then expect gibberish in return.
    pub fn disassemble(origin: u16, binary: &[u8]) -> Disassembly {
        let mut disasm = Disassembly::default();
        let mut index = 0;

        while index < binary.len() {
            let opcode = &OPCODES[binary[index] as usize];
            if let Some(operands) = binary.get(index + 1..index + opcode.mode.length()) {
                let operand = match opcode.mode {
                    AddrMode::Acm0 | AddrMode::Imp0 => "".into(),
                    AddrMode::Imm0 => format!(" #${:02X}", operands[0]),
                    AddrMode::Zpg0 => format!(" ${:02X}", operands[0]),
                    AddrMode::Rel0 => {
                        let addr = origin
                            .wrapping_add(index as u16)
                            .wrapping_add(2)
                            .wrapping_add_signed(i16::from(operands[0] as i8));
                        format!(" ${:04X}", addr)
                    }
                    AddrMode::ZpgX => format!(" ${:02X},X", operands[0]),
                    AddrMode::ZpgY => format!(" ${:02X},Y", operands[0]),
                    AddrMode::IndX => format!(" (${:02X},X)", operands[0]),
                    AddrMode::IndY => format!(" (${:02X}),Y", operands[0]),
                    AddrMode::Ind0 => {
                        format!(" (${:04X})", u16::from_le_bytes([operands[0], operands[1]]))
                    }
                    AddrMode::Abs0 | AddrMode::Jsr => {
                        format!(" ${:04X}", u16::from_le_bytes([operands[0], operands[1]]))
                    }
                    AddrMode::AbsX => {
                        format!(" ${:04X},X", u16::from_le_bytes([operands[0], operands[1]]))
                    }
                    AddrMode::AbsY => {
                        format!(" ${:04X},Y", u16::from_le_bytes([operands[0], operands[1]]))
                    }
                };

                let instruction = Opcode {
                    address: origin.wrapping_add(index as u16),
                    length: opcode.mode.length(),
                    text: format!("{}{}", opcode.mnemonic, operand),
                };
                disasm.opcodes.push(instruction);

                index += opcode.mode.length();
            } else {
                break;
            }
        }

        disasm.remainder_offset = if index == binary.len() {
            None
        } else {
            Some(index)
        };
        disasm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_acm0() {
        let disasm = Disassembler::disassemble(0x0800, &[0x0A]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 1);
        assert_eq!(disasm.opcodes[0].text, "ASL");
    }

    #[test]
    fn test_imp0() {
        let disasm = Disassembler::disassemble(0x0800, &[0x18]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 1);
        assert_eq!(disasm.opcodes[0].text, "CLC");
    }

    #[test]
    fn test_imm0() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA9, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA #$42");
    }

    #[test]
    fn test_zpg0() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA5, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42");
    }

    #[test]
    fn test_zpgx() {
        let disasm = Disassembler::disassemble(0x0800, &[0xB5, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42,X");
    }

    #[test]
    fn test_zpgy() {
        let disasm = Disassembler::disassemble(0x0800, &[0xB6, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDX $42,Y");
    }

    #[test]
    fn test_abs0() {
        let disasm = Disassembler::disassemble(0x0800, &[0xAD, 0x37, 0x13]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 3);
        assert_eq!(disasm.opcodes[0].text, "LDA $1337");
    }

    #[test]
    fn test_absx() {
        let disasm = Disassembler::disassemble(0x0800, &[0xBD, 0x37, 0x13]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 3);
        assert_eq!(disasm.opcodes[0].text, "LDA $1337,X");
    }

    #[test]
    fn test_absy() {
        let disasm = Disassembler::disassemble(0x0800, &[0xB9, 0x37, 0x13]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 3);
        assert_eq!(disasm.opcodes[0].text, "LDA $1337,Y");
    }

    #[test]
    fn test_jsr() {
        let disasm = Disassembler::disassemble(0x0800, &[0x20, 0x37, 0x13]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 3);
        assert_eq!(disasm.opcodes[0].text, "JSR $1337");
    }

    #[test]
    fn test_ind0() {
        let disasm = Disassembler::disassemble(0x0800, &[0x6C, 0x37, 0x13]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 3);
        assert_eq!(disasm.opcodes[0].text, "JMP ($1337)");
    }

    #[test]
    fn test_indx() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA1, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA ($42,X)");
    }

    #[test]
    fn test_indy() {
        let disasm = Disassembler::disassemble(0x0800, &[0xB1, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA ($42),Y");
    }

    #[test]
    fn test_rel0() {
        let disasm = Disassembler::disassemble(0x0800, &[0xD0, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "BNE $0844");
    }

    #[test]
    fn test_rel0_signed() {
        let disasm = Disassembler::disassemble(0x0800, &[0xD0, 0xFE]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 1);
        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "BNE $0800");
    }

    #[test]
    fn test_two_instructions_equal_length() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA5, 0x42, 0xB6, 0x42]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 2);

        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42");
        assert_eq!(disasm.opcodes[1].address, 0x0802);
        assert_eq!(disasm.opcodes[1].length, 2);
        assert_eq!(disasm.opcodes[1].text, "LDX $42,Y");
    }

    #[test]
    fn test_two_instructions_different_length() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA5, 0x42, 0x0A]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 2);

        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42");
        assert_eq!(disasm.opcodes[1].address, 0x0802);
        assert_eq!(disasm.opcodes[1].length, 1);
        assert_eq!(disasm.opcodes[1].text, "ASL");
    }

    #[test]
    fn test_remainder() {
        let disasm = Disassembler::disassemble(0x0800, &[0xA5, 0x42, 0xB6]);
        assert_eq!(disasm.remainder_offset, Some(2));
        assert_eq!(disasm.opcodes.len(), 1);

        assert_eq!(disasm.opcodes[0].address, 0x0800);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42");
    }

    #[test]
    fn test_empty() {
        let disasm = Disassembler::disassemble(0x0800, &[]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 0);
    }

    #[test]
    fn test_instruction_addresses_wrap() {
        let disasm = Disassembler::disassemble(0xFFFF, &[0xA5, 0x42, 0x0A]);
        assert_eq!(disasm.remainder_offset, None);
        assert_eq!(disasm.opcodes.len(), 2);

        assert_eq!(disasm.opcodes[0].address, 0xFFFF);
        assert_eq!(disasm.opcodes[0].length, 2);
        assert_eq!(disasm.opcodes[0].text, "LDA $42");
        assert_eq!(disasm.opcodes[1].address, 0x0001);
        assert_eq!(disasm.opcodes[1].length, 1);
        assert_eq!(disasm.opcodes[1].text, "ASL");
    }
}
