; HORIZON test kernel (Milestone 3)
;
; Boots on the HORIZON machine (64-bit mode, CPL 0, paging off), then:
;   * builds 4-level page tables: kernel identity map (supervisor only) and
;     a 2 MB user area at 0x40000000 (program + stack, then framebuffer)
;   * installs a GDT, TSS, IDT (exceptions, timer, keyboard, int 0x80)
;   * enables syscall/sysret and a timer interrupt
;   * runs every program on the disk in ring 3, one after another,
;     killing any that faults, then powers off.
;
; Syscalls (rax = number): 0 exit(code)  1 write(buf, len)  2 ticks()
;                          3 getkey()    4 clock_us()        5 sleep(ticks)
;                          6 gpu_submit(cmds, len) -> GPU error code
;                          7 net_send(frame, len)  8 net_recv(buf, max) -> length
bits 64
org 0x100000

KSTACK  equ 0x180000            ; kernel main stack (top)
ISTACK  equ 0x1F0000            ; interrupt / syscall stack (TSS.rsp0)
IDT     equ 0x1D0000
DIRBUF  equ 0x1E0000
PML4    equ 0x200000
PDPT    equ 0x201000
PD_K    equ 0x202000
PD_U    equ 0x203000
PT_U    equ 0x204000
USER_VA equ 0x40000000
USER_PA equ 0x400000
USER_SZ equ 0x100000            ; 1 MB program + data + stack
FB_VA   equ 0x40100000
FB_PA   equ 0x800000
FB_W    equ 320
FB_H    equ 200
TICK    equ 20000               ; timer period in instructions

start:
    mov rsp, KSTACK
    mov [ram_size], rdi
    lea rsi, [rel s_banner]
    call kputs

    ; ---- page tables
    mov rdi, PML4
    mov rcx, 5 * 4096 / 8
    xor eax, eax
    rep stosq
    mov qword [PML4], PDPT | 7
    mov qword [PDPT], PD_K | 3              ; kernel: supervisor only
    mov qword [PDPT + 8], PD_U | 7          ; user area at 1 GB
    mov rdi, PD_K
    mov rax, 0x83                           ; 2 MB pages, present, writable
    mov ecx, 512
.pdk:
    mov [rdi], rax
    add rax, 0x200000
    add rdi, 8
    dec ecx
    jnz .pdk
    mov qword [PD_U], PT_U | 7
    mov rdi, PT_U
    mov rax, USER_PA | 7
    mov ecx, 256
.ptu:
    mov [rdi], rax
    add rax, 4096
    add rdi, 8
    dec ecx
    jnz .ptu
    mov rax, FB_PA | 7
    mov ecx, 256
.ptf:
    mov [rdi], rax
    add rax, 4096
    add rdi, 8
    dec ecx
    jnz .ptf

    mov rax, PML4
    mov cr3, rax
    mov ecx, 0xC0000080                     ; EFER: SCE | LME | NXE
    rdmsr
    or eax, (1 << 0) | (1 << 8) | (1 << 11)
    wrmsr
    mov rax, cr0
    mov rbx, (1 << 31) | (1 << 16)          ; PG | WP
    or rax, rbx
    mov cr0, rax
    lea rsi, [rel s_paging]
    call kputs

    ; ---- GDT + TSS
    lea rax, [rel tss]
    mov qword [rel tss + 4], ISTACK         ; rsp0
    mov rbx, 103                            ; limit
    mov rcx, rax
    and rcx, 0xffffff
    shl rcx, 16
    or rbx, rcx
    mov rcx, 0x89
    shl rcx, 40
    or rbx, rcx
    mov rcx, rax
    shr rcx, 24
    and rcx, 0xff
    shl rcx, 56
    or rbx, rcx
    mov [rel tss_desc], rbx
    shr rax, 32
    mov [rel tss_desc + 8], rax
    lgdt [rel gdtr]
    mov ax, 0x28
    ltr ax

    ; ---- IDT
    mov rdi, IDT
    mov rcx, 4096 / 8
    xor eax, eax
    rep stosq
    xor ebx, ebx
.idt:
    mov rsi, rbx
    shl rsi, 4
    lea rax, [rel exc_base]
    add rsi, rax
    mov edi, ebx
    mov dl, 0x8E
    call set_gate
    inc ebx
    cmp ebx, 32
    jb .idt
    mov edi, 0x20
    lea rsi, [rel irq_timer]
    mov dl, 0x8E
    call set_gate
    mov edi, 0x21
    lea rsi, [rel irq_key]
    mov dl, 0x8E
    call set_gate
    mov edi, 0x80
    lea rsi, [rel int80]
    mov dl, 0xEE                            ; DPL 3: user may call it
    call set_gate
    lidt [rel idtr]

    ; ---- syscall
    mov ecx, 0xC0000081                     ; STAR
    xor eax, eax
    mov edx, 0x00100008                     ; sysret base 0x10, syscall CS 0x08
    wrmsr
    mov ecx, 0xC0000082                     ; LSTAR
    lea rax, [rel syscall_entry]
    mov rdx, rax
    shr rdx, 32
    wrmsr
    mov ecx, 0xC0000084                     ; SFMASK: IF, DF
    mov eax, 0x600
    xor edx, edx
    wrmsr
    lea rsi, [rel s_tables]
    call kputs

    ; ---- devices
    mov eax, TICK
    out 0x40, eax
    mov dx, 0x300
    mov eax, FB_PA
    out dx, eax
    inc dx
    mov eax, FB_W
    out dx, eax
    inc dx
    mov eax, FB_H
    out dx, eax
    inc dx
    mov eax, 1
    out dx, eax
    sti

    ; ---- run every program on the disk
    xor eax, eax
    mov ecx, 1
    mov rdi, DIRBUF
    call disk_read
    cmp dword [DIRBUF], 'HZDI'
    jne .nodisk
    mov r12d, [DIRBUF + 8]                  ; entry count
    xor r13d, r13d                          ; index
.next:
    cmp r13d, r12d
    jae .done
    mov rbx, r13
    shl rbx, 5
    add rbx, DIRBUF + 16
    lea rsi, [rel s_kernel_name]
    mov rdi, rbx
    call strequ
    test eax, eax
    jnz .skip
    call run_program
    inc qword [programs_run]
.skip:
    inc r13d
    jmp .next
.done:
    lea rsi, [rel s_done1]
    call kputs
    mov rax, [programs_run]
    call kputdec
    lea rsi, [rel s_done2]
    call kputs
    mov rax, [ticks]
    call kputdec
    lea rsi, [rel s_done3]
    call kputs
    out 0xF4, al
    cli
    hlt
.nodisk:
    lea rsi, [rel s_nodisk]
    call kputs
    out 0xF4, al
    cli
    hlt

; rbx = directory entry. Loads the program into the user area and runs it.
run_program:
    push rbx
    push r12
    push r13
    lea rsi, [rel s_run]
    call kputs
    mov rsi, rbx
    call kputs
    lea rsi, [rel s_run2]
    call kputs
    ; clear the user area, then load the file there
    mov rdi, USER_PA
    mov rcx, USER_SZ / 8
    xor eax, eax
    rep stosq
    mov eax, [rbx + 24]                     ; first sector
    mov ecx, [rbx + 28]                     ; size in bytes
    add ecx, 511
    shr ecx, 9
    mov rdi, USER_PA
    call disk_read
    mov rax, [ticks]
    mov [start_ticks], rax
    call enter_user                         ; returns with rax = exit code
    mov r12, rax
    lea rsi, [rel s_exit]
    call kputs
    mov rax, r12
    call kputdec
    lea rsi, [rel s_ticks]
    call kputs
    mov rax, [ticks]
    sub rax, [start_ticks]
    call kputdec
    lea rsi, [rel s_close]
    call kputs
    sti
    pop r13
    pop r12
    pop rbx
    ret

; Enter ring 3 at USER_VA. "Returns" when the program exits or is killed.
enter_user:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov [kret_rsp], rsp
    push 0x1B                               ; ss (user data | 3)
    mov rax, USER_VA + USER_SZ - 16
    push rax                                ; rsp
    push 0x202                              ; rflags: IF
    push 0x23                               ; cs (user code | 3)
    mov rax, USER_VA
    push rax                                ; rip
    iretq
user_exit:                                  ; rax = exit code, any kernel stack
    mov rsp, [kret_rsp]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

; ---- syscalls -------------------------------------------------------------
syscall_entry:
    mov [user_rsp], rsp
    mov rsp, ISTACK
    push rcx
    push r11
    cmp rax, 0
    je .exit
    cmp rax, 1
    je .write
    cmp rax, 2
    je .ticks
    cmp rax, 3
    je .getkey
    cmp rax, 4
    je .clock
    cmp rax, 5
    je .sleep
    cmp rax, 6
    je .gpu
    cmp rax, 7
    je .nsend
    cmp rax, 8
    je .nrecv
    mov rax, -1
    jmp .ret
.exit:
    mov rax, rdi
    jmp user_exit
.write:                                     ; only from the user area
    mov rax, -1
    mov rcx, USER_VA
    cmp rdi, rcx
    jb .ret
    lea rdx, [rdi + rsi]
    mov rcx, USER_VA + 0x200000
    cmp rdx, rcx
    ja .ret
    cmp rdx, rdi
    jb .ret
    mov rcx, rsi
.w:
    test rcx, rcx
    jz .wd
    mov al, [rdi]
    out 0xE9, al
    inc rdi
    dec rcx
    jmp .w
.wd:
    mov rax, rsi
    jmp .ret
.ticks:
    mov rax, [ticks]
    jmp .ret
.getkey:
    xor eax, eax
    in al, 0x64
    test al, 1
    jz .ret
    in al, 0x60
    jmp .ret
.clock:
    in eax, 0x49
    mov rdx, rax
    shl rdx, 32
    in eax, 0x48
    or rax, rdx
    jmp .ret
.sleep:
    mov rdx, [ticks]
    add rdx, rdi
.sl:
    sti
    hlt
    cli
    cmp [ticks], rdx
    jb .sl
    xor eax, eax
.gpu:                                       ; devices use the current page tables,
    call user_range                         ; so user pointers can be passed on
    jc .ret
    mov dx, 0x404
    mov rax, rdi
    shr rax, 32
    out dx, eax
    mov dx, 0x400
    mov eax, edi
    out dx, eax
    mov dx, 0x401
    mov eax, esi
    out dx, eax
    mov dx, 0x402
    in eax, dx
    jmp .ret
.nsend:
    call user_range
    jc .ret
    mov dx, 0x504
    mov rax, rdi
    shr rax, 32
    out dx, eax
    mov dx, 0x500
    mov eax, edi
    out dx, eax
    mov dx, 0x501
    mov eax, esi
    out dx, eax
    xor eax, eax
    jmp .ret
.nrecv:
    call user_range
    jc .ret
    mov dx, 0x502
    in eax, dx
    test eax, eax
    jz .ret                                 ; nothing waiting
    cmp rax, rsi
    ja .toolong
    push rax
    mov dx, 0x507
    mov rax, rdi
    shr rax, 32
    out dx, eax
    mov dx, 0x503
    mov eax, edi
    out dx, eax
    pop rax
    jmp .ret
.toolong:
    mov rax, -1
.ret:
    pop r11
    pop rcx
    mov rsp, [user_rsp]
    o64 sysret

; Is [rdi, rdi + rsi) inside the user area? CF set (and rax = -1) if not.
user_range:
    mov rax, USER_VA
    cmp rdi, rax
    jb .bad
    lea rax, [rdi + rsi]
    cmp rax, rdi
    jb .bad
    mov rdx, USER_VA + 0x200000
    cmp rax, rdx
    ja .bad
    clc
    ret
.bad:
    mov rax, -1
    stc
    ret

; ---- interrupts -----------------------------------------------------------
irq_timer:
    inc qword [ticks]
    iretq

irq_key:
    iretq                                   ; keys stay queued for getkey

int80:
    push rsi
    lea rsi, [rel s_int80]
    call kputs
    pop rsi
    mov eax, 0x80
    iretq

; Exception stubs, 16 bytes apart: push a dummy error code where the CPU
; does not push one, then the vector number.
align 16
exc_base:
%assign v 0
%rep 32
    align 16
%if v == 8 || (v >= 10 && v <= 14) || v == 17
    nop
    nop
%else
    push 0
%endif
    push v
    jmp exc_common
%assign v v+1
%endrep

exc_common:                                 ; [rsp] vector, [rsp+8] code, then rip, cs, ...
    mov rbx, [rsp + 24]
    test bl, 3
    jz .kernel
    lea rsi, [rel s_kill1]
    call kputs
    mov rax, [rsp]
    call kputdec
    lea rsi, [rel s_kill2]
    call kputs
    mov rax, [rsp + 16]
    call kputhex
    lea rsi, [rel s_kill3]
    call kputs
    mov rax, [rsp + 8]
    call kputhex
    cmp qword [rsp], 14
    jne .nopf
    lea rsi, [rel s_kill4]
    call kputs
    mov rax, cr2
    call kputhex
.nopf:
    lea rsi, [rel s_close]
    call kputs
    mov rax, -1
    jmp user_exit
.kernel:
    lea rsi, [rel s_panic]
    call kputs
    mov rax, [rsp]
    call kputdec
    lea rsi, [rel s_kill2]
    call kputs
    mov rax, [rsp + 16]
    call kputhex
    lea rsi, [rel s_nl]
    call kputs
    out 0xF4, al
    cli
    hlt

; ---- helpers --------------------------------------------------------------
; edi = vector, rsi = handler, dl = type/attributes
set_gate:
    push rax
    mov eax, edi
    shl rax, 4
    add rax, IDT
    mov [rax], si
    mov word [rax + 2], 0x08
    mov byte [rax + 4], 0
    mov [rax + 5], dl
    mov rcx, rsi
    shr rcx, 16
    mov [rax + 6], cx
    shr rcx, 16
    mov [rax + 8], ecx
    mov dword [rax + 12], 0
    pop rax
    ret

; eax = first sector, ecx = count, rdi = physical buffer
disk_read:
    push rdx
    mov dx, 0x1F0
    out dx, eax
    mov dx, 0x1F1
    mov eax, edi
    out dx, eax
    mov dx, 0x1F5
    mov rax, rdi
    shr rax, 32
    out dx, eax
    mov dx, 0x1F2
    mov eax, ecx
    out dx, eax
    mov dx, 0x1F3
    mov eax, 1
    out dx, eax
    in eax, dx
    pop rdx
    ret

; rsi, rdi: zero-terminated strings. eax = 1 if equal.
strequ:
    push rsi
    push rdi
.l:
    mov al, [rsi]
    cmp al, [rdi]
    jne .ne
    test al, al
    jz .eq
    inc rsi
    inc rdi
    jmp .l
.eq:
    mov eax, 1
    jmp .r
.ne:
    xor eax, eax
.r:
    pop rdi
    pop rsi
    ret

kputs:
    push rax
.l:
    mov al, [rsi]
    test al, al
    jz .d
    out 0xE9, al
    inc rsi
    jmp .l
.d:
    pop rax
    ret

kputdec:                                    ; rax, signed
    push rax
    push rbx
    push rcx
    push rdx
    test rax, rax
    jns .pos
    push rax
    mov al, '-'
    out 0xE9, al
    pop rax
    neg rax
.pos:
    mov rbx, 10
    xor ecx, ecx
.div:
    xor edx, edx
    div rbx
    push rdx
    inc ecx
    test rax, rax
    jnz .div
.out:
    pop rax
    add al, '0'
    out 0xE9, al
    dec ecx
    jnz .out
    pop rdx
    pop rcx
    pop rbx
    pop rax
    ret

kputhex:                                    ; rax
    push rax
    push rbx
    push rcx
    mov rbx, rax
    mov al, '0'
    out 0xE9, al
    mov al, 'x'
    out 0xE9, al
    mov ecx, 16
.l:
    rol rbx, 4
    mov al, bl
    and al, 15
    add al, '0'
    cmp al, '9'
    jbe .p
    add al, 7 + 32
.p:
    out 0xE9, al
    dec ecx
    jnz .l
    pop rcx
    pop rbx
    pop rax
    ret

; ---- data -----------------------------------------------------------------
; Data lives on its own pages: writes next to code would look like
; self-modifying code and make the JIT throw away its translations.
align 4096
ram_size      dq 0
ticks         dq 0
start_ticks   dq 0
programs_run  dq 0
kret_rsp      dq 0
user_rsp      dq 0

align 16
gdt:
    dq 0
    dq 0x00AF9A000000FFFF                   ; 0x08 kernel code
    dq 0x00CF92000000FFFF                   ; 0x10 kernel data
    dq 0x00CFF2000000FFFF                   ; 0x18 user data
    dq 0x00AFFA000000FFFF                   ; 0x20 user code
tss_desc:
    dq 0, 0                                 ; 0x28 TSS (filled in at boot)
gdt_end:
gdtr:
    dw gdt_end - gdt - 1
    dq gdt
idtr:
    dw 256 * 16 - 1
    dq IDT
align 16
tss:
    times 104 db 0

s_banner      db "HORIZON test kernel", 10, 0
s_paging      db "paging on: kernel identity map, user area at 0x40000000", 10, 0
s_tables      db "GDT, TSS, IDT and syscall ready", 10, 0
s_run         db 10, "== ", 0
s_run2        db " ==", 10, 0
s_exit        db "[exit ", 0
s_ticks       db ", ticks ", 0
s_nl          db 10, 0
s_close       db "]", 10, 0
s_kill1       db "[killed: exception ", 0
s_kill2       db " at rip ", 0
s_kill3       db ", error code ", 0
s_kill4       db ", address ", 0
s_panic       db "KERNEL PANIC: exception ", 0
s_int80       db "(int 0x80 handled in the kernel)", 10, 0
s_done1       db 10, "All ", 0
s_done2       db " programs finished. Timer ticks: ", 0
s_done3       db ". Powering off.", 10, 0
s_nodisk      db "No HORIZON disk found.", 10, 0
s_kernel_name db "kernel", 0
