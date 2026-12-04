; Prints Fibonacci numbers 0..90 (the largest that fit in 64 bits is fib(93)).
bits 64
org 0x1000
start:
    xor r12d, r12d          ; n
    xor r13d, r13d          ; fib(n)
    mov r14d, 1             ; fib(n+1)
.loop:
    lea rsi, [rel txt1]
    call print_str
    mov rax, r12
    call print_u64
    lea rsi, [rel txt2]
    call print_str
    mov rax, r13
    call print_u64
    call newline
    lea rax, [r13 + r14]
    mov r13, r14
    mov r14, rax
    inc r12
    cmp r12, 90
    jbe .loop
    hlt
txt1 db "fib(", 0
txt2 db ") = ", 0
%include "lib.inc"
