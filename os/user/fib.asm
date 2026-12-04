; Fibonacci numbers 0..90 printed through the write syscall.
bits 64
org 0x40000000
%include "usys.inc"
    xor r12d, r12d
    xor r13d, r13d
    mov r14d, 1
.loop:
    mov rax, r13
    call putu
    lea rsi, [rel sep]
    call puts
    lea rax, [r13 + r14]
    mov r13, r14
    mov r14, rax
    inc r12
    cmp r12, 90
    jbe .loop
    call newline
    exit 0
sep db " ", 0
%include "ulib.inc"
