; Reads kernel memory from user mode: the kernel must kill it (page fault).
bits 64
org 0x40000000
%include "usys.inc"
    lea rsi, [rel msg]
    call puts
    mov rax, [0x100000]         ; kernel code, supervisor-only page
    lea rsi, [rel bad]
    call puts
    exit 1
msg db "Trying to read kernel memory...", 10, 0
bad db "SECURITY FAILURE: read succeeded", 10, 0
%include "ulib.inc"
