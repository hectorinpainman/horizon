; Network test from ring 3: builds raw Ethernet/IPv4 frames itself,
; computes every checksum, and checks the replies:
;   1. ping 10.0.2.2 (ICMP echo)
;   2. UDP echo on 10.0.2.2:7
;   3. UDP to 8.8.8.8:53 must be refused (a browser cannot send raw UDP)
; Exit code = number of failed checks.
bits 64
org 0x40000000
%include "usys.inc"
SYS_NSEND equ 7
SYS_NRECV equ 8
RXBUF     equ 0x40090000

    xor r15d, r15d                      ; failures

    ; ---- 1. ping
    lea rsi, [rel s_ping]
    call puts
    lea rdi, [rel icmp_frame + 14]
    call ip_checksum
    lea rsi, [rel icmp_frame + 34]      ; ICMP header + payload
    mov ecx, ICMP_LEN
    xor edx, edx
    call sum16
    call fold
    mov [rel icmp_frame + 36], ax
    lea rdi, [rel icmp_frame]
    mov esi, icmp_end - icmp_frame
    call exchange
    jc .ping_bad
    cmp byte [RXBUF + 23], 1            ; protocol ICMP
    jne .ping_bad
    cmp byte [RXBUF + 34], 0            ; echo reply
    jne .ping_bad
    lea rdi, [RXBUF + 14]
    call check_ip
    jc .ping_bad
    lea rsi, [RXBUF + 34]
    mov ecx, ICMP_LEN
    xor edx, edx
    call sum16
    call fold
    test ax, ax
    jnz .ping_bad
    lea rsi, [rel icmp_frame + 42]
    lea rdi, [RXBUF + 42]
    mov ecx, ICMP_LEN - 8
    call same
    jc .ping_bad
    lea rsi, [rel s_ok]
    call puts
    jmp .udp
.ping_bad:
    call bad

    ; ---- 2. UDP echo
.udp:
    lea rsi, [rel s_udp]
    call puts
    lea rdi, [rel udp_frame]
    call udp_checksums
    lea rdi, [rel udp_frame]
    mov esi, udp_end - udp_frame
    call exchange
    jc .udp_bad
    cmp byte [RXBUF + 23], 17
    jne .udp_bad
    cmp word [RXBUF + 34], 0x0700       ; source port 7 (big endian)
    jne .udp_bad
    lea rdi, [RXBUF + 14]
    call check_ip
    jc .udp_bad
    lea rdi, [RXBUF]
    call udp_verify
    jc .udp_bad
    lea rsi, [rel udp_frame + 42]
    lea rdi, [RXBUF + 42]
    mov ecx, UDP_DATA
    call same
    jc .udp_bad
    lea rsi, [rel s_ok]
    call puts
    jmp .ext
.udp_bad:
    call bad

    ; ---- 3. UDP to the outside world
.ext:
    lea rsi, [rel s_ext]
    call puts
    mov dword [rel udp_frame + 30], 0x08080808   ; destination 8.8.8.8
    mov word [rel udp_frame + 36], 0x3500        ; port 53
    lea rdi, [rel udp_frame]
    call udp_checksums
    lea rdi, [rel udp_frame]
    mov esi, udp_end - udp_frame
    call exchange
    jc .ext_bad
    cmp byte [RXBUF + 23], 1            ; ICMP
    jne .ext_bad
    cmp word [RXBUF + 34], 0x0d03       ; type 3, code 13
    jne .ext_bad
    lea rsi, [rel s_refused]
    call puts
    jmp .end
.ext_bad:
    call bad
.end:
    mov edi, r15d
    xor eax, eax
    syscall

bad:
    inc r15d
    lea rsi, [rel s_bad]
    jmp puts

; Send the frame at rdi (length esi) and wait for one reply in RXBUF.
; CF set if nothing arrives.
exchange:
    mov eax, SYS_NSEND
    syscall
    mov r12d, 1000
.wait:
    mov rdi, RXBUF
    mov esi, 1600
    mov eax, SYS_NRECV
    syscall
    test rax, rax
    jg .got
    dec r12d
    jnz .wait
    stc
    ret
.got:
    clc
    ret

; rsi, rdi: compare ecx bytes. CF set if different.
same:
    mov al, [rsi]
    cmp al, [rdi]
    jne .diff
    inc rsi
    inc rdi
    dec ecx
    jnz same
    clc
    ret
.diff:
    stc
    ret

; edx += big-endian 16-bit words of [rsi, rsi + ecx)
sum16:
    cmp ecx, 2
    jb .odd
    movzx eax, byte [rsi]
    shl eax, 8
    movzx ebx, byte [rsi + 1]
    or eax, ebx
    add edx, eax
    add rsi, 2
    sub ecx, 2
    jmp sum16
.odd:
    test ecx, ecx
    jz .done
    movzx eax, byte [rsi]
    shl eax, 8
    add edx, eax
.done:
    ret

; ax = ones' complement of edx folded to 16 bits, byte-swapped for storing
fold:
    mov eax, edx
    shr eax, 16
    and edx, 0xffff
    add edx, eax
    cmp edx, 0xffff
    ja fold
    not edx
    mov eax, edx
    xchg al, ah
    ret

; Fill in the IPv4 header checksum of the header at rdi.
ip_checksum:
    mov word [rdi + 10], 0
    mov rsi, rdi
    mov ecx, 20
    xor edx, edx
    call sum16
    call fold
    mov [rdi + 10], ax
    ret

; CF set if the IPv4 header at rdi has a bad checksum.
check_ip:
    mov rsi, rdi
    mov ecx, 20
    xor edx, edx
    call sum16
    call fold
    test ax, ax
    jnz .bad
    clc
    ret
.bad:
    stc
    ret

; edx = UDP pseudo-header sum for the frame at rdi
pseudo:
    lea rsi, [rdi + 26]                 ; source + destination address
    mov ecx, 8
    xor edx, edx
    call sum16
    add edx, 17
    movzx eax, byte [rdi + 38]          ; UDP length (big endian)
    shl eax, 8
    movzx ebx, byte [rdi + 39]
    or eax, ebx
    add edx, eax
    ret

; Fill in IP and UDP checksums of the frame at rdi.
udp_checksums:
    push rdi
    add rdi, 14
    call ip_checksum
    pop rdi
    mov word [rdi + 40], 0
    call pseudo
    lea rsi, [rdi + 34]
    movzx ecx, byte [rdi + 39]
    call sum16
    call fold
    mov [rdi + 40], ax
    ret

; CF set if the UDP checksum of the frame at rdi is wrong.
udp_verify:
    call pseudo
    lea rsi, [rdi + 34]
    movzx ecx, byte [rdi + 39]
    call sum16
    call fold
    test ax, ax
    jnz .bad
    clc
    ret
.bad:
    stc
    ret

; ---- frames
%define GW_MAC 0x52, 0x54, 0x00, 0x12, 0x34, 0x02
%define GUEST_MAC 0x52, 0x54, 0x00, 0x12, 0x34, 0x56
ICMP_LEN  equ 8 + 12
UDP_DATA  equ 11

icmp_frame:
    db GW_MAC, GUEST_MAC, 0x08, 0x00
    db 0x45, 0, 0, 20 + ICMP_LEN, 0, 0, 0x40, 0, 64, 1, 0, 0
    db 10, 0, 2, 15, 10, 0, 2, 2
    db 8, 0, 0, 0, 0x12, 0x34, 0, 1
    db "HORIZON PING"
icmp_end:

udp_frame:
    db GW_MAC, GUEST_MAC, 0x08, 0x00
    db 0x45, 0, 0, 28 + UDP_DATA, 0, 0, 0x40, 0, 64, 17, 0, 0
    db 10, 0, 2, 15, 10, 0, 2, 2
    db 0x30, 0x39, 0, 7, 0, 8 + UDP_DATA, 0, 0
    db "HORIZON UDP"
udp_end:

s_ping    db "ping 10.0.2.2 ... ", 0
s_udp     db "UDP echo 10.0.2.2:7 ... ", 0
s_ext     db "UDP to 8.8.8.8:53 ... ", 0
s_ok      db "ok, checksums verified", 10, 0
s_refused db "refused by the router: browsers cannot send raw UDP", 10, 0
s_bad     db "FAILED", 10, 0
%include "ulib.inc"
