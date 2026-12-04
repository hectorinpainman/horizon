; Spinning textured cube on HorizonGPU, 180 frames.
; All 3D maths is integer: 16.16 fixed point with a sine table.
bits 64
org 0x40000000
%include "usys.inc"
SYS_GPU equ 6
TEX     equ 0x40080000              ; 64x64 RGBA texture, built at run time
FRAMES  equ 180

    lea rsi, [rel msg]
    call puts
    ; ---- checkerboard texture (bytes R, G, B, A)
    mov rdi, TEX
    xor edx, edx
.ty:
    xor ecx, ecx
.tx:
    mov eax, ecx
    xor eax, edx
    and eax, 8
    mov eax, 0xff2a8cff             ; orange
    mov ebx, 0xff5a2a1a             ; dark blue
    cmovz eax, ebx
    mov [rdi], eax
    add rdi, 4
    inc ecx
    cmp ecx, 64
    jb .tx
    inc edx
    cmp edx, 64
    jb .ty
    ; ---- upload buffers and texture
    lea rdi, [rel setup]
    mov esi, setup_end - setup
    mov eax, SYS_GPU
    syscall
    test rax, rax
    jnz .fail

    xor r12d, r12d                  ; frame number
.frame:
    ; theta = 2*frame (spin), phi = frame (tilt)
    lea rbx, [rel sintab]
    lea eax, [r12 * 2]
    and eax, 255
    movsxd r8, dword [rbx + rax * 4]        ; s  = sin theta
    add eax, 64
    and eax, 255
    movsxd r9, dword [rbx + rax * 4]        ; c  = cos theta
    mov eax, r12d
    and eax, 255
    movsxd r10, dword [rbx + rax * 4]       ; sp = sin phi
    add eax, 64
    and eax, 255
    movsxd r11, dword [rbx + rax * 4]       ; cp = cos phi

    ; rotation R = Ry(theta) * Rx(phi):
    ;   [ c   s*sp  s*cp ]
    ;   [ 0   cp    -sp  ]
    ;   [ -s  c*sp  c*cp ]
    ; then move 4 units away and apply the perspective projection.
%macro FMUL 3                                ; %1 = %2 * %3 (16.16)
    mov rax, %2
    imul rax, %3
    sar rax, 16
    mov %1, rax
%endmacro
    FMUL r13, r8, r10                       ; s*sp
    FMUL r14, r8, r11                       ; s*cp
    FMUL r15, r9, r10                       ; c*sp
    FMUL rcx, r9, r11                       ; c*cp
    lea rdi, [rel mvp]
    mov rdx, SX
    FMUL rax, rdx, r9
    mov [rdi + 0], eax
    FMUL rax, rdx, r13
    mov [rdi + 4], eax
    FMUL rax, rdx, r14
    mov [rdi + 8], eax
    mov dword [rdi + 12], 0
    mov dword [rdi + 16], 0
    mov rdx, SY
    FMUL rax, rdx, r11
    mov [rdi + 20], eax
    mov rsi, r10
    neg rsi
    FMUL rax, rdx, rsi
    mov [rdi + 24], eax
    mov dword [rdi + 28], 0
    mov rsi, r8
    neg rsi                                 ; -s
    mov rdx, ZA
    FMUL rax, rdx, rsi
    mov [rdi + 32], eax
    FMUL rax, rdx, r15
    mov [rdi + 36], eax
    FMUL rax, rdx, rcx
    mov [rdi + 40], eax
    mov dword [rdi + 44], ZB
    mov [rdi + 48], esi
    mov [rdi + 52], r15d
    mov [rdi + 56], ecx
    mov dword [rdi + 60], DIST

    lea rdi, [rel frame]
    mov esi, frame_end - frame
    mov eax, SYS_GPU
    syscall
    test rax, rax
    jnz .fail
    mov edi, 1
    mov eax, SYS_SLEEP
    syscall
    inc r12d
    cmp r12d, FRAMES
    jb .frame
    lea rsi, [rel done]
    call puts
    exit 0
.fail:
    lea rsi, [rel failed]
    call puts
    exit 1

; projection constants (16.16): x scale 1.5/1.6, y scale 1.5,
; depth A = far/(far-near), B = -near*far/(far-near), near 0.5, far 10
SX   equ 61440
SY   equ 98304
ZA   equ 68985
DIST equ 4 * 65536
ZB   equ 241448                     ; A*DIST + B

align 4
setup:
    dd 1, 1, vb_end - vb, vb, 0
    dd 1, 2, ib_end - ib, ib, 0
    dd 2, 3, 64, 64, TEX, 0
    dd 0
setup_end:

frame:
    dd 3, 0xff301810                ; clear to dark blue-grey
    dd 4, 1, 2, 36, 3
mvp:
    times 16 dd 0
    dd 5                            ; present
frame_end:

%define ONE 65536
%macro V 6                          ; x y z u v rgba
    dd (%1) * ONE, (%2) * ONE, (%3) * ONE, (%4) * ONE, (%5) * ONE, %6
%endmacro
%macro FACE 13                      ; 4 corners (x y z) and a tint
    V %1, %2, %3, 0, 1, %13
    V %4, %5, %6, 1, 1, %13
    V %7, %8, %9, 1, 0, %13
    V %10, %11, %12, 0, 0, %13
%endmacro
vb:
    FACE -1,-1, 1,   1,-1, 1,   1, 1, 1,  -1, 1, 1,  0xffffffff
    FACE  1,-1,-1,  -1,-1,-1,  -1, 1,-1,   1, 1,-1,  0xffb0b0ff
    FACE  1,-1, 1,   1,-1,-1,   1, 1,-1,   1, 1, 1,  0xffb0ffb0
    FACE -1,-1,-1,  -1,-1, 1,  -1, 1, 1,  -1, 1,-1,  0xffffb0b0
    FACE -1, 1, 1,   1, 1, 1,   1, 1,-1,  -1, 1,-1,  0xffb0ffff
    FACE -1,-1,-1,   1,-1,-1,   1,-1, 1,  -1,-1, 1,  0xffffffb0
vb_end:
ib:
%assign f 0
%rep 6
    dw f*4, f*4+1, f*4+2, f*4, f*4+2, f*4+3
%assign f f+1
%endrep
ib_end:

msg    db "Spinning a textured cube on HorizonGPU...", 10, 0
done   db "Rendered 180 frames.", 10, 0
failed db "GPU error.", 10, 0
align 4
%include "sintab.inc"
%include "ulib.inc"
