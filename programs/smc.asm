; Self-modifying code: the hot loop's immediate is patched between runs,
; so a correct JIT must notice and retranslate. Prints 1000, 2000, 3000.
bits 64
org 0x1000
start:
    mov r12d, 3
    mov rbx, patch + 2          ; address of the imm8 in "add eax, 1"
outer:
    xor eax, eax
    mov edx, 1000
patch:
    add eax, 1                  ; 83 c0 01
    dec edx
    jnz patch
    call print_u64
    call newline
    add byte [rbx], 1           ; rewrite the loop: add eax, 2 / 3
    dec r12d
    jnz outer
    hlt
%include "lib.inc"
