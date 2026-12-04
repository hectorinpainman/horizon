; Uses int 0x80 (allowed), then tries cli (privileged): the kernel must kill it.
bits 64
org 0x40000000
%include "usys.inc"
    int 0x80
    lea rsi, [rel msg]
    call puts
    cli
    lea rsi, [rel bad]
    call puts
    exit 1
msg db "Back from int 0x80. Trying cli...", 10, 0
bad db "SECURITY FAILURE: cli succeeded", 10, 0
%include "ulib.inc"
