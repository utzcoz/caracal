use core::mem::MaybeUninit;

pub const MAX_SEG_SPANS: usize = 32;
pub const MAX_OUT_SPANS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegSpan {
    pub start: u64,
    pub end: u64,
    pub prot: i64,
}

/// Computes merged, non-overlapping memory protection spans by taking the
/// bitwise OR of protections for any segments sharing a page boundary (such as
/// 4 KB-aligned `PT_LOAD` segments loaded on a 16 KB page-size kernel).
///
/// Uses `MaybeUninit` and pointer reads/writes so `-nostdlib -static-pie`
/// builds emit zero `memset` or bounds-check panic GOT calls.
#[inline(always)]
pub fn compute_prot_spans(
    segs: &[SegSpan],
    out: &mut [MaybeUninit<SegSpan>; MAX_OUT_SPANS],
) -> usize {
    let mut pts = MaybeUninit::<[u64; MAX_OUT_SPANS]>::uninit();
    let pts_ptr = pts.as_mut_ptr().cast::<u64>();
    let out_ptr = out.as_mut_ptr().cast::<SegSpan>();
    let segs_ptr = segs.as_ptr();
    let segs_len = segs.len();
    let mut npts = 0usize;

    unsafe {
        let mut si = 0usize;
        while si < segs_len {
            let seg = segs_ptr.add(si).read();
            si += 1;
            if seg.end <= seg.start {
                continue;
            }
            if npts < MAX_OUT_SPANS {
                pts_ptr.add(npts).write(seg.start);
                npts += 1;
            }
            if npts < MAX_OUT_SPANS {
                pts_ptr.add(npts).write(seg.end);
                npts += 1;
            }
        }

        // Insertion sort (no_std, tiny bounded array).
        let mut i = 1usize;
        while i < npts {
            let key = pts_ptr.add(i).read();
            let mut j = i;
            while j > 0 && pts_ptr.add(j - 1).read() > key {
                pts_ptr.add(j).write(pts_ptr.add(j - 1).read());
                j -= 1;
            }
            pts_ptr.add(j).write(key);
            i += 1;
        }

        // Deduplicate sorted boundary points in place.
        let mut uniq = 0usize;
        let mut k = 0usize;
        while k < npts {
            let val = pts_ptr.add(k).read();
            k += 1;
            if uniq == 0 || val != pts_ptr.add(uniq - 1).read() {
                pts_ptr.add(uniq).write(val);
                uniq += 1;
            }
        }

        if uniq < 2 {
            return 0;
        }

        let mut out_count = 0usize;
        let mut idx = 0usize;
        while idx + 1 < uniq {
            let a = pts_ptr.add(idx).read();
            let b = pts_ptr.add(idx + 1).read();
            idx += 1;
            let mut prot = 0i64;
            let mut sj = 0usize;
            while sj < segs_len {
                let seg = segs_ptr.add(sj).read();
                sj += 1;
                if seg.end > seg.start && seg.start <= a && seg.end >= b {
                    prot |= seg.prot;
                }
            }
            if prot == 0 {
                continue;
            }
            if out_count > 0 {
                let prev = out_ptr.add(out_count - 1).read();
                if prev.end == a && prev.prot == prot {
                    out_ptr.add(out_count - 1).write(SegSpan {
                        start: prev.start,
                        end: b,
                        prot,
                    });
                    continue;
                }
            }
            if out_count < MAX_OUT_SPANS {
                out_ptr.add(out_count).write(SegSpan {
                    start: a,
                    end: b,
                    prot,
                });
                out_count += 1;
            }
        }
        out_count
    }
}
