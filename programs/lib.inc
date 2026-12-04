; Shared helpers for HORIZON test programs.
; Output goes to the debug console on port 0xE9.

; print zero-terminated string at rsi
print_str:
    push rax
.l: mov al, [rsi]
    test al, al
    jz .d
    out 0xe9, al
    inc rsi
    jmp .l
.d: pop rax
    ret

; print rax as unsigned decimal
print_u64:
    push rax
    push rbx
    push rcx
    push rdx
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
    out 0xe9, al
    dec ecx
    jnz .out
    pop rdx
    pop rcx
    pop rbx
    pop rax
    ret

newline:
    push rax
    mov al, 10
    out 0xe9, al
    pop rax
    ret
