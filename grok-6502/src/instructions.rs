use crate::*;

// Represents the "type" of instruction, mostly matching the groupings from the hardware manual
//
// `Misc` represents instructions that have unique bus behavior and need manual control
// over their cycles
//
// This is basically the 2nd layer of dispatch (after address mode dispatching)
#[derive(Clone, Copy)]
pub(crate) enum Instruction {
    SingleByte(fn(&mut Cpu)),
    Read(fn(&mut Cpu, data: u8)),
    Write(fn(&mut Cpu) -> u8),
    Rmw(fn(&mut Cpu, data: u8) -> u8),
    Branch(fn(&mut Cpu) -> bool),
    Push(fn(&mut Cpu) -> u8),
    Pull(fn(&mut Cpu, data: u8)),
    Jmp(fn(&mut Cpu, addr: u16)),
    // Annoying edge case because this guy can overwrite the address it is writing to
    Shr(fn(&mut Cpu) -> u8),
    Misc(fn(&mut Cpu, &mut dyn Bus)),
}

impl Cpu {
    // Commonly performed by quite a few instructions
    pub(crate) fn update_zn_flags(&mut self, result: u8) {
        self.registers.p.set(StatusFlags::Z, result == 0);
        self.registers.p.set(StatusFlags::N, result & 0x80 != 0);
    }

    pub(crate) fn compare(&mut self, reg: u8, data: u8) {
        let result = reg.wrapping_sub(data);
        self.update_zn_flags(result);
        self.registers.p.set(StatusFlags::C, reg >= data);
    }

    // SingleByte
    pub(crate) fn clc(&mut self) {
        self.registers.p &= !StatusFlags::C;
    }

    pub(crate) fn cld(&mut self) {
        self.registers.p &= !StatusFlags::D;
    }

    pub(crate) fn cli(&mut self) {
        self.registers.p &= !StatusFlags::I;
    }

    pub(crate) fn clv(&mut self) {
        self.registers.p &= !StatusFlags::V;
    }

    pub(crate) fn dex(&mut self) {
        self.registers.x = self.registers.x.wrapping_sub(1);
        self.update_zn_flags(self.registers.x);
    }

    pub(crate) fn dey(&mut self) {
        self.registers.y = self.registers.y.wrapping_sub(1);
        self.update_zn_flags(self.registers.y);
    }

    pub(crate) fn inx(&mut self) {
        self.registers.x = self.registers.x.wrapping_add(1);
        self.update_zn_flags(self.registers.x);
    }

    pub(crate) fn iny(&mut self) {
        self.registers.y = self.registers.y.wrapping_add(1);
        self.update_zn_flags(self.registers.y);
    }

    pub(crate) fn sec(&mut self) {
        self.registers.p |= StatusFlags::C;
    }

    pub(crate) fn sed(&mut self) {
        self.registers.p |= StatusFlags::D;
    }

    pub(crate) fn sei(&mut self) {
        self.registers.p |= StatusFlags::I;
    }

    pub(crate) fn tax(&mut self) {
        self.update_zn_flags(self.registers.a);
        self.registers.x = self.registers.a;
    }

    pub(crate) fn tay(&mut self) {
        self.update_zn_flags(self.registers.a);
        self.registers.y = self.registers.a;
    }

    pub(crate) fn tsx(&mut self) {
        self.update_zn_flags(self.registers.s);
        self.registers.x = self.registers.s;
    }

    pub(crate) fn txa(&mut self) {
        self.update_zn_flags(self.registers.x);
        self.registers.a = self.registers.x;
    }

    pub(crate) fn txs(&mut self) {
        self.registers.s = self.registers.x;
    }

    pub(crate) fn tya(&mut self) {
        self.update_zn_flags(self.registers.y);
        self.registers.a = self.registers.y;
    }

    // Read
    pub(crate) fn adc(&mut self, data: u8) {
        let carry = self.registers.p.contains(StatusFlags::C) as u16;
        let a = self.registers.a as u16;
        let d = data as u16;

        let bsum = a + d + carry;
        let mut sum = if self.registers.p.contains(StatusFlags::D) {
            // Add low nibbles
            let mut lo = carry + (a & 0x0F) + (d & 0x0F);

            // Perform correction and set the carry bit
            if lo > 0x09 {
                lo = ((lo + 0x06) & 0x0F) | 0x10;
            }

            // Add high nibbles plus corrected low nibble
            (a & 0xF0) + (d & 0xF0) + lo
        } else {
            bsum
        };

        // Must set negative and overflow flags before correcting high nibble
        self.registers.p.set(StatusFlags::N, sum & 0x80 != 0);
        self.registers
            .p
            .set(StatusFlags::V, (!(a ^ d) & (a ^ sum) & 0x80) != 0);

        // Correct high nibble
        if self.registers.p.contains(StatusFlags::D) && sum > 0x9F {
            sum += 0x60;
        }

        // Now set carry flag
        self.registers.p.set(StatusFlags::C, sum > 0xFF);
        // Zero flag is always set based on binary addition
        self.registers.p.set(StatusFlags::Z, bsum as u8 == 0);

        self.registers.a = sum as u8;
    }

    pub(crate) fn and(&mut self, data: u8) {
        self.registers.a &= data;
        self.update_zn_flags(self.registers.a);
    }

    pub(crate) fn bit(&mut self, data: u8) {
        self.registers
            .p
            .set(StatusFlags::Z, self.registers.a & data == 0);
        self.registers
            .p
            .set(StatusFlags::V, data & StatusFlags::V.bits() != 0);
        self.registers
            .p
            .set(StatusFlags::N, data & StatusFlags::N.bits() != 0);
    }

    pub(crate) fn cmp(&mut self, data: u8) {
        self.compare(self.registers.a, data);
    }

    pub(crate) fn cpx(&mut self, data: u8) {
        self.compare(self.registers.x, data);
    }

    pub(crate) fn cpy(&mut self, data: u8) {
        self.compare(self.registers.y, data);
    }

    pub(crate) fn eor(&mut self, data: u8) {
        self.registers.a ^= data;
        self.update_zn_flags(self.registers.a);
    }

    pub(crate) fn lda(&mut self, data: u8) {
        self.registers.a = data;
        self.update_zn_flags(self.registers.a);
    }

    pub(crate) fn ldx(&mut self, data: u8) {
        self.registers.x = data;
        self.update_zn_flags(self.registers.x);
    }

    pub(crate) fn ldy(&mut self, data: u8) {
        self.registers.y = data;
        self.update_zn_flags(self.registers.y);
    }

    pub(crate) fn ora(&mut self, data: u8) {
        self.registers.a |= data;
        self.update_zn_flags(self.registers.a);
    }

    pub(crate) fn sbc(&mut self, data: u8) {
        // We subtract the inverted carry bit
        let borrow = !self.registers.p.contains(StatusFlags::C) as u16;
        let a = self.registers.a as u16;
        let d = data as u16;

        let bsub = a.wrapping_sub(d).wrapping_sub(borrow);
        let sum = if self.registers.p.contains(StatusFlags::D) {
            // Subtract low nibbles and inverted carry
            let mut lo = (a & 0x0F).wrapping_sub(d & 0x0F).wrapping_sub(borrow);

            // Perform correction
            // 'fix' represents if the low nibble underflowed
            let mut fix = 0;
            if lo & 0x10 != 0 {
                lo = lo.wrapping_sub(0x06) & 0x0F;
                fix = 1;
            }

            // Subtract high nibbles and 1 if corrected lower nibble underflowed
            let mut hi = (a >> 4).wrapping_sub(d >> 4).wrapping_sub(fix);
            if hi & 0x10 != 0 {
                hi = hi.wrapping_sub(0x06);
            }

            // Merge high and low nibbles
            (hi << 4) | (lo & 0x0F)
        } else {
            bsub
        };

        // Update flags (SBC always updates flags based on binary result)
        // Thus decimal mode has no effect here
        self.update_zn_flags(bsub as u8);
        // We check overflow based on the 1's complement of the operand
        self.registers
            .p
            .set(StatusFlags::V, (a ^ d) & (a ^ bsub) & 0x80 != 0);
        // In SBC case, carry is set if a borrow did NOT occur
        self.registers.p.set(StatusFlags::C, bsub <= 0xFF);

        self.registers.a = sum as u8;
    }

    // Write
    pub(crate) fn sta(&mut self) -> u8 {
        self.registers.a
    }

    pub(crate) fn stx(&mut self) -> u8 {
        self.registers.x
    }

    pub(crate) fn sty(&mut self) -> u8 {
        self.registers.y
    }

    // Rmw
    pub(crate) fn asl(&mut self, data: u8) -> u8 {
        self.registers.p.set(StatusFlags::C, data & 0x80 != 0);
        let result = data << 1;
        self.update_zn_flags(result);
        result
    }

    pub(crate) fn dec(&mut self, data: u8) -> u8 {
        let result = data.wrapping_sub(1);
        self.update_zn_flags(result);
        result
    }

    pub(crate) fn inc(&mut self, data: u8) -> u8 {
        let result = data.wrapping_add(1);
        self.update_zn_flags(result);
        result
    }

    pub(crate) fn lsr(&mut self, data: u8) -> u8 {
        self.registers.p.set(StatusFlags::C, data & 0x01 != 0);
        let result = data >> 1;
        self.update_zn_flags(result);
        result
    }

    pub(crate) fn rol(&mut self, data: u8) -> u8 {
        let old_carry = self.registers.p.contains(StatusFlags::C) as u8;
        self.registers.p.set(StatusFlags::C, data & 0x80 != 0);
        let result = (data << 1) | old_carry;
        self.update_zn_flags(result);
        result
    }

    pub(crate) fn ror(&mut self, data: u8) -> u8 {
        let old_carry = self.registers.p.contains(StatusFlags::C) as u8;
        self.registers.p.set(StatusFlags::C, data & 0x01 != 0);
        let result = (data >> 1) | (old_carry << 7);
        self.update_zn_flags(result);
        result
    }

    // Branch
    pub(crate) fn bcc(&mut self) -> bool {
        !self.registers.p.contains(StatusFlags::C)
    }

    pub(crate) fn bcs(&mut self) -> bool {
        self.registers.p.contains(StatusFlags::C)
    }

    pub(crate) fn beq(&mut self) -> bool {
        self.registers.p.contains(StatusFlags::Z)
    }

    pub(crate) fn bmi(&mut self) -> bool {
        self.registers.p.contains(StatusFlags::N)
    }

    pub(crate) fn bne(&mut self) -> bool {
        !self.registers.p.contains(StatusFlags::Z)
    }

    pub(crate) fn bpl(&mut self) -> bool {
        !self.registers.p.contains(StatusFlags::N)
    }

    pub(crate) fn bvc(&mut self) -> bool {
        !self.registers.p.contains(StatusFlags::V)
    }

    pub(crate) fn bvs(&mut self) -> bool {
        self.registers.p.contains(StatusFlags::V)
    }

    // Push
    pub(crate) fn pha(&mut self) -> u8 {
        self.registers.a
    }

    pub(crate) fn php(&mut self) -> u8 {
        (self.registers.p | StatusFlags::B).bits()
    }

    // Pull
    pub(crate) fn pla(&mut self, data: u8) {
        self.registers.a = data;
        self.update_zn_flags(self.registers.a);
    }

    pub(crate) fn plp(&mut self, data: u8) {
        // We should ignore the Break and Extension flags from the pop
        self.registers.p &= StatusFlags::B | StatusFlags::E;
        self.registers.p |=
            StatusFlags::from_bits_truncate(data) & !(StatusFlags::B | StatusFlags::E);
    }

    // Jump
    pub(crate) fn jmp(&mut self, addr: u16) {
        self.registers.pc = addr;
    }

    // Misc
    // These instructions don't fit cleanly into the dispatch paths,
    // so they manually cycle through their state machine and handle bus transactions
    pub(crate) fn brk(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T1 (Dummy read)
            3 => self.fetch_pc(bus),
            4 => (),

            // T2 (Push PC high byte to stack)
            5 => self.stack_push(bus, (self.registers.pc >> 8) as u8),
            6 => (),

            // T3 (Push PC low byte to stack)
            7 => self.stack_push(bus, (self.registers.pc & 0xFF) as u8),
            8 => (),

            // T4 (Push status reg to stack)
            9 => {
                let data = self.php();
                self.stack_push(bus, data);
            }
            10 => (),

            // Note: This currently hardcodes interrupt vector,
            // but will need to support NMI vector as well
            // (reset vector is not needed here since it is covered manually by Reset state)

            // T5 (Fetch low byte from interrupt vector)
            11 => bus.start_read(INTR_VECTOR),
            12 => self.registers.internal.scratch[0] = bus.data(),

            // T6 (Fetch high byte from interrupt vector + jump)
            13 => bus.start_read(INTR_VECTOR + 1),
            14 => {
                self.registers.internal.scratch[1] = bus.data();
                self.registers.pc = u16::from_le_bytes(self.registers.internal.scratch);
                self.registers.p |= StatusFlags::I;
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    pub(crate) fn jsr(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T1 (Fetch low byte of subroutine address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            // T2 (Dummy read)
            5 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
            6 => (),

            // T3 (Push PC high byte to stack)
            7 => self.stack_push(bus, (self.registers.pc >> 8) as u8),
            8 => (),

            // T4 (Push PC low byte to stack)
            9 => self.stack_push(bus, (self.registers.pc & 0xFF) as u8),
            10 => (),

            // T5 (Fetch high byte of subroutine address)
            11 => bus.start_read(self.registers.pc),
            12 => {
                self.registers.internal.scratch[1] = bus.data();
                self.registers.pc = u16::from_le_bytes(self.registers.internal.scratch);
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    pub(crate) fn rti(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T1 (Dummy read)
            3 => self.fetch_pc(bus),
            4 => (),

            // T2 (Dummy read)
            5 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
            6 => (),

            // T3 (Pop status reg from stack)
            7 => self.stack_pop(bus),
            8 => {
                let data = bus.data();
                self.plp(data);
            }

            // T4 (Pop PC low byte from stack)
            9 => self.stack_pop(bus),
            10 => self.registers.internal.scratch[0] = bus.data(),

            // T5 (Pop PC high byte from stack)
            11 => self.stack_pop(bus),
            12 => {
                self.registers.internal.scratch[1] = bus.data();
                self.registers.pc = u16::from_le_bytes(self.registers.internal.scratch);
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    pub(crate) fn rts(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T1 (Dummy read)
            3 => self.fetch_pc(bus),
            4 => (),

            // T2 (Dummy read)
            5 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
            6 => (),

            // T3 (Pop PC low byte from stack)
            7 => self.stack_pop(bus),
            8 => self.registers.internal.scratch[0] = bus.data(),

            // T4 (Pop PC high byte from stack)
            9 => self.stack_pop(bus),
            10 => self.registers.internal.scratch[1] = bus.data(),

            // T5 (Dummy read from popped PC + jump)
            11 => {
                self.registers.pc = u16::from_le_bytes(self.registers.internal.scratch);
                bus.start_read(self.registers.pc);
            }
            12 => {
                // Increment happens after dummy read
                self.registers.pc = self.registers.pc.wrapping_add(1);
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    // No-op
    pub(crate) fn nop(&mut self) {
        // Intentionally do nothing
    }

    pub(crate) fn nop_read(&mut self, _data: u8) {
        // Intentionally do nothing
    }

    // Illegal
    // Reference: https://www.masswerk.at/nowgobang/2021/6502-illegal-opcodes
    pub(crate) fn alr(&mut self, data: u8) {
        self.and(data);
        self.registers.a = self.lsr(self.registers.a);
    }

    pub(crate) fn anc(&mut self, data: u8) {
        self.and(data);
        self.registers
            .p
            .set(StatusFlags::C, self.registers.a & 0x80 != 0);
    }

    pub(crate) fn ane(&mut self, data: u8) {
        /* This is a highly unstable operation with non-deterministic behavior in reality.
        Things like temperature can affect the value of this 'magic' constant! However, 0xEE
        seems to be the most common result for 'magic' and is the constant used in
        Tom Harte's tests. */
        const MAGIC: u8 = 0xEE;
        self.registers.a = (self.registers.a | MAGIC) & self.registers.x;
        self.and(data);
    }

    pub(crate) fn arr(&mut self, data: u8) {
        self.and(data);
        let and_res = self.registers.a;
        self.registers.a = self.ror(self.registers.a);
        let ror_res = self.registers.a;

        // Overflow is set based on XOR of bits 6 and 5 of result
        self.registers
            .p
            .set(StatusFlags::V, ((ror_res >> 6) ^ (ror_res >> 5)) & 1 != 0);

        // This instruction uses ADC circuitry, so decimal mode requires fixups
        if self.registers.p.contains(StatusFlags::D) {
            let mut result = (ror_res & 0x0F) + if and_res & 0x0F > 4 { 6 } else { 0 };
            result = (result & 0x0F) | (ror_res & 0xF0);

            if and_res & 0xF0 > 0x40 {
                result = result.wrapping_add(0x60);
            }

            self.registers.p.set(StatusFlags::C, and_res & 0xF0 > 0x40);
            self.registers.a = result;
        } else {
            self.registers
                .p
                .set(StatusFlags::C, ror_res & (1 << 6) != 0);
        }
    }

    pub(crate) fn dcp(&mut self, data: u8) -> u8 {
        let res = self.dec(data);
        self.cmp(res);
        res
    }

    pub(crate) fn isc(&mut self, data: u8) -> u8 {
        let res = self.inc(data);
        self.sbc(res);
        res
    }

    pub(crate) fn jam(&mut self, bus: &mut dyn Bus) {
        match self.hcycle {
            // T1 (Dummy read)
            3 => bus.start_read(self.registers.pc),
            4 => (),

            // T2 (Dummy read + halt)
            5 => bus.start_read(self.registers.pc),
            6 => {
                self.state = State::Halt;
                self.registers.pc = self.registers.pc.wrapping_sub(1);
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    pub(crate) fn las(&mut self, data: u8) {
        let result = data & self.registers.s;
        self.registers.a = result;
        self.registers.x = result;
        self.registers.s = result;
        self.update_zn_flags(result);
    }

    pub(crate) fn lax(&mut self, data: u8) {
        self.lda(data);
        self.ldx(data);
    }

    pub(crate) fn lxa(&mut self, data: u8) {
        /* This is a highly unstable operation with non-deterministic behavior in reality.
        Things like temperature can affect the value of this 'magic' constant! However, 0xEE
        seems to be the most common result for 'magic' and is the constant used in
        Tom Harte's tests. */
        const MAGIC: u8 = 0xEE;
        self.registers.a |= MAGIC;
        self.and(data);
        self.registers.x = self.registers.a;
    }

    pub(crate) fn rla(&mut self, data: u8) -> u8 {
        let res = self.rol(data);
        self.and(res);
        res
    }

    pub(crate) fn rra(&mut self, data: u8) -> u8 {
        let res = self.ror(data);
        self.adc(res);
        res
    }

    pub(crate) fn sax(&mut self) -> u8 {
        self.registers.a & self.registers.x
    }

    pub(crate) fn sbx(&mut self, data: u8) {
        let res = self.registers.a & self.registers.x;
        self.registers.x = res.wrapping_sub(data);
        self.update_zn_flags(self.registers.x);
        self.registers.p.set(StatusFlags::C, res >= data);
    }

    pub(crate) fn shr(&mut self, base_addr: u16, eff_addr: u16, data: u8) -> (u16, u8) {
        let adh = ((base_addr >> 8) as u8).wrapping_add(1);
        let data = data & adh;

        // If we have a page crossing, we should NOT increment the high byte,
        // and the result of the AND operation should overwrite the high byte
        // of the effective address
        let target = if (eff_addr & 0xFF00) != (base_addr & 0xFF00) {
            ((data as u16) << 8) | (eff_addr & 0xFF)
        } else {
            eff_addr
        };
        (target, data)
    }

    pub(crate) fn sha(&mut self) -> u8 {
        self.registers.a & self.registers.x
    }

    pub(crate) fn shx(&mut self) -> u8 {
        self.registers.x
    }

    pub(crate) fn shy(&mut self) -> u8 {
        self.registers.y
    }

    pub(crate) fn slo(&mut self, data: u8) -> u8 {
        let res = self.asl(data);
        self.ora(res);
        res
    }

    pub(crate) fn sre(&mut self, data: u8) -> u8 {
        let res = self.lsr(data);
        self.eor(res);
        res
    }

    pub(crate) fn tas(&mut self) -> u8 {
        self.registers.s = self.registers.a & self.registers.x;
        self.sha()
    }

    pub(crate) fn usb(&mut self, data: u8) {
        self.sbc(data);
    }
}
