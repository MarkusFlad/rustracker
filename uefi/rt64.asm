; Runtime of the UEFI build (uefi/build.sh), in the Microsoft x64 calling convention that
; UEFI uses (arguments in rcx, rdx, r8, r9; result in rax or xmm0; rbx, rdi and rsi are
; saved by the callee): the memory functions the compiler calls, port I/O, memory accesses
; the compiler must not optimise away (device registers), the time stamp counter, CPUID,
; model-specific registers, page tables, the PAT and the MTRR for the framebuffer, and
; copying into it.
; The Linux test harness (uefi/harness.c) provides the same functions in C.
bits 64
default rel
section .text

global memcpy, memmove, memset, memcmp, bcmp
global inb, outb, inl, outl
global peek8, peek16, peek32, poke8, poke16, poke32
global rt_tsc, rt_rdmsr, rt_cpuid, rt_mtrr_write, rt_copy32, __chkstk
global rt_read_cr3, rt_read_cr4, rt_write_pt, rt_flush_tlb, rt_pat_write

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

rt_rdmsr:                       ; (msr) -> 64-bit value of a model-specific register
    rdmsr
    shl rdx, 32
    or rax, rdx
    ret

rt_cpuid:                       ; (leaf, out) -> out[0..4] = eax, ebx, ecx, edx
    push rbx
    mov r8, rdx
    mov eax, ecx
    xor ecx, ecx
    cpuid
    mov [r8], eax
    mov [r8 + 4], ebx
    mov [r8 + 8], ecx
    mov [r8 + 12], edx
    pop rbx
    ret

; (index, base, mask): writes variable MTRR `index` (MSRs 200h + 2 index and 201h + 2 index)
; the way the Intel manual prescribes: interrupts off, caches off (CD) and flushed, MTRRs off,
; write, flush again, MTRRs and caches back on
rt_mtrr_write:
    push rbx
    pushfq
    cli
    mov r9, rcx
    mov r10, rdx
    mov r11, r8
    mov rax, cr0
    mov rbx, rax
    or rax, 0x40000000          ; CD: no new cache lines
    and rax, ~0x20000000        ; NW off
    mov cr0, rax
    wbinvd
    mov rax, cr3                ; flush the TLB
    mov cr3, rax
    mov ecx, 0x2FF              ; IA32_MTRR_DEF_TYPE
    rdmsr
    push rdx
    push rax
    and eax, ~0x800             ; MTRRs off
    wrmsr
    lea ecx, [r9 * 2 + 0x200]   ; IA32_MTRR_PHYSBASEn
    mov rax, r10
    mov rdx, r10
    shr rdx, 32
    wrmsr
    inc ecx                     ; IA32_MTRR_PHYSMASKn
    mov rax, r11
    mov rdx, r11
    shr rdx, 32
    wrmsr
    wbinvd
    mov rax, cr3
    mov cr3, rax
    pop rax
    pop rdx
    mov ecx, 0x2FF              ; MTRRs back on
    wrmsr
    mov cr0, rbx
    popfq
    pop rbx
    ret

rt_read_cr3:                    ; () -> the page table root (and its flags)
    mov rax, cr3
    ret

rt_read_cr4:
    mov rax, cr4
    ret

; (address, value): writes a page table entry, also where the firmware keeps the page tables
; write-protected (CR0.WP off for this one store)
rt_write_pt:
    pushfq
    cli
    mov rax, cr0
    mov r8, rax
    and rax, ~0x10000
    mov cr0, rax
    mov [rcx], rdx
    mov cr0, r8
    popfq
    ret

; forgets all translations, also global ones (CR4.PGE off and on again)
rt_flush_tlb:
    mov rax, cr4
    test eax, 0x80
    jz .reload
    mov rdx, rax
    and rdx, ~0x80
    mov cr4, rdx
    mov cr4, rax
.reload:
    mov rax, cr3
    mov cr3, rax
    ret

; (value): writes the page attribute table (IA32_PAT) with the caches off and flushed, as
; for the MTRRs
rt_pat_write:
    push rbx
    pushfq
    cli
    mov r9, rcx
    mov rax, cr0
    mov rbx, rax
    or rax, 0x40000000
    and rax, ~0x20000000
    mov cr0, rax
    wbinvd
    mov ecx, 0x277
    mov rax, r9
    mov rdx, r9
    shr rdx, 32
    wrmsr
    wbinvd
    mov rax, cr3
    mov cr3, rax
    mov cr0, rbx
    popfq
    pop rbx
    ret

; (dst, src, n): copies n 32-bit pixels into the framebuffer with 8-byte stores. A plain
; copy loop would become memcpy with rep movsb, which writes uncached memory byte by byte.
rt_copy32:
    test r8, r8
    jz .done
    test cl, 4                  ; destination on an 8-byte boundary?
    jz .pairs
    mov eax, [rdx]
    mov [rcx], eax
    add rcx, 4
    add rdx, 4
    dec r8
.pairs:
    mov r9, r8
    shr r9, 1
    jz .last
.pair:
    mov rax, [rdx]
    mov [rcx], rax
    add rcx, 8
    add rdx, 8
    dec r9
    jnz .pair
.last:
    test r8, 1
    jz .done
    mov eax, [rdx]
    mov [rcx], eax
.done:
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
