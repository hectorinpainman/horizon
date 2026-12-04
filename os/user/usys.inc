; HORIZON user-mode definitions (include at the top)
SYS_EXIT  equ 0
SYS_WRITE equ 1
SYS_TICKS equ 2
SYS_KEY   equ 3
SYS_CLOCK equ 4
SYS_SLEEP equ 5
FB        equ 0x40100000
FB_W      equ 320
FB_H      equ 200

%macro exit 1
    mov edi, %1
    xor eax, eax
    syscall
%endmacro

