//! Instruction-level tests with hand-encoded machine code.

use horizon_core::cpu::{CF, OF, SF, ZF};
use horizon_core::{Machine, HALTED};

/// Run `code` (a `hlt` is appended) and return the machine.
fn exec(code: &[u8]) -> Machine {
    let mut m = Machine::new(1 << 16);
    let mut c = code.to_vec();
    c.push(0xf4);
    m.mem.load(0x100, &c).unwrap();
    m.cpu.reset(0x100, 0x8000);
    assert_eq!(m.run(10_000), HALTED, "{:?}", m.last);
    m
}

#[test]
fn mov_imm64_and_32bit_zero_extension() {
    // mov rax, 0x1122334455667788 ; mov eax, 0xffffffff
    let m = exec(&[0x48, 0xb8, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xb8, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(m.cpu.regs[0], 0xffff_ffff);
}

#[test]
fn add_sets_carry_and_zero() {
    // mov al, 0xff ; add al, 1
    let m = exec(&[0xb0, 0xff, 0x04, 0x01]);
    assert_eq!(m.cpu.regs[0] & 0xff, 0);
    assert!(m.cpu.rflags & CF != 0 && m.cpu.rflags & ZF != 0);
}

#[test]
fn signed_overflow() {
    // mov eax, 0x7fffffff ; add eax, 1
    let m = exec(&[0xb8, 0xff, 0xff, 0xff, 0x7f, 0x83, 0xc0, 0x01]);
    assert_eq!(m.cpu.regs[0], 0x8000_0000);
    assert!(m.cpu.rflags & OF != 0 && m.cpu.rflags & SF != 0 && m.cpu.rflags & CF == 0);
}

#[test]
fn sub_borrow() {
    // xor eax,eax ; sub eax, 1
    let m = exec(&[0x31, 0xc0, 0x83, 0xe8, 0x01]);
    assert_eq!(m.cpu.regs[0], 0xffff_ffff);
    assert!(m.cpu.rflags & CF != 0);
}

#[test]
fn high_byte_registers() {
    // mov eax, 0x1234 ; mov ah, 0x56  -> 0x5634
    let m = exec(&[0xb8, 0x34, 0x12, 0, 0, 0xb4, 0x56]);
    assert_eq!(m.cpu.regs[0], 0x5634);
}

#[test]
fn rex_r8_and_push_pop() {
    // mov r8, 42 (49 c7 c0 2a 00 00 00) ; push r8 ; pop rbx
    let m = exec(&[0x49, 0xc7, 0xc0, 0x2a, 0, 0, 0, 0x41, 0x50, 0x5b]);
    assert_eq!(m.cpu.regs[3], 42);
    assert_eq!(m.cpu.regs[4], 0x8000);
}

#[test]
fn loop_with_jcc() {
    // mov ecx, 10 ; xor eax,eax ; L: add eax, ecx ; dec ecx ; jnz L
    let m = exec(&[0xb9, 10, 0, 0, 0, 0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa]);
    assert_eq!(m.cpu.regs[0], 55);
}

#[test]
fn memory_sib_addressing() {
    // mov rbx, 0x2000 ; mov ecx, 3 ; mov dword [rbx+rcx*4+8], 7 ; mov eax, [rbx+20]
    let m = exec(&[
        0x48, 0xc7, 0xc3, 0x00, 0x20, 0, 0, 0xb9, 3, 0, 0, 0, 0xc7, 0x44, 0x8b, 0x08, 7, 0, 0, 0, 0x8b, 0x43, 0x14,
    ]);
    assert_eq!(m.cpu.regs[0], 7);
}

#[test]
fn mul_and_div_64() {
    // mov rax, 1e12 ; mov rbx, 1e9 ; mul rbx ; div rbx
    let mut c = vec![0x48, 0xb8];
    c.extend_from_slice(&1_000_000_000_000u64.to_le_bytes());
    c.extend_from_slice(&[0x48, 0xc7, 0xc3, 0x00, 0xca, 0x9a, 0x3b, 0x48, 0xf7, 0xe3, 0x48, 0xf7, 0xf3]);
    let m = exec(&c);
    assert_eq!(m.cpu.regs[0], 1_000_000_000_000);
    assert_eq!(m.cpu.regs[2], 0);
}

#[test]
fn signed_division() {
    // mov eax, -7 ; cdq ; mov ecx, 2 ; idiv ecx  -> eax=-3, edx=-1
    let m = exec(&[0xb8, 0xf9, 0xff, 0xff, 0xff, 0x99, 0xb9, 2, 0, 0, 0, 0xf7, 0xf9]);
    assert_eq!(m.cpu.regs[0] as u32 as i32, -3);
    assert_eq!(m.cpu.regs[2] as u32 as i32, -1);
}

#[test]
fn shifts_and_rotates() {
    // mov eax, 0x80000001 ; rol eax, 1 -> 3 ; shl eax, 4 -> 0x30 ; sar eax... use mov al,-16 ; sar al,2 -> -4
    let m = exec(&[0xb8, 1, 0, 0, 0x80, 0xd1, 0xc0, 0xc1, 0xe0, 4, 0xb3, 0xf0, 0xc0, 0xfb, 2]);
    assert_eq!(m.cpu.regs[0], 0x30);
    assert_eq!(m.cpu.regs[3] & 0xff, 0xfc);
}

#[test]
fn call_ret_and_rip_relative() {
    // lea rax, [rip+0] ; call +1 ; hlt(skipped target) ... simplified:
    // call f ; jmp end ; f: mov ebx, 5 ; ret ; end:
    let m = exec(&[0xe8, 0x02, 0, 0, 0, 0xeb, 0x06, 0xbb, 5, 0, 0, 0, 0xc3, 0x48, 0x8d, 0x05, 0, 0, 0, 0]);
    assert_eq!(m.cpu.regs[3], 5);
    assert_eq!(m.cpu.regs[0], 0x100 + 20); // rip after the lea
}

#[test]
fn invalid_opcode_is_reported() {
    let mut m = Machine::new(1 << 12);
    m.mem.load(0, &[0x0f, 0x0b]).unwrap(); // ud2
    m.cpu.reset(0, 0x800);
    assert_eq!(m.run(10), horizon_core::INVALID_OPCODE);
    assert_eq!(m.detail(), 0x0f0b);
}
