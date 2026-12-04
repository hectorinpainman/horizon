; Hot loop in user mode with paging on: 50 million iterations.
bits 64
org 0x40000000
%include "usys.inc"
    mov eax, SYS_TICKS
    syscall
    mov r15, rax
    mov rcx, 50000000
    xor eax, eax
    mov rdx, 0x9E3779B97F4A7C15
.loop:
    add rax, rdx
    rol rax, 13
    xor rax, rcx
    dec rcx
    jnz .loop
    mov rbx, rax
    lea rsi, [rel msg]
    call puts
    mov rax, rbx
    call putu
    call newline
    exit 0
msg db "Checksum: ", 0
%include "ulib.inc"
