//! On-device pure-Rust Contrast-Adaptive Sharpening (CAS) upscaler for RGBA8888 frames.
//!
//! Pass 1 performs fast fixed-point bilinear spatial interpolation into a reusable scratch buffer.
//! Pass 2 applies a 5-tap contrast-adaptive sharpening filter clamped to the local min..max
//! per RGB channel to sharpen Linux text and UI edges without halos or ringing.

const MAX_UPSCALE_W: u32 = 3840;
const MAX_UPSCALE_H: u32 = 2160;
const FP_SHIFT: u32 = 16;
const FP_MASK: u32 = (1 << FP_SHIFT) - 1;

/// Returns clamped upscale dimensions when `out_w > src_w || out_h > src_h`, else `None`.
pub fn compute_upscale_dims(src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 {
        return None;
    }
    if out_w <= src_w && out_h <= src_h {
        return None;
    }
    let max_w = src_w.saturating_mul(2).min(MAX_UPSCALE_W).max(src_w);
    let max_h = src_h.saturating_mul(2).min(MAX_UPSCALE_H).max(src_h);
    let dst_w = out_w.clamp(src_w, max_w);
    let dst_h = out_h.clamp(src_h, max_h);
    if dst_w == src_w && dst_h == src_h {
        None
    } else {
        Some((dst_w, dst_h))
    }
}

/// Bilinear-upscales and CAS-sharpens an RGBA8888 image from `src` to `dst`.
///
/// `scratch` is reused across frames to avoid repeated heap allocations on the present thread.
#[allow(clippy::too_many_arguments)]
pub fn upscale_rgba_cas(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    src_stride_bytes: usize,
    scratch: &mut Vec<u8>,
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    dst_stride_bytes: usize,
) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let Some(min_src) = sh
        .checked_sub(1)
        .and_then(|r| r.checked_mul(src_stride_bytes))
        .and_then(|o| o.checked_add(sw.saturating_mul(4)))
    else {
        return;
    };
    let Some(min_dst) = dh
        .checked_sub(1)
        .and_then(|r| r.checked_mul(dst_stride_bytes))
        .and_then(|o| o.checked_add(dw.saturating_mul(4)))
    else {
        return;
    };
    if src.len() < min_src || dst.len() < min_dst {
        return;
    }

    let scratch_stride = dw * 4;
    let scratch_len = scratch_stride * dh;
    if scratch.len() < scratch_len {
        scratch.resize(scratch_len, 0);
    }

    bilinear_pass(
        src,
        sw,
        sh,
        src_stride_bytes,
        &mut scratch[..scratch_len],
        dw,
        dh,
        scratch_stride,
    );
    cas_sharpen_pass(
        &scratch[..scratch_len],
        dw,
        dh,
        scratch_stride,
        dst,
        dst_stride_bytes,
    );
}

#[allow(clippy::too_many_arguments)]
fn bilinear_pass(
    src: &[u8],
    sw: usize,
    sh: usize,
    src_stride: usize,
    out: &mut [u8],
    dw: usize,
    dh: usize,
    out_stride: usize,
) {
    let x_scale = if dw > 1 && sw > 1 {
        (((sw - 1) as u64) << FP_SHIFT) / ((dw - 1) as u64)
    } else {
        0
    };
    let y_scale = if dh > 1 && sh > 1 {
        (((sh - 1) as u64) << FP_SHIFT) / ((dh - 1) as u64)
    } else {
        0
    };

    for dy in 0..dh {
        let fy_fp = (dy as u64) * y_scale;
        let y0 = (fy_fp >> FP_SHIFT) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = ((fy_fp & (FP_MASK as u64)) >> 8) as u32; // 0..=255
        let inv_wy = 256 - wy;

        let row0 = y0 * src_stride;
        let row1 = y1 * src_stride;
        let out_row = dy * out_stride;

        for dx in 0..dw {
            let fx_fp = (dx as u64) * x_scale;
            let x0 = (fx_fp >> FP_SHIFT) as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = ((fx_fp & (FP_MASK as u64)) >> 8) as u32; // 0..=255
            let inv_wx = 256 - wx;

            let i00 = row0 + x0 * 4;
            let i10 = row0 + x1 * 4;
            let i01 = row1 + x0 * 4;
            let i11 = row1 + x1 * 4;
            let o = out_row + dx * 4;

            for c in 0..4 {
                let p00 = u32::from(src[i00 + c]);
                let p10 = u32::from(src[i10 + c]);
                let p01 = u32::from(src[i01 + c]);
                let p11 = u32::from(src[i11 + c]);

                let top = p00 * inv_wx + p10 * wx;
                let bot = p01 * inv_wx + p11 * wx;
                let val = (top * inv_wy + bot * wy + 32_768) >> 16;
                out[o + c] = val.min(255) as u8;
            }
        }
    }
}

fn cas_sharpen_pass(
    src: &[u8],
    w: usize,
    h: usize,
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
) {
    // Peak sharpening strength (0..255 scale; 128 ~ 0.5 mild-crisp for UI & text).
    const PEAK_NUM: i32 = 112;
    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        let row_c = y * src_stride;
        let row_u = ym * src_stride;
        let row_d = yp * src_stride;
        let out_row = y * dst_stride;

        for x in 0..w {
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);
            let ic = row_c + x * 4;
            let il = row_c + xm * 4;
            let ir = row_c + xp * 4;
            let iu = row_u + x * 4;
            let id = row_d + x * 4;
            let od = out_row + x * 4;

            for c in 0..3 {
                let pc = i32::from(src[ic + c]);
                let pl = i32::from(src[il + c]);
                let pr = i32::from(src[ir + c]);
                let pu = i32::from(src[iu + c]);
                let pd = i32::from(src[id + c]);

                let mn = pc.min(pl).min(pr).min(pu).min(pd);
                let mx = pc.max(pl).max(pr).max(pu).max(pd);
                let span = mx - mn;
                if span == 0 {
                    dst[od + c] = pc as u8;
                    continue;
                }
                // Contrast-adaptive attenuation: stronger on gentle gradients/text edges,
                // softer on already extreme black/white transitions to avoid harshness.
                let headroom = mn.min(255 - mx);
                let weight = (PEAK_NUM * headroom) / mx.max(1);
                let neighbors = pl + pr + pu + pd;
                let lap = (pc * 4 - neighbors) * weight;
                let sharpened = pc + (lap / 1024);
                dst[od + c] = sharpened.clamp(mn, mx) as u8;
            }
            dst[od + 3] = src[ic + 3];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_upscale_dims_bounds() {
        assert_eq!(compute_upscale_dims(0, 100, 200, 200), None);
        assert_eq!(compute_upscale_dims(800, 600, 800, 600), None);
        assert_eq!(compute_upscale_dims(800, 600, 640, 480), None);
        assert_eq!(
            compute_upscale_dims(800, 600, 1600, 1200),
            Some((1600, 1200))
        );
        assert_eq!(
            compute_upscale_dims(800, 600, 2400, 1800),
            Some((1600, 1200))
        );
        assert_eq!(
            compute_upscale_dims(2560, 1440, 5120, 2880),
            Some((3840, 2160))
        );
    }

    #[test]
    fn solid_color_preserved() {
        let sw = 8u32;
        let sh = 8u32;
        let src: Vec<u8> = [42u8, 120, 200, 255].repeat((sw * sh) as usize);
        let dw = 16u32;
        let dh = 16u32;
        let mut scratch = Vec::new();
        let mut dst = vec![0u8; (dw * dh * 4) as usize];
        upscale_rgba_cas(
            &src,
            sw,
            sh,
            (sw * 4) as usize,
            &mut scratch,
            &mut dst,
            dw,
            dh,
            (dw * 4) as usize,
        );
        for px in dst.as_chunks::<4>().0 {
            assert_eq!(*px, [42, 120, 200, 255]);
        }
    }

    #[test]
    fn edge_upscale_no_ringing_and_padded_strides() {
        let sw = 6u32;
        let sh = 4u32;
        let s_stride = 32usize; // padded past 6*4 = 24
        let mut src = vec![99u8; s_stride * sh as usize];
        for y in 0..sh as usize {
            for x in 0..sw as usize {
                let v = if x < 3 { 20u8 } else { 220u8 };
                let o = y * s_stride + x * 4;
                src[o] = v;
                src[o + 1] = v;
                src[o + 2] = v;
                src[o + 3] = 255;
            }
        }
        let dw = 9u32;
        let dh = 6u32;
        let d_stride = 48usize; // padded past 9*4 = 36
        let mut scratch = Vec::new();
        let mut dst = vec![0u8; d_stride * dh as usize];
        upscale_rgba_cas(
            &src,
            sw,
            sh,
            s_stride,
            &mut scratch,
            &mut dst,
            dw,
            dh,
            d_stride,
        );
        for y in 0..dh as usize {
            for x in 0..dw as usize {
                let o = y * d_stride + x * 4;
                assert!(dst[o] >= 20 && dst[o] <= 220);
                assert_eq!(dst[o + 3], 255);
            }
            assert!(dst[y * d_stride] <= 25);
            assert!(dst[y * d_stride + (dw as usize - 1) * 4] >= 215);
        }
    }
}
