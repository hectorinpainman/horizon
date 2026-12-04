; Hot-loop benchmark: 50 million iterations of integer work.
bits 64
org 0x1000
start:
    mov rcx, 50000000
    xor eax, eax
    mov rdx, 0x9E3779B97F4A7C15
.loop:
    add rax, rdx
    rol rax, 13
    xor rax, rcx
    dec rcx
    jnz .loop
    mov r15, rax
    lea rsi, [rel msg]
    call print_str
    call print_u64
    call newline
    hlt
msg db "Checksum: ", 0
%include "lib.inc"
