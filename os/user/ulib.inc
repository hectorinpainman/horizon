; HORIZON user-mode helpers (include at the end)

; print zero-terminated string at rsi
puts:
    push rdi
    push rsi
    push rcx
    push r11
    mov rdi, rsi
    xor ecx, ecx
.len:
    cmp byte [rdi + rcx], 0
    je .go
    inc rcx
    jmp .len
.go:
    mov rsi, rcx
    mov eax, SYS_WRITE
    syscall
    pop r11
    pop rcx
    pop rsi
    pop rdi
    ret

; print rax as unsigned decimal
putu:
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    sub rsp, 32
    lea rsi, [rsp + 31]
    mov byte [rsi], 0
    mov rbx, 10
.d:
    xor edx, edx
    div rbx
    add dl, '0'
    dec rsi
    mov [rsi], dl
    test rax, rax
    jnz .d
    call puts
    add rsp, 32
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    ret

newline:
    push rsi
    lea rsi, [rel .nl]
    call puts
    pop rsi
    ret
.nl db 10, 0
