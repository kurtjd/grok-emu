use crate::*;
use instructions::Instruction;
use opcodes::AddrMode;

impl Cpu {
    fn dispatch_acm0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;
        match self.hcycle {
            // T1 (Dummy read + execute)
            3 => bus.start_read(self.registers.pc),
            4 => match opcode.instr {
                Instruction::Rmw(exec) => {
                    self.registers.a = exec(self, self.registers.a);
                    self.end_instruction();
                }
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }
    }

    fn dispatch_abs0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch low byte of address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            // T2 (Fetch high byte of address)
            5 => self.fetch_pc(bus),
            6 => {
                self.registers.internal.scratch[1] = bus.data();

                // JMP instructions always end here
                if let Instruction::Jmp(exec) = opcode.instr {
                    let addr = u16::from_le_bytes(self.registers.internal.scratch);
                    exec(self, addr);
                    self.end_instruction();
                }
            }

            7.. => {
                let addr = u16::from_le_bytes(self.registers.internal.scratch);

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T3 (Fetch data + execute)
                        7 => bus.start_read(addr),
                        8 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T3 (Execute + write data)
                        7 => {
                            let data = exec(self);
                            bus.start_write(addr, data);
                        }
                        8 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T3 (Fetch data)
                        7 => bus.start_read(addr),
                        8 => self.registers.internal.scratch2[0] = bus.data(),

                        // T4 (Dummy write back unmodified data)
                        9 => bus.start_write(addr, self.registers.internal.scratch2[0]),
                        10 => (),

                        // T5 (Execute + write back modified data)
                        11 => {
                            let data = exec(self, self.registers.internal.scratch2[0]);
                            bus.start_write(addr, data);
                        }
                        12 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    fn dispatch_imp0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match opcode.instr {
            Instruction::SingleByte(exec) => match self.hcycle {
                // T1 (Dummy read + execute)
                3 => bus.start_read(self.registers.pc),
                4 => {
                    exec(self);
                    self.end_instruction();
                }
                _ => unreachable!(),
            },
            Instruction::Push(exec) => match self.hcycle {
                // T1 (Dummy read)
                3 => bus.start_read(self.registers.pc),
                4 => (),

                // T2 (Execute + push to stack)
                5 => {
                    let data = exec(self);
                    self.stack_push(bus, data);
                }
                6 => self.end_instruction(),
                _ => unreachable!(),
            },
            Instruction::Pull(exec) => match self.hcycle {
                // T1 (Dummy read)
                3 => bus.start_read(self.registers.pc),
                4 => (),

                // T2 (Dummy read)
                5 => bus.start_read(STACK_OFFSET + self.registers.s as u16),
                6 => (),

                // T3 (Pop from stack + execute)
                7 => self.stack_pop(bus),
                8 => {
                    exec(self, bus.data());
                    self.end_instruction();
                }
                _ => unreachable!(),
            },
            Instruction::Misc(exec) => exec(self, bus),
            _ => unreachable!(),
        }
    }

    fn dispatch_imm0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch immediate operand + execute)
            3 => self.fetch_pc(bus),
            4 => match opcode.instr {
                Instruction::Read(exec) => {
                    exec(self, bus.data());
                    self.end_instruction();
                }
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }
    }

    fn dispatch_abs_offset(&mut self, bus: &mut dyn Bus, offset: u8) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch low byte of address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            // T2 (Fetch high byte of address)
            5 => self.fetch_pc(bus),
            6 => self.registers.internal.scratch[1] = bus.data(),

            // T3 (Fetch data at base offset address)
            7 => {
                let addr = u16::from_le_bytes([
                    self.registers.internal.scratch[0].wrapping_add(offset),
                    self.registers.internal.scratch[1],
                ]);
                bus.start_read(addr);
            }
            8 => {
                // Only `Read` instructions can exit early here
                if let Instruction::Read(exec) = opcode.instr {
                    let addr = u16::from_le_bytes(self.registers.internal.scratch);
                    let eff_addr = addr.wrapping_add(offset as u16);

                    // No page was crossed, so end here
                    if (eff_addr & 0xFF00) == (addr & 0xFF00) {
                        exec(self, bus.data());
                        self.end_instruction();
                    }
                }
            }

            9.. => {
                let base_addr = u16::from_le_bytes(self.registers.internal.scratch);
                let eff_addr = base_addr.wrapping_add(offset as u16);

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T4 (Fetch data at effective address + execute)
                        9 => bus.start_read(eff_addr),
                        10 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T4 (Execute + write data to effective address)
                        9 => {
                            let data = exec(self);
                            bus.start_write(eff_addr, data);
                        }
                        10 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Shr(exec) => match self.hcycle {
                        // T4 (Execute + write data to (unstable) effective address)
                        9 => {
                            let data = exec(self);
                            let (target, data) = self.shr(base_addr, eff_addr, data);
                            bus.start_write(target, data);
                        }
                        10 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T4 (Fetch data at effective address)
                        9 => bus.start_read(eff_addr),
                        10 => self.registers.internal.scratch2[0] = bus.data(),

                        // T5 (Dummy write back unmodified data)
                        11 => bus.start_write(eff_addr, self.registers.internal.scratch2[0]),
                        12 => (),

                        // T6 (Execute + write back modified data)
                        13 => {
                            let data = exec(self, self.registers.internal.scratch2[0]);
                            bus.start_write(eff_addr, data);
                        }
                        14 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    fn dispatch_ind0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch low byte of indirect address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            // T2 (Fetch high byte of indirect address)
            5 => self.fetch_pc(bus),
            6 => self.registers.internal.scratch[1] = bus.data(),

            // T3 (Fetch low byte of jump address)
            7 => {
                let addr = u16::from_le_bytes(self.registers.internal.scratch);
                bus.start_read(addr);
            }
            8 => self.registers.internal.scratch2[0] = bus.data(),

            // T4 (Fetch high byte of jump address + execute)
            9 => {
                let addr = u16::from_le_bytes([
                    self.registers.internal.scratch[0].wrapping_add(1),
                    self.registers.internal.scratch[1],
                ]);
                bus.start_read(addr);
            }
            10 => {
                self.registers.internal.scratch2[1] = bus.data();
                match opcode.instr {
                    Instruction::Jmp(exec) => {
                        let addr = u16::from_le_bytes(self.registers.internal.scratch2);
                        exec(self, addr);
                        self.end_instruction();
                    }
                    Instruction::Misc(exec) => {
                        // Instruction will know address is in scratch2
                        exec(self, bus);
                        self.end_instruction();
                    }
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    fn dispatch_indx(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch pg0 base address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[1] = bus.data(),

            // T2 (Dummy read)
            5 => bus.start_read(self.registers.internal.scratch[1] as u16),
            6 => (),

            // T3 (Fetch low byte of effective address)
            7 => {
                self.registers.internal.scratch[1] =
                    self.registers.internal.scratch[1].wrapping_add(self.registers.x);
                bus.start_read(self.registers.internal.scratch[1] as u16);
            }
            8 => self.registers.internal.scratch[0] = bus.data(),

            // T4 (Fetch high byte of effective address)
            9 => {
                let addr = self.registers.internal.scratch[1].wrapping_add(1);
                bus.start_read(addr as u16);
            }
            10 => self.registers.internal.scratch[1] = bus.data(),

            11.. => {
                let eff_addr = u16::from_le_bytes(self.registers.internal.scratch);

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T5 (Fetch data at effective address + execute)
                        11 => bus.start_read(eff_addr),
                        12 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T5 (Execute + write data to effective address)
                        11 => {
                            let data = exec(self);
                            bus.start_write(eff_addr, data);
                        }
                        12 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    // Note: This is only used by illegal opcodes
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T5 (Fetch data at effective address)
                        11 => bus.start_read(eff_addr),
                        12 => self.registers.internal.scratch2[0] = bus.data(),

                        // T6 (Dummy write back unmodified data)
                        13 => bus.start_write(eff_addr, self.registers.internal.scratch2[0]),
                        14 => (),

                        // T7 (Execute + write back modified data)
                        15 => {
                            let data = exec(self, self.registers.internal.scratch2[0]);
                            bus.start_write(eff_addr, data);
                        }
                        16 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    fn dispatch_indy(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch pg0 indirect address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[1] = bus.data(),

            // T2 (Fetch low byte of base address)
            5 => bus.start_read(self.registers.internal.scratch[1] as u16),
            6 => self.registers.internal.scratch[0] = bus.data(),

            // T3 (Fetch high byte of base address)
            7 => {
                let addr = self.registers.internal.scratch[1].wrapping_add(1);
                bus.start_read(addr as u16);
            }
            8 => self.registers.internal.scratch[1] = bus.data(),

            // T4 (Read from offset base address)
            9 => {
                let addr = u16::from_le_bytes([
                    self.registers.internal.scratch[0].wrapping_add(self.registers.y),
                    self.registers.internal.scratch[1],
                ]);
                bus.start_read(addr);
            }
            10 => {
                // Only `Internal` instructions can exit early here
                // Otherwise this is just a dummy read and we need to continue regardless
                if let Instruction::Read(exec) = opcode.instr {
                    let addr = u16::from_le_bytes(self.registers.internal.scratch);
                    let eff_addr = addr.wrapping_add(self.registers.y as u16);

                    // No page was crossed, so end here
                    if (eff_addr & 0xFF00) == (addr & 0xFF00) {
                        exec(self, bus.data());
                        self.end_instruction();
                    }
                }
            }

            11.. => {
                let addr = u16::from_le_bytes(self.registers.internal.scratch);
                let eff_addr = addr.wrapping_add(self.registers.y as u16);

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T5 (Fetch data at effective address + execute)
                        11 => bus.start_read(eff_addr),
                        12 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T5 (Execute + write data to effective address)
                        11 => {
                            let data = exec(self);
                            bus.start_write(eff_addr, data);
                        }
                        12 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Shr(exec) => match self.hcycle {
                        // T5 (Execute + write data to (unstable) effective address)
                        11 => {
                            let data = exec(self);
                            let (target, data) = self.shr(addr, eff_addr, data);
                            bus.start_write(target, data);
                        }
                        12 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    // Note: This is only used by illegal opcodes
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T5 (Fetch data at effective address)
                        11 => bus.start_read(eff_addr),
                        12 => self.registers.internal.scratch2[0] = bus.data(),

                        // T6 (Dummy write back unmodified data)
                        13 => bus.start_write(eff_addr, self.registers.internal.scratch2[0]),
                        14 => (),

                        // T7 (Execute + write back modified data)
                        15 => {
                            let data = exec(self, self.registers.internal.scratch2[0]);
                            bus.start_write(eff_addr, data);
                        }
                        16 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }

            _ => unreachable!(),
        }
    }

    fn dispatch_rel0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch branch offset + execute)
            3 => self.fetch_pc(bus),
            4 => {
                self.registers.internal.scratch[0] = bus.data();
                match opcode.instr {
                    Instruction::Branch(exec) => {
                        // If the branch isn't taken, we end early
                        if !exec(self) {
                            self.end_instruction();
                        }
                    }

                    // If we got here and aren't a branch instruction that's a problem
                    // (only branch instructions should use REL0 mode)
                    _ => unreachable!(),
                }
            }

            // T2 (Dummy read at PC + branch (if no page cross))
            5 => bus.start_read(self.registers.pc),
            6 => {
                let eff_addr = (self.registers.pc as i32
                    + (self.registers.internal.scratch[0] as i8) as i32)
                    as u16;
                // Store eff addr for next cycle so don't need to recalculate it
                self.registers.internal.scratch = eff_addr.to_le_bytes();

                // If no page was crossed, we can end early and branch
                if (eff_addr & 0xFF00) == (self.registers.pc & 0xFF00) {
                    self.registers.pc = eff_addr;
                    self.end_instruction();
                }
            }

            // T3 (Dummy read at PC + branch (if page cross))
            7 => {
                // We have to dummy read from the unfixed offset address
                let base_addr = u16::from_le_bytes([
                    self.registers.internal.scratch[0],
                    (self.registers.pc >> 8) as u8,
                ]);
                bus.start_read(base_addr);
            }
            8 => {
                // But actually jump to the fixed effective address
                self.registers.pc = u16::from_le_bytes(self.registers.internal.scratch);
                self.end_instruction();
            }

            _ => unreachable!(),
        }
    }

    fn dispatch_zpg0(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch zero page address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            5.. => {
                let addr = self.registers.internal.scratch[0] as u16;

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T2 (Fetch data + execute)
                        5 => bus.start_read(addr),
                        6 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T2 (Execute + write data)
                        5 => {
                            let data = exec(self);
                            bus.start_write(addr, data);
                        }
                        6 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T2 (Fetch data)
                        5 => bus.start_read(addr),
                        6 => self.registers.internal.scratch[1] = bus.data(),

                        // T3 (Dummy write back unmodified data)
                        7 => bus.start_write(addr, self.registers.internal.scratch[1]),
                        8 => (),

                        // T4 (Execute + write back modified data)
                        9 => {
                            let data = exec(self, self.registers.internal.scratch[1]);
                            bus.start_write(addr, data);
                        }
                        10 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    fn dispatch_zpg_offset(&mut self, bus: &mut dyn Bus, offset: u8) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match self.hcycle {
            // T1 (Fetch zero page address)
            3 => self.fetch_pc(bus),
            4 => self.registers.internal.scratch[0] = bus.data(),

            // T2 (Dummy read)
            5 => bus.start_read(self.registers.internal.scratch[0] as u16),
            6 => (),

            7.. => {
                let eff_addr = self.registers.internal.scratch[0].wrapping_add(offset) as u16;

                match opcode.instr {
                    Instruction::Read(exec) => match self.hcycle {
                        // T3 (Fetch data at effective address + execute)
                        7 => bus.start_read(eff_addr),
                        8 => {
                            exec(self, bus.data());
                            self.end_instruction();
                        }
                        _ => unreachable!(),
                    },
                    Instruction::Write(exec) => match self.hcycle {
                        // T3 (Execute + write data to effective address)
                        7 => {
                            let data = exec(self);
                            bus.start_write(eff_addr, data);
                        }
                        8 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    Instruction::Rmw(exec) => match self.hcycle {
                        // T3 (Fetch data at effective address)
                        7 => bus.start_read(eff_addr),
                        8 => self.registers.internal.scratch[1] = bus.data(),

                        // T4 (Dummy write back unmodified data)
                        9 => bus.start_write(eff_addr, self.registers.internal.scratch[1]),
                        10 => (),

                        // T5 (Execute + write back modified data)
                        11 => {
                            let data = exec(self, self.registers.internal.scratch[1]);
                            bus.start_write(eff_addr, data);
                        }
                        12 => self.end_instruction(),
                        _ => unreachable!(),
                    },
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn dispatch(&mut self, bus: &mut dyn Bus) {
        let opcode = self.registers.internal.ir.expect("Infallible").opcode;

        match opcode.mode {
            AddrMode::Acm0 => self.dispatch_acm0(bus),
            AddrMode::Abs0 => self.dispatch_abs0(bus),
            AddrMode::AbsX => self.dispatch_abs_offset(bus, self.registers.x),
            AddrMode::AbsY => self.dispatch_abs_offset(bus, self.registers.y),
            AddrMode::Imm0 => self.dispatch_imm0(bus),
            // JSR starts with the IMP0 dispatch path, but then needs its own special dispatch
            AddrMode::Imp0 | AddrMode::Jsr => self.dispatch_imp0(bus),
            AddrMode::Ind0 => self.dispatch_ind0(bus),
            AddrMode::IndX => self.dispatch_indx(bus),
            AddrMode::IndY => self.dispatch_indy(bus),
            AddrMode::Rel0 => self.dispatch_rel0(bus),
            AddrMode::Zpg0 => self.dispatch_zpg0(bus),
            AddrMode::ZpgX => self.dispatch_zpg_offset(bus, self.registers.x),
            AddrMode::ZpgY => self.dispatch_zpg_offset(bus, self.registers.y),
        }
    }
}
