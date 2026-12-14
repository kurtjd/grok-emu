use crate::*;
use instructions::Instruction;

/// 6502 assembly mnemonics.
pub mod mnemonic {
    macro_rules! mnemonic {
        ($name:ident) => {
            pub const $name: &str = stringify!($name);
        };
    }

    // Valid opcodes in alphabetical order
    mnemonic!(ADC);
    mnemonic!(AND);
    mnemonic!(ASL);
    mnemonic!(BCC);
    mnemonic!(BCS);
    mnemonic!(BEQ);
    mnemonic!(BIT);
    mnemonic!(BMI);
    mnemonic!(BNE);
    mnemonic!(BPL);
    mnemonic!(BRK);
    mnemonic!(BVC);
    mnemonic!(BVS);
    mnemonic!(CLC);
    mnemonic!(CLD);
    mnemonic!(CLI);
    mnemonic!(CLV);
    mnemonic!(CMP);
    mnemonic!(CPX);
    mnemonic!(CPY);
    mnemonic!(DEC);
    mnemonic!(DEX);
    mnemonic!(DEY);
    mnemonic!(EOR);
    mnemonic!(INC);
    mnemonic!(INX);
    mnemonic!(INY);
    mnemonic!(JMP);
    mnemonic!(JSR);
    mnemonic!(LDA);
    mnemonic!(LDX);
    mnemonic!(LDY);
    mnemonic!(LSR);
    mnemonic!(NOP);
    mnemonic!(ORA);
    mnemonic!(PHA);
    mnemonic!(PHP);
    mnemonic!(PLA);
    mnemonic!(PLP);
    mnemonic!(ROL);
    mnemonic!(ROR);
    mnemonic!(RTI);
    mnemonic!(RTS);
    mnemonic!(SBC);
    mnemonic!(SEC);
    mnemonic!(SED);
    mnemonic!(SEI);
    mnemonic!(STA);
    mnemonic!(STX);
    mnemonic!(STY);
    mnemonic!(TAX);
    mnemonic!(TAY);
    mnemonic!(TSX);
    mnemonic!(TXA);
    mnemonic!(TXS);
    mnemonic!(TYA);

    // Illegal opcodes in alphabetic order
    mnemonic!(ALR);
    mnemonic!(ANC);
    mnemonic!(ANE);
    mnemonic!(ARR);
    mnemonic!(DCP);
    mnemonic!(ISC);
    mnemonic!(JAM);
    mnemonic!(LAS);
    mnemonic!(LAX);
    mnemonic!(LXA);
    mnemonic!(RLA);
    mnemonic!(RRA);
    mnemonic!(SAX);
    mnemonic!(SBX);
    mnemonic!(SHA);
    mnemonic!(SHX);
    mnemonic!(SHY);
    mnemonic!(SLO);
    mnemonic!(SRE);
    mnemonic!(TAS);
    mnemonic!(USB);
}

/// The addressing mode of an opcode.
pub enum AddrMode {
    /// Accumulator.
    Acm0,
    /// Absolute.
    Abs0,
    /// Absolute indexed with X.
    AbsX,
    /// Absolute indexed with Y.
    AbsY,
    /// Immediate.
    Imm0,
    /// Implied.
    Imp0,
    /// Indirect.
    Ind0,
    /// Indexed indirect with X.
    IndX,
    /// Indirect indexed with Y.
    IndY,
    /// Relative.
    Rel0,
    /// Zero page.
    Zpg0,
    /// Zero page indexed with X.
    ZpgX,
    /// Zero page indexed with Y.
    ZpgY,
    /// Annoying edge case for JSR which has the same length as [`Self::Abs0`],
    /// but we can't use the ABS dispatch patch for it
    Jsr,
}

impl AddrMode {
    /// Returns the length of the address mode (number of bytes, including operands).
    pub fn length(&self) -> usize {
        match self {
            Self::Acm0 | Self::Imp0 => 1,
            Self::Imm0
            | Self::Zpg0
            | Self::Rel0
            | Self::ZpgX
            | Self::ZpgY
            | Self::IndX
            | Self::IndY => 2,
            Self::Abs0 | Self::AbsX | Self::AbsY | Self::Ind0 | Self::Jsr => 3,
        }
    }
}

/// A single opcode.
pub struct Opcode {
    pub(crate) instr: Instruction,
    /// The opcode's addressing mode.
    pub mode: AddrMode,
    /// The opcode's assembly mnemonic.
    pub mnemonic: &'static str,
}

/// The 6502 opcode table.
pub static OPCODES: [Opcode; 0x100] = [
    // $00-$0F
    Opcode {
        instr: Instruction::Misc(Cpu::brk),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::BRK,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::SLO,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::asl),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ASL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::SLO,
    },
    Opcode {
        instr: Instruction::Push(Cpu::php),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::PHP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::asl),
        mode: AddrMode::Acm0,
        mnemonic: mnemonic::ASL,
    },
    Opcode {
        instr: Instruction::Read(Cpu::anc),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ANC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::asl),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ASL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::SLO,
    },
    // $10-$1F
    Opcode {
        instr: Instruction::Branch(Cpu::bpl),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BPL,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::SLO,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::asl),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ASL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::SLO,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::clc),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::CLC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::SLO,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ora),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ORA,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::asl),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ASL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::slo),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::SLO,
    },
    // $20-$2F
    Opcode {
        instr: Instruction::Misc(Cpu::jsr),
        // Technically more like an ABS0 but follows dispatch path better as Imp0
        mode: AddrMode::Jsr,
        mnemonic: mnemonic::JSR,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::RLA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::bit),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::BIT,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rol),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ROL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::RLA,
    },
    Opcode {
        instr: Instruction::Pull(Cpu::plp),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::PLP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rol),
        mode: AddrMode::Acm0,
        mnemonic: mnemonic::ROL,
    },
    Opcode {
        instr: Instruction::Read(Cpu::anc),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ANC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::bit),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::BIT,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rol),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ROL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::RLA,
    },
    // $30-$3F
    Opcode {
        instr: Instruction::Branch(Cpu::bmi),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BMI,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::RLA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rol),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ROL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::RLA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::sec),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::SEC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::RLA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::and),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::AND,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rol),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ROL,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rla),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::RLA,
    },
    // $40-$4F
    Opcode {
        instr: Instruction::Misc(Cpu::rti),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::RTI,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::SRE,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::lsr),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::LSR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::SRE,
    },
    Opcode {
        instr: Instruction::Push(Cpu::pha),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::PHA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::lsr),
        mode: AddrMode::Acm0,
        mnemonic: mnemonic::LSR,
    },
    Opcode {
        instr: Instruction::Read(Cpu::alr),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ALR,
    },
    Opcode {
        instr: Instruction::Jmp(Cpu::jmp),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::JMP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::lsr),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::LSR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::SRE,
    },
    // $50-$5F
    Opcode {
        instr: Instruction::Branch(Cpu::bvc),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BVC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::SRE,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::lsr),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::LSR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::SRE,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::cli),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::CLI,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::SRE,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::eor),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::EOR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::lsr),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::LSR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::sre),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::SRE,
    },
    // $60-$6F
    Opcode {
        instr: Instruction::Misc(Cpu::rts),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::RTS,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::RRA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::ror),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ROR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::RRA,
    },
    Opcode {
        instr: Instruction::Pull(Cpu::pla),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::PLA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::ror),
        mode: AddrMode::Acm0,
        mnemonic: mnemonic::ROR,
    },
    Opcode {
        instr: Instruction::Read(Cpu::arr),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ARR,
    },
    Opcode {
        instr: Instruction::Jmp(Cpu::jmp),
        mode: AddrMode::Ind0,
        mnemonic: mnemonic::JMP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::ror),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ROR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::RRA,
    },
    // $70-$7F
    Opcode {
        instr: Instruction::Branch(Cpu::bvs),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BVS,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::RRA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::ror),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ROR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::RRA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::sei),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::SEI,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::RRA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::adc),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ADC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::ror),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ROR,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::rra),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::RRA,
    },
    // $80-$8F
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sax),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::SAX,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sty),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::STY,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Write(Cpu::stx),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::STX,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sax),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::SAX,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::dey),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::DEY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::txa),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TXA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ane),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::ANE,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sty),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::STY,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Write(Cpu::stx),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::STX,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sax),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::SAX,
    },
    // $90-$9F
    Opcode {
        instr: Instruction::Branch(Cpu::bcc),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BCC,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Shr(Cpu::sha),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::SHA,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sty),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::STY,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Write(Cpu::stx),
        mode: AddrMode::ZpgY,
        mnemonic: mnemonic::STX,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sax),
        mode: AddrMode::ZpgY,
        mnemonic: mnemonic::SAX,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::tya),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TYA,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::txs),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TXS,
    },
    Opcode {
        instr: Instruction::Shr(Cpu::tas),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::TAS,
    },
    Opcode {
        instr: Instruction::Shr(Cpu::shy),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::SHY,
    },
    Opcode {
        instr: Instruction::Write(Cpu::sta),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::STA,
    },
    Opcode {
        instr: Instruction::Shr(Cpu::shx),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::SHX,
    },
    Opcode {
        instr: Instruction::Shr(Cpu::sha),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::SHA,
    },
    // $A0-$AF
    Opcode {
        instr: Instruction::Read(Cpu::ldy),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::LDY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldx),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::LDX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::LAX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldy),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::LDY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldx),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::LDX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::LAX,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::tay),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TAY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::tax),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TAX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lxa),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::LXA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldy),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::LDY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldx),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::LDX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::LAX,
    },
    // $B0-$BF
    Opcode {
        instr: Instruction::Branch(Cpu::bcs),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BCS,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::LAX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldy),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::LDY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldx),
        mode: AddrMode::ZpgY,
        mnemonic: mnemonic::LDX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::ZpgY,
        mnemonic: mnemonic::LAX,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::clv),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::CLV,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::tsx),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::TSX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::las),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::LAS,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldy),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::LDY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lda),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::LDA,
    },
    Opcode {
        instr: Instruction::Read(Cpu::ldx),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::LDX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::lax),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::LAX,
    },
    // $C0-$CF
    Opcode {
        instr: Instruction::Read(Cpu::cpy),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::CPY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::DCP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cpy),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::CPY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dec),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::DEC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::DCP,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::iny),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::INY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::dex),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::DEX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbx),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::SBX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cpy),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::CPY,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dec),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::DEC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::DCP,
    },
    // $D0-$DF
    Opcode {
        instr: Instruction::Branch(Cpu::bne),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BNE,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::DCP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dec),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::DEC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::DCP,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::cld),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::CLD,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::DCP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cmp),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::CMP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dec),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::DEC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::dcp),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::DCP,
    },
    // $E0-$EF
    Opcode {
        instr: Instruction::Read(Cpu::cpx),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::CPX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::IndX,
        mnemonic: mnemonic::ISC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cpx),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::CPX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::inc),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::INC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::Zpg0,
        mnemonic: mnemonic::ISC,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::inx),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::INX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::usb),
        mode: AddrMode::Imm0,
        mnemonic: mnemonic::USB,
    },
    Opcode {
        instr: Instruction::Read(Cpu::cpx),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::CPX,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::inc),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::INC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::Abs0,
        mnemonic: mnemonic::ISC,
    },
    // $F0-$FF
    Opcode {
        instr: Instruction::Branch(Cpu::beq),
        mode: AddrMode::Rel0,
        mnemonic: mnemonic::BEQ,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Misc(Cpu::jam),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::JAM,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::IndY,
        mnemonic: mnemonic::ISC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::inc),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::INC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::ZpgX,
        mnemonic: mnemonic::ISC,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::sed),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::SED,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::SingleByte(Cpu::nop),
        mode: AddrMode::Imp0,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::AbsY,
        mnemonic: mnemonic::ISC,
    },
    Opcode {
        instr: Instruction::Read(Cpu::nop_read),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::NOP,
    },
    Opcode {
        instr: Instruction::Read(Cpu::sbc),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::SBC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::inc),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::INC,
    },
    Opcode {
        instr: Instruction::Rmw(Cpu::isc),
        mode: AddrMode::AbsX,
        mnemonic: mnemonic::ISC,
    },
];
