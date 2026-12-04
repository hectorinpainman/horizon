; Animated pattern on the framebuffer (320x200, 32-bit), 120 frames.
bits 64
org 0x40000000
%include "usys.inc"
    lea rsi, [rel msg]
    call puts
    xor r12d, r12d                  ; frame
.frame:
    mov rdi, FB
    xor edx, edx                    ; y
.row:
    xor ecx, ecx                    ; x
.px:
    mov eax, ecx
    xor eax, edx
    add eax, r12d
    mov ebx, eax                    ; blue
    shl eax, 9
    xor eax, ebx                    ; green + blue
    mov ebx, edx
    add ebx, r12d
    shl ebx, 17
    or eax, ebx                     ; red
    or eax, 0xff000000
    mov [rdi], eax
    add rdi, 4
    inc ecx
    cmp ecx, FB_W
    jb .px
    inc edx
    cmp edx, FB_H
    jb .row
    mov edi, 1
    mov eax, SYS_SLEEP              ; one timer tick per frame
    syscall
    inc r12d
    cmp r12d, 120
    jb .frame
    lea rsi, [rel done]
    call puts
    exit 0
msg db "Drawing 120 frames to the framebuffer...", 10, 0
done db "Done.", 10, 0
%include "ulib.inc"
