; Prints a greeting from ring 3 and exits with code 0.
bits 64
org 0x40000000
%include "usys.inc"
    lea rsi, [rel msg]
    call puts
    exit 0
msg db "Hello from ring 3 on HORIZON!", 10, 0
%include "ulib.inc"
