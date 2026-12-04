; Sieve of Eratosthenes: counts primes below 1,000,000. Needs 2 MB of RAM.
bits 64
org 0x1000
LIMIT equ 1000000
SIEVE equ 0x100000
start:
    ; clear the sieve (1 = composite)
    mov rdi, SIEVE
    mov rcx, LIMIT
.clr:
    mov byte [rdi], 0
    inc rdi
    dec rcx
    jnz .clr
    mov rbx, 2
.outer:
    mov rax, rbx
    imul rax, rbx
    cmp rax, LIMIT
    jae .count
    cmp byte [SIEVE + rbx], 0
    jne .next
.mark:
    mov byte [SIEVE + rax], 1
    add rax, rbx
    cmp rax, LIMIT
    jb .mark
.next:
    inc rbx
    jmp .outer
.count:
    xor eax, eax            ; prime count
    mov rbx, 2
.c: cmp byte [SIEVE + rbx], 0
    jne .skip
    inc rax
.skip:
    inc rbx
    cmp rbx, LIMIT
    jb .c
    mov r15, rax
    lea rsi, [rel msg]
    call print_str
    call print_u64
    call newline
    hlt
msg db "Primes below 1,000,000: ", 0
%include "lib.inc"
