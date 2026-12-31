#![no_std]
#![no_main]

mod prot_spans;
mod syscall_arch;

use core::arch::naked_asm;
use core::mem::{size_of, MaybeUninit};
use core::ptr;
use prot_spans::{compute_prot_spans, SegSpan, MAX_OUT_SPANS, MAX_SEG_SPANS};
use syscall_arch::{
    jump_to_entry, syscall1, syscall2, syscall3, syscall4, syscall6, AT_FDCWD, SYS_CLOSE, SYS_EXIT,
    SYS_MMAP, SYS_MPROTECT, SYS_MUNMAP, SYS_OPENAT, SYS_PREAD64, SYS_WRITE,
};

const O_RDONLY: i64 = 0;

const PROT_NONE: i64 = 0x0;
const PROT_READ: i64 = 0x1;
const PROT_WRITE: i64 = 0x2;
const PROT_EXEC: i64 = 0x4;

const MAP_PRIVATE: i64 = 0x02;
const MAP_FIXED: i64 = 0x10;
const MAP_ANONYMOUS: i64 = 0x20;
const MAP_FIXED_NOREPLACE: i64 = 0x10_0000;

const AT_NULL: u64 = 0;
const AT_PHDR: u64 = 3;
const AT_PHENT: u64 = 4;
const AT_PHNUM: u64 = 5;
const AT_PAGESZ: u64 = 6;
const AT_BASE: u64 = 7;
const AT_FLAGS: u64 = 8;
const AT_ENTRY: u64 = 9;
const AT_EXECFN: u64 = 31;

const EI_CLASS: usize = 4;
const ELFCLASS64: u8 = 2;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_PHDR: u32 = 6;
const PF_X: u32 = 0x1;
const PF_W: u32 = 0x2;
const PF_R: u32 = 0x4;

const MAX_PHDRS: usize = 32;
const MAX_AUXV: usize = 64;
const FALLBACK_STACK_SIZE: usize = 8 * 1024 * 1024;
const CARACAL_ANON_MPROTECT_MAGIC: i64 = 0x4341_5241;

#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Ehdr {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Phdr {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Auxv {
    a_type: u64,
    a_val: u64,
}

struct LoadedElf {
    load_bias: u64,
    entry: u64,
    phdr: u64,
    phent: u64,
    phnum: u64,
}

#[inline(always)]
fn is_err(ret: i64) -> bool {
    ret < 0 && ret > -4096
}

#[inline(always)]
fn align_down(v: u64, pg: u64) -> u64 {
    v & !(pg - 1)
}

#[inline(always)]
fn align_up(v: u64, pg: u64) -> u64 {
    (v.wrapping_add(pg - 1)) & !(pg - 1)
}

fn die(msg: &[u8], code: i64) -> ! {
    unsafe {
        let _ = syscall3(SYS_WRITE, 2, msg.as_ptr() as i64, msg.len() as i64);
        let _ = syscall1(SYS_EXIT, code);
    }
    unreachable!()
}

unsafe fn open_ro(path: *const u8) -> i64 {
    syscall4(SYS_OPENAT, AT_FDCWD, path as i64, O_RDONLY, 0)
}

unsafe fn close_fd(fd: i64) {
    if fd >= 0 {
        let _ = syscall1(SYS_CLOSE, fd);
    }
}

unsafe fn pread_full(fd: i64, buf: *mut u8, len: usize, off: u64) -> bool {
    let mut done = 0usize;
    while done < len {
        let n = syscall4(
            SYS_PREAD64,
            fd,
            buf.add(done) as i64,
            (len - done) as i64,
            (off + done as u64) as i64,
        );
        if n <= 0 {
            return false;
        }
        done += n as usize;
    }
    true
}

unsafe fn pread_some(fd: i64, buf: *mut u8, max_len: usize, off: u64) -> usize {
    let n = syscall4(SYS_PREAD64, fd, buf as i64, max_len as i64, off as i64);
    if n > 0 {
        n as usize
    } else {
        0
    }
}

unsafe fn load_elf_image(path: *const u8, page_size: u64) -> Result<LoadedElf, i32> {
    let fd = open_ro(path);
    if fd < 0 {
        return Err(-1);
    }

    let mut head = MaybeUninit::<[u8; 2048]>::uninit();
    let head_ptr = head.as_mut_ptr().cast::<u8>();
    let head_len = pread_some(fd, head_ptr, 2048, 0);
    if head_len < size_of::<Elf64Ehdr>() {
        close_fd(fd);
        return Err(-2);
    }
    let eh = ptr::read_unaligned(head_ptr.cast::<Elf64Ehdr>());

    if eh.e_ident[0] != 0x7f
        || eh.e_ident[1] != b'E'
        || eh.e_ident[2] != b'L'
        || eh.e_ident[3] != b'F'
        || eh.e_ident[EI_CLASS] != ELFCLASS64
        || eh.e_phnum == 0
        || eh.e_phnum as usize > MAX_PHDRS
        || eh.e_phentsize as usize != size_of::<Elf64Phdr>()
    {
        close_fd(fd);
        return Err(-3);
    }

    if eh.e_type != ET_DYN && eh.e_type != ET_EXEC {
        close_fd(fd);
        return Err(-4);
    }

    let mut ph = MaybeUninit::<[Elf64Phdr; MAX_PHDRS]>::uninit();
    let ph_ptr = ph.as_mut_ptr().cast::<Elf64Phdr>();
    let ph_bytes = eh.e_phnum as usize * size_of::<Elf64Phdr>();
    let ph_end = eh.e_phoff.saturating_add(ph_bytes as u64);
    if eh.e_phoff <= head_len as u64 && ph_end <= head_len as u64 {
        let mut b = 0usize;
        let dst = ph_ptr.cast::<u8>();
        let src = head_ptr.add(eh.e_phoff as usize);
        while b < ph_bytes {
            ptr::write_volatile(dst.add(b), ptr::read_volatile(src.add(b)));
            b += 1;
        }
    } else if !pread_full(fd, ph_ptr.cast::<u8>(), ph_bytes, eh.e_phoff) {
        close_fd(fd);
        return Err(-5);
    }

    let mut min_vaddr = u64::MAX;
    let mut max_vaddr = 0u64;
    let mut has_load = false;
    let phnum = eh.e_phnum as usize;

    for i in 0..phnum {
        let p = &*ph_ptr.add(i);
        if p.p_type != PT_LOAD {
            continue;
        }
        has_load = true;
        let seg_start = align_down(p.p_vaddr, page_size);
        let seg_end = align_up(p.p_vaddr.wrapping_add(p.p_memsz), page_size);
        if seg_start < min_vaddr {
            min_vaddr = seg_start;
        }
        if seg_end > max_vaddr {
            max_vaddr = seg_end;
        }
    }

    if !has_load || max_vaddr <= min_vaddr {
        close_fd(fd);
        return Err(-6);
    }

    let span = max_vaddr - min_vaddr;
    let load_bias = if eh.e_type == ET_EXEC {
        let mut base = syscall6(
            SYS_MMAP,
            min_vaddr as i64,
            span as i64,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
            -1,
            0,
        );
        if is_err(base) {
            base = syscall6(
                SYS_MMAP,
                min_vaddr as i64,
                span as i64,
                PROT_NONE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                -1,
                0,
            );
        }
        if is_err(base) {
            close_fd(fd);
            return Err(-7);
        }
        0u64
    } else {
        let base = syscall6(
            SYS_MMAP,
            0,
            span as i64,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        );
        if is_err(base) {
            close_fd(fd);
            return Err(-7);
        }
        (base as u64).wrapping_sub(min_vaddr)
    };

    let mut phdr_addr = 0u64;
    let mut seg_spans = MaybeUninit::<[SegSpan; MAX_SEG_SPANS]>::uninit();
    let seg_spans_ptr = seg_spans.as_mut_ptr().cast::<SegSpan>();
    let mut seg_count = 0usize;
    for i in 0..phnum {
        let p = &*ph_ptr.add(i);
        if p.p_type == PT_PHDR {
            phdr_addr = load_bias.wrapping_add(p.p_vaddr);
        }
        if p.p_type != PT_LOAD {
            continue;
        }

        let seg_vaddr = load_bias.wrapping_add(p.p_vaddr);
        let seg_start = align_down(seg_vaddr, page_size);
        let seg_end = align_up(seg_vaddr.wrapping_add(p.p_memsz), page_size);
        let seg_len = seg_end - seg_start;

        // Upgrade protection inside the already-reserved anonymous span instead
        // of remapping with MAP_FIXED so adjacent segments sharing a 16 KB page
        // boundary do not zero out previously loaded bytes.
        if syscall4(
            SYS_MPROTECT,
            seg_start as i64,
            seg_len as i64,
            PROT_READ | PROT_WRITE,
            0,
        ) != 0
        {
            close_fd(fd);
            return Err(-8);
        }

        if p.p_filesz > 0 && !pread_full(fd, seg_vaddr as *mut u8, p.p_filesz as usize, p.p_offset)
        {
            close_fd(fd);
            return Err(-9);
        }

        if phdr_addr == 0
            && eh.e_phoff >= p.p_offset
            && eh.e_phoff < p.p_offset.saturating_add(p.p_filesz)
        {
            phdr_addr = seg_vaddr.wrapping_add(eh.e_phoff - p.p_offset);
        }

        let mut prot = 0i64;
        if (p.p_flags & PF_R) != 0 {
            prot |= PROT_READ;
        }
        if (p.p_flags & PF_W) != 0 {
            prot |= PROT_WRITE;
        }
        if (p.p_flags & PF_X) != 0 {
            prot |= PROT_EXEC;
        }
        if seg_count < MAX_SEG_SPANS {
            seg_spans_ptr.add(seg_count).write(SegSpan {
                start: seg_start,
                end: seg_end,
                prot,
            });
            seg_count += 1;
        }
    }

    let mut merged = [const { MaybeUninit::<SegSpan>::uninit() }; MAX_OUT_SPANS];
    let merged_count = compute_prot_spans(
        core::slice::from_raw_parts(seg_spans_ptr, seg_count),
        &mut merged,
    );
    let merged_ptr = merged.as_ptr().cast::<SegSpan>();
    let mut mi = 0usize;
    while mi < merged_count {
        let span = merged_ptr.add(mi).read();
        mi += 1;
        if span.prot != (PROT_READ | PROT_WRITE)
            && syscall4(
                SYS_MPROTECT,
                span.start as i64,
                (span.end - span.start) as i64,
                span.prot,
                CARACAL_ANON_MPROTECT_MAGIC,
            ) != 0
        {
            close_fd(fd);
            return Err(-10);
        }
    }

    close_fd(fd);

    Ok(LoadedElf {
        load_bias,
        entry: load_bias.wrapping_add(eh.e_entry),
        phdr: if phdr_addr != 0 {
            phdr_addr
        } else {
            load_bias.wrapping_add(min_vaddr).wrapping_add(eh.e_phoff)
        },
        phent: eh.e_phentsize as u64,
        phnum: eh.e_phnum as u64,
    })
}

unsafe fn auxv_set(aux: *mut Elf64Auxv, count: &mut usize, a_type: u64, a_val: u64) {
    for i in 0..*count {
        let entry = &mut *aux.add(i);
        if entry.a_type == a_type {
            entry.a_val = a_val;
            return;
        }
    }
    if *count < MAX_AUXV - 1 {
        ptr::write(aux.add(*count), Elf64Auxv { a_type, a_val });
        *count += 1;
    }
}

/// Loader entrypoint called from `_start`.
///
/// # Safety
/// `orig_sp` must point to the valid Linux initial process stack frame
/// containing `argc`, `argv`, `envp`, and `auxv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn caracal_loader_main(orig_sp: *mut u64) -> ! {
    let argc = *orig_sp as i64;
    if argc < 4 {
        die(
            b"caracal_loader: usage: CARACAL_LOAD <exec> <interp|\"\"> <argv0> [args...]\n",
            127,
        );
    }

    let argv = orig_sp.add(1) as *const *const u8;
    let exec_path = *argv.add(1);
    let interp_path = *argv.add(2);
    let target_argv = argv.add(3);
    let target_argc = (argc - 3) as usize;

    let envp = argv.add(argc as usize + 1);
    let mut envc = 0usize;
    while !(*envp.add(envc)).is_null() {
        envc += 1;
    }

    let in_aux = envp.add(envc + 1) as *const Elf64Auxv;
    let mut aux = MaybeUninit::<[Elf64Auxv; MAX_AUXV]>::uninit();
    let aux_ptr = aux.as_mut_ptr().cast::<Elf64Auxv>();
    let mut auxc = 0usize;
    let mut page_size = 4096u64;

    let mut idx = 0usize;
    loop {
        let entry = *in_aux.add(idx);
        if entry.a_type == AT_NULL || auxc >= MAX_AUXV - 8 {
            break;
        }
        ptr::write(aux_ptr.add(auxc), entry);
        auxc += 1;
        if entry.a_type == AT_PAGESZ && entry.a_val >= 4096 {
            page_size = entry.a_val;
        }
        idx += 1;
    }

    let exec_elf = match load_elf_image(exec_path, page_size) {
        Ok(e) => e,
        Err(_) => die(b"caracal_loader: failed to load target ELF\n", 126),
    };

    let mut entry = exec_elf.entry;
    let mut at_base = 0u64;
    if !interp_path.is_null() && *interp_path != 0 {
        let interp_elf = match load_elf_image(interp_path, page_size) {
            Ok(e) => e,
            Err(_) => die(b"caracal_loader: failed to load PT_INTERP ELF\n", 126),
        };
        entry = interp_elf.entry;
        at_base = interp_elf.load_bias;
    }

    auxv_set(aux_ptr, &mut auxc, AT_PHDR, exec_elf.phdr);
    auxv_set(aux_ptr, &mut auxc, AT_PHENT, exec_elf.phent);
    auxv_set(aux_ptr, &mut auxc, AT_PHNUM, exec_elf.phnum);
    auxv_set(aux_ptr, &mut auxc, AT_PAGESZ, page_size);
    auxv_set(aux_ptr, &mut auxc, AT_BASE, at_base);
    auxv_set(aux_ptr, &mut auxc, AT_FLAGS, 0);
    auxv_set(aux_ptr, &mut auxc, AT_ENTRY, exec_elf.entry);
    auxv_set(aux_ptr, &mut auxc, AT_EXECFN, *target_argv as u64);

    // Build the new initial stack frame in a stack buffer (falling back to a
    // temporary anonymous mapping for very large argv/envp) so copying into
    // place never clobbers pointers still being read from orig_sp.
    let nwords = 1 + target_argc + 1 + envc + 1 + (auxc + 1) * 2;
    let frame_bytes = (nwords * size_of::<u64>()) as u64;
    let map_sz = align_up(frame_bytes, page_size);
    const STACK_FRAME_WORDS: usize = 2048;
    let mut stack_buf = MaybeUninit::<[u64; STACK_FRAME_WORDS]>::uninit();
    let (tmp, tmp_mmap): (*mut u64, Option<i64>) = if nwords <= STACK_FRAME_WORDS {
        (stack_buf.as_mut_ptr().cast::<u64>(), None)
    } else {
        let mem = syscall6(
            SYS_MMAP,
            0,
            map_sz as i64,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        );
        if is_err(mem) {
            die(b"caracal_loader: failed to allocate temp frame\n", 126);
        }
        (mem as *mut u64, Some(mem))
    };

    let mut k = 0usize;
    *tmp.add(k) = target_argc as u64;
    k += 1;
    for i in 0..target_argc {
        *tmp.add(k) = *target_argv.add(i) as u64;
        k += 1;
    }
    *tmp.add(k) = 0;
    k += 1;
    for i in 0..envc {
        *tmp.add(k) = *envp.add(i) as u64;
        k += 1;
    }
    *tmp.add(k) = 0;
    k += 1;
    for i in 0..auxc {
        let entry = *aux_ptr.add(i);
        *tmp.add(k) = entry.a_type;
        *tmp.add(k + 1) = entry.a_val;
        k += 2;
    }
    *tmp.add(k) = AT_NULL;
    *tmp.add(k + 1) = 0;

    let mut aux_end = in_aux as *const u64;
    while *aux_end != AT_NULL {
        aux_end = aux_end.add(2);
    }
    aux_end = aux_end.add(2);

    let top_addr = aux_end as u64;
    let new_sp_addr = top_addr.wrapping_sub(frame_bytes) & !15u64;
    let dst = if new_sp_addr >= orig_sp as u64 {
        let p = new_sp_addr as *mut u64;
        for i in 0..nwords {
            ptr::write_volatile(p.add(i), ptr::read(tmp.add(i)));
        }
        if let Some(mem) = tmp_mmap {
            let _ = syscall2(SYS_MUNMAP, mem, map_sz as i64);
        }
        p
    } else {
        let st_mem = syscall6(
            SYS_MMAP,
            0,
            FALLBACK_STACK_SIZE as i64,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        );
        if is_err(st_mem) {
            die(b"caracal_loader: failed to allocate auxv stack\n", 126);
        }
        let p = ((st_mem as u64)
            .wrapping_add(FALLBACK_STACK_SIZE as u64)
            .wrapping_sub(frame_bytes)
            & !15u64) as *mut u64;
        for i in 0..nwords {
            ptr::write_volatile(p.add(i), ptr::read(tmp.add(i)));
        }
        if let Some(mem) = tmp_mmap {
            let _ = syscall2(SYS_MUNMAP, mem, map_sz as i64);
        }
        p
    };

    jump_to_entry(dst, entry);
}

/// Raw process entry point for `x86_64`.
///
/// # Safety
/// Must only be invoked by the kernel or exec trampoline with `rsp` pointing
/// to the initial Linux stack frame.
#[cfg(all(not(test), target_arch = "x86_64"))]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
    naked_asm!(
        "mov rdi, rsp",
        "and rsp, -16",
        "call {main}",
        "ud2",
        main = sym caracal_loader_main,
    );
}

/// Raw process entry point for `aarch64`.
///
/// # Safety
/// Must only be invoked by the kernel or exec trampoline with `sp` pointing
/// to the initial Linux stack frame.
#[cfg(all(not(test), target_arch = "aarch64"))]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
    naked_asm!(
        "mov x0, sp",
        "bl {main}",
        "brk #0",
        main = sym caracal_loader_main,
    );
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    die(b"caracal_loader: panic\n", 126);
}

/// Copies `n` non-overlapping bytes from `src` to `dst`.
///
/// # Safety
/// `dst` and `src` must be valid for writes/reads of `n` bytes and must not overlap.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(
    dst: *mut core::ffi::c_void,
    src: *const core::ffi::c_void,
    n: usize,
) -> *mut core::ffi::c_void {
    const W: usize = size_of::<usize>();
    let dst_u8 = dst as *mut u8;
    let src_u8 = src as *const u8;
    let mut i = 0usize;
    if n >= W * 2 && ((dst_u8 as usize) & (W - 1)) == ((src_u8 as usize) & (W - 1)) {
        let head = (W - ((dst_u8 as usize) & (W - 1))) & (W - 1);
        while i < head {
            ptr::write_volatile(dst_u8.add(i), ptr::read_volatile(src_u8.add(i)));
            i += 1;
        }
        while i + W <= n {
            let v = ptr::read_volatile(src_u8.add(i).cast::<usize>());
            ptr::write_volatile(dst_u8.add(i).cast::<usize>(), v);
            i += W;
        }
    }
    while i < n {
        ptr::write_volatile(dst_u8.add(i), ptr::read_volatile(src_u8.add(i)));
        i += 1;
    }
    dst
}

/// Copies `n` potentially overlapping bytes from `src` to `dst`.
///
/// # Safety
/// `dst` and `src` must be valid for writes/reads of `n` bytes.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(
    dst: *mut core::ffi::c_void,
    src: *const core::ffi::c_void,
    n: usize,
) -> *mut core::ffi::c_void {
    const W: usize = size_of::<usize>();
    let dst_u8 = dst as *mut u8;
    let src_u8 = src as *const u8;
    if (dst_u8 as usize) < (src_u8 as usize) {
        return memcpy(dst, src, n);
    } else if (dst_u8 as usize) > (src_u8 as usize) {
        let mut i = n;
        if i >= W * 2 && ((dst_u8 as usize) & (W - 1)) == ((src_u8 as usize) & (W - 1)) {
            let tail = (dst_u8.add(i) as usize) & (W - 1);
            let mut t = 0usize;
            while t < tail {
                i -= 1;
                ptr::write_volatile(dst_u8.add(i), ptr::read_volatile(src_u8.add(i)));
                t += 1;
            }
            while i >= W {
                i -= W;
                let v = ptr::read_volatile(src_u8.add(i).cast::<usize>());
                ptr::write_volatile(dst_u8.add(i).cast::<usize>(), v);
            }
        }
        while i > 0 {
            i -= 1;
            ptr::write_volatile(dst_u8.add(i), ptr::read_volatile(src_u8.add(i)));
        }
    }
    dst
}

/// Fills `n` bytes at `dst` with `val as u8`.
///
/// # Safety
/// `dst` must be valid for writes of `n` bytes.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(
    dst: *mut core::ffi::c_void,
    val: i32,
    n: usize,
) -> *mut core::ffi::c_void {
    const W: usize = size_of::<usize>();
    let dst_u8 = dst as *mut u8;
    let byte = val as u8;
    let mut i = 0usize;
    if n >= W * 2 {
        let head = (W - ((dst_u8 as usize) & (W - 1))) & (W - 1);
        while i < head {
            ptr::write_volatile(dst_u8.add(i), byte);
            i += 1;
        }
        let word = usize::from_ne_bytes([byte; W]);
        while i + W <= n {
            ptr::write_volatile(dst_u8.add(i).cast::<usize>(), word);
            i += W;
        }
    }
    while i < n {
        ptr::write_volatile(dst_u8.add(i), byte);
        i += 1;
    }
    dst
}

/// Compares `n` bytes at `a` and `b`.
///
/// # Safety
/// `a` and `b` must be valid for reads of `n` bytes.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(
    a: *const core::ffi::c_void,
    b: *const core::ffi::c_void,
    n: usize,
) -> i32 {
    const W: usize = size_of::<usize>();
    let a_u8 = a as *const u8;
    let b_u8 = b as *const u8;
    let mut i = 0usize;
    if n >= W * 2 && ((a_u8 as usize) & (W - 1)) == ((b_u8 as usize) & (W - 1)) {
        let head = (W - ((a_u8 as usize) & (W - 1))) & (W - 1);
        while i < head {
            let va = ptr::read_volatile(a_u8.add(i));
            let vb = ptr::read_volatile(b_u8.add(i));
            if va != vb {
                return (va as i32) - (vb as i32);
            }
            i += 1;
        }
        while i + W <= n {
            let wa = ptr::read_volatile(a_u8.add(i).cast::<usize>());
            let wb = ptr::read_volatile(b_u8.add(i).cast::<usize>());
            if wa != wb {
                break;
            }
            i += W;
        }
    }
    while i < n {
        let va = ptr::read_volatile(a_u8.add(i));
        let vb = ptr::read_volatile(b_u8.add(i));
        if va != vb {
            return (va as i32) - (vb as i32);
        }
        i += 1;
    }
    0
}
