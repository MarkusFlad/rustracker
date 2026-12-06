; Runtime of the UEFI build (uefi/build.sh), in the Microsoft x64 calling convention that
; UEFI uses (arguments in rcx, rdx, r8, r9; result in rax or xmm0; rdi and rsi are saved
; by the callee): the memory functions the compiler calls, port I/O, memory accesses the
; compiler must not optimise away (device registers) and the time stamp counter.
; The Linux test harness (uefi/harness.c) provides the same functions in C.
bits 64
default rel
section .text

global memcpy, memmove, memset, memcmp, bcmp
global inb, outb, inl, outl
global peek8, peek16, peek32, poke8, poke16, poke32
global rt_tsc, __chkstk

memcpy:                         ; (dst, src, n) -> dst
    mov rax, rcx
    mov r9, rdi
    mov r10, rsi
    mov rdi, rcx
    mov rsi, rdx
    mov rcx, r8
    rep movsb
    mov rdi, r9
    mov rsi, r10
    ret

memmove:                        ; (dst, src, n) -> dst, regions may overlap
    mov rax, rcx
    mov r9, rdi
    mov r10, rsi
    mov rdi, rcx
    mov rsi, rdx
    mov rcx, r8
    cmp rdi, rsi
    jbe .forward
    lea rsi, [rsi + rcx - 1]
    lea rdi, [rdi + rcx - 1]
    std
    rep movsb
    cld
    jmp .done
.forward:
    rep movsb
.done:
    mov rdi, r9
    mov rsi, r10
    ret

memset:                         ; (dst, byte, n) -> dst
    mov r9, rdi
    mov r10, rcx
    mov rdi, rcx
    mov eax, edx
    mov rcx, r8
    rep stosb
    mov rax, r10
    mov rdi, r9
    ret

memcmp:                         ; (a, b, n) -> difference of the first unequal bytes
bcmp:
    xor eax, eax
    test r8, r8
    jz .equal
.next:
    movzx eax, byte [rcx]
    movzx r9d, byte [rdx]
    sub eax, r9d
    jnz .out
    inc rcx
    inc rdx
    dec r8
    jnz .next
.equal:
    xor eax, eax
.out:
    ret

inb:                            ; (port) -> byte
    mov edx, ecx
    in al, dx
    movzx eax, al
    ret

outb:                           ; (port, byte)
    mov eax, edx
    mov edx, ecx
    out dx, al
    ret

inl:                            ; (port) -> dword
    mov edx, ecx
    in eax, dx
    ret

outl:                           ; (port, dword)
    mov eax, edx
    mov edx, ecx
    out dx, eax
    ret

peek8:                          ; (address) -> byte
    movzx eax, byte [rcx]
    ret

peek16:
    movzx eax, word [rcx]
    ret

peek32:
    mov eax, [rcx]
    ret

poke8:                          ; (address, value)
    mov [rcx], dl
    ret

poke16:
    mov [rcx], dx
    ret

poke32:
    mov [rcx], edx
    ret

rt_tsc:                         ; () -> clock cycles since reset, as a double
    rdtsc
    shl rdx, 32
    or rax, rdx
    cvtsi2sd xmm0, rax
    ret

; called before functions with more than 4 KB of stack frame, which then move rsp
; themselves: the firmware's stack has no guard pages to touch on the way
__chkstk:
    ret

section .data
global _fltused
_fltused: dd 0x9875             ; the compiler marks floating point use with this symbol

; one absolute address, so that the image gets a .reloc section (some firmware wants one)
reloc_anchor: dq _fltused
