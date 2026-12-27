//! On-device pure-Rust Contrast-Adaptive Sharpening (CAS) upscaler for RGBA8888 frames.
//!
//! Pass 1 performs fast fixed-point bilinear spatial interpolation into a reusable scratch buffer.
//! Pass 2 applies a 5-tap contrast-adaptive sharpening filter clamped to the local min..max
//! per RGB channel to sharpen Linux text and UI edges without halos or ringing.

const MAX_UPSCALE_W: u32 = 3840;
const MAX_UPSCALE_H: u32 = 2160;
const FP_SHIFT: u32 = 16;
const FP_MASK: u32 = (1 << FP_SHIFT) - 1;

/// Returns `(off_x, off_y, fit_w, fit_h)` preserving `src_w / src_h` centered in `out_w x out_h`.
pub fn compute_contain_rect(
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
) -> (u32, u32, u32, u32) {
    if src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 {
        return (0, 0, out_w, out_h);
    }
    let lhs = (src_w as u64).saturating_mul(out_h as u64);
    let rhs = (out_w as u64).saturating_mul(src_h as u64);
    let (fit_w, fit_h) = if lhs >= rhs {
        let fh = ((out_w as u64).saturating_mul(src_h as u64) / (src_w as u64))
            .clamp(1, out_h as u64) as u32;
        (out_w, fh)
    } else {
        let fw = ((out_h as u64).saturating_mul(src_w as u64) / (src_h as u64))
            .clamp(1, out_w as u64) as u32;
        (fw, out_h)
    };
    let off_x = (out_w.saturating_sub(fit_w)) / 2;
    let off_y = (out_h.saturating_sub(fit_h)) / 2;
    (off_x, off_y, fit_w, fit_h)
}

/// Scales an RGBA8888 image from `src` to `dst` using area-box downsampling or bilinear upscaling.
#[allow(clippy::too_many_arguments)]
pub fn scale_rgba_fit(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    src_stride_bytes: usize,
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

    if dw < sw || dh < sh {
        area_downsample_pass(src, sw, sh, src_stride_bytes, dst, dw, dh, dst_stride_bytes);
    } else {
        bilinear_pass(src, sw, sh, src_stride_bytes, dst, dw, dh, dst_stride_bytes);
    }
}

#[allow(clippy::too_many_arguments)]
fn area_downsample_pass(
    src: &[u8],
    sw: usize,
    sh: usize,
    src_stride: usize,
    out: &mut [u8],
    dw: usize,
    dh: usize,
    out_stride: usize,
) {
    let x_ranges: Vec<(usize, usize)> = (0..dw)
        .map(|dx| {
            let x0 = (dx * sw) / dw;
            let x1 = (((dx + 1) * sw).div_ceil(dw)).min(sw).max(x0 + 1);
            (x0, x1)
        })
        .collect();

    for dy in 0..dh {
        let y0 = (dy * sh) / dh;
        let y1 = (((dy + 1) * sh).div_ceil(dh)).min(sh).max(y0 + 1);
        let y_count = (y1 - y0) as u32;
        let out_row = dy * out_stride;
        for (dx, &(x0, x1)) in x_ranges.iter().enumerate() {
            let count = y_count * (x1 - x0) as u32;
            let half = u64::from(count / 2);
            let inv = (1u64 << 24).div_ceil(u64::from(count));
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            let mut sum_a = 0u32;
            for sy in y0..y1 {
                let row = &src[sy * src_stride + x0 * 4..sy * src_stride + x1 * 4];
                let (pixels, _) = row.as_chunks::<4>();
                for px in pixels {
                    sum_r += u32::from(px[0]);
                    sum_g += u32::from(px[1]);
                    sum_b += u32::from(px[2]);
                    sum_a += u32::from(px[3]);
                }
            }
            let o = out_row + dx * 4;
            out[o] = (((u64::from(sum_r) + half) * inv) >> 24).min(255) as u8;
            out[o + 1] = (((u64::from(sum_g) + half) * inv) >> 24).min(255) as u8;
            out[o + 2] = (((u64::from(sum_b) + half) * inv) >> 24).min(255) as u8;
            out[o + 3] = (((u64::from(sum_a) + half) * inv) >> 24).min(255) as u8;
        }
    }
}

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

#[inline]
fn lerp_swar_u32(p0: u32, p1: u32, inv_w: u32, w: u32) -> (u32, u32) {
    let rb0 = p0 & 0x00FF_00FF;
    let rb1 = p1 & 0x00FF_00FF;
    let ga0 = (p0 >> 8) & 0x00FF_00FF;
    let ga1 = (p1 >> 8) & 0x00FF_00FF;
    (rb0 * inv_w + rb1 * w, ga0 * inv_w + ga1 * w)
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

    let x_lut: Vec<(usize, usize, u32, u32)> = (0..dw)
        .map(|dx| {
            let fx_fp = (dx as u64) * x_scale;
            let x0 = (fx_fp >> FP_SHIFT) as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = ((fx_fp & (FP_MASK as u64)) >> 8) as u32; // 0..=255
            (x0 * 4, x1 * 4, wx, 256 - wx)
        })
        .collect();

    for dy in 0..dh {
        let fy_fp = (dy as u64) * y_scale;
        let y0 = (fy_fp >> FP_SHIFT) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = ((fy_fp & (FP_MASK as u64)) >> 8) as u32; // 0..=255
        let inv_wy = 256 - wy;

        let srow0 = &src[y0 * src_stride..y0 * src_stride + sw * 4];
        let srow1 = &src[y1 * src_stride..y1 * src_stride + sw * 4];
        let drow = &mut out[dy * out_stride..dy * out_stride + dw * 4];
        let (dchunks, _) = drow.as_chunks_mut::<4>();

        for (dp, &(x0_off, x1_off, wx, inv_wx)) in dchunks.iter_mut().zip(x_lut.iter()) {
            let p00 = u32::from_le_bytes([
                srow0[x0_off],
                srow0[x0_off + 1],
                srow0[x0_off + 2],
                srow0[x0_off + 3],
            ]);
            let p10 = u32::from_le_bytes([
                srow0[x1_off],
                srow0[x1_off + 1],
                srow0[x1_off + 2],
                srow0[x1_off + 3],
            ]);
            let p01 = u32::from_le_bytes([
                srow1[x0_off],
                srow1[x0_off + 1],
                srow1[x0_off + 2],
                srow1[x0_off + 3],
            ]);
            let p11 = u32::from_le_bytes([
                srow1[x1_off],
                srow1[x1_off + 1],
                srow1[x1_off + 2],
                srow1[x1_off + 3],
            ]);

            let (top_rb, top_ga) = lerp_swar_u32(p00, p10, inv_wx, wx);
            let (bot_rb, bot_ga) = lerp_swar_u32(p01, p11, inv_wx, wx);

            let r = (((top_rb & 0xFFFF) * inv_wy + (bot_rb & 0xFFFF) * wy + 32_768) >> 16).min(255);
            let g = (((top_ga & 0xFFFF) * inv_wy + (bot_ga & 0xFFFF) * wy + 32_768) >> 16).min(255);
            let b = (((top_rb >> 16) * inv_wy + (bot_rb >> 16) * wy + 32_768) >> 16).min(255);
            let a = (((top_ga >> 16) * inv_wy + (bot_ga >> 16) * wy + 32_768) >> 16).min(255);
            *dp = [r as u8, g as u8, b as u8, a as u8];
        }
    }
}

// Peak sharpening strength (0..255 scale; 112 ~ 0.44 mild-crisp for UI & text).
const CAS_PEAK_NUM: i32 = 112;

const CAS_RECIP: [i32; 256] = {
    let mut table = [0i32; 256];
    let mut m = 0usize;
    while m < 256 {
        let denom = if m == 0 { 1 } else { m as i32 };
        table[m] = (CAS_PEAK_NUM * 256) / denom;
        m += 1;
    }
    table
};

#[inline]
fn cas_pixel(src: &[u8], ic: usize, il: usize, ir: usize, iu: usize, id: usize, dst_px: &mut [u8]) {
    for c in 0..3 {
        let pc = i32::from(src[ic + c]);
        let pl = i32::from(src[il + c]);
        let pr = i32::from(src[ir + c]);
        let pu = i32::from(src[iu + c]);
        let pd = i32::from(src[id + c]);

        let mn = pc.min(pl).min(pr).min(pu).min(pd);
        let mx = pc.max(pl).max(pr).max(pu).max(pd);
        if mx == mn {
            dst_px[c] = pc as u8;
            continue;
        }
        let headroom = mn.min(255 - mx);
        let weight = (headroom * CAS_RECIP[mx as usize]) >> 8;
        let lap = (pc * 4 - (pl + pr + pu + pd)) * weight;
        dst_px[c] = (pc + (lap >> 10)).clamp(mn, mx) as u8;
    }
    dst_px[3] = src[ic + 3];
}

fn cas_sharpen_pass(
    src: &[u8],
    w: usize,
    h: usize,
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
) {
    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        let row_c = y * src_stride;
        let row_u = ym * src_stride;
        let row_d = yp * src_stride;
        let out_row = y * dst_stride;

        if w == 0 {
            continue;
        }
        // Left edge pixel (clamped).
        cas_pixel(
            src,
            row_c,
            row_c,
            row_c + usize::from(w > 1) * 4,
            row_u,
            row_d,
            &mut dst[out_row..out_row + 4],
        );
        // Interior pixels without bounds/clamp branches.
        for x in 1..w.saturating_sub(1) {
            let x4 = x * 4;
            let ic = row_c + x4;
            let od = out_row + x4;
            cas_pixel(
                src,
                ic,
                ic - 4,
                ic + 4,
                row_u + x4,
                row_d + x4,
                &mut dst[od..od + 4],
            );
        }
        // Right edge pixel (clamped).
        if w > 1 {
            let x4 = (w - 1) * 4;
            let ic = row_c + x4;
            let od = out_row + x4;
            cas_pixel(
                src,
                ic,
                ic - 4,
                ic,
                row_u + x4,
                row_d + x4,
                &mut dst[od..od + 4],
            );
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

    #[test]
    fn contain_rect_preserves_aspect_ratio() {
        assert_eq!(compute_contain_rect(100, 100, 200, 200), (0, 0, 200, 200));
        // Wide source in tall output -> top/bottom letterbox.
        assert_eq!(
            compute_contain_rect(1000, 500, 1000, 1000),
            (0, 250, 1000, 500)
        );
        // Tall source in wide output -> left/right pillarbox.
        assert_eq!(
            compute_contain_rect(500, 1000, 1000, 1000),
            (250, 0, 500, 1000)
        );
        assert_eq!(compute_contain_rect(0, 100, 200, 200), (0, 0, 200, 200));
    }

    #[test]
    fn scale_rgba_fit_downscales_and_upscales_with_padded_strides() {
        let sw = 8u32;
        let sh = 4u32;
        let s_stride = 40usize;
        let mut src = vec![0u8; s_stride * sh as usize];
        for y in 0..sh as usize {
            for x in 0..sw as usize {
                let o = y * s_stride + x * 4;
                let v = if x < 4 { 40u8 } else { 200u8 };
                src[o] = v;
                src[o + 1] = 100;
                src[o + 2] = 150;
                src[o + 3] = 255;
            }
        }
        // Downscale 8x4 -> 4x2 (padded dst stride 24)
        let mut down = vec![0u8; 24 * 2];
        scale_rgba_fit(&src, sw, sh, s_stride, &mut down, 4, 2, 24);
        assert_eq!(&down[0..4], &[40, 100, 150, 255]);
        assert_eq!(&down[12..16], &[200, 100, 150, 255]);
        assert_eq!(&down[24..28], &[40, 100, 150, 255]);

        // Upscale 8x4 -> 16x8 (padded dst stride 80)
        let mut up = vec![0u8; 80 * 8];
        scale_rgba_fit(&src, sw, sh, s_stride, &mut up, 16, 8, 80);
        assert_eq!(&up[0..4], &[40, 100, 150, 255]);
        assert_eq!(&up[15 * 4..16 * 4], &[200, 100, 150, 255]);
    }

    #[test]
    fn gradient_downscale_and_cas_sharpen_accuracy() {
        let sw = 12u32;
        let sh = 6u32;
        let mut src = vec![0u8; (sw * sh * 4) as usize];
        for y in 0..sh as usize {
            for x in 0..sw as usize {
                let o = (y * sw as usize + x) * 4;
                src[o] = (x * 20) as u8;
                src[o + 1] = (y * 40) as u8;
                src[o + 2] = 128;
                src[o + 3] = 255;
            }
        }
        let mut down = vec![0u8; (4 * 2 * 4) as usize];
        scale_rgba_fit(&src, sw, sh, (sw * 4) as usize, &mut down, 4, 2, 4 * 4);
        // x=0..3 averages [0, 20, 40] = 20; y=0..3 averages [0, 40, 80] = 40.
        assert_eq!(&down[0..4], &[20, 40, 128, 255]);
        // x=9..12 averages [180, 200, 220] = 200; y=3..6 averages [120, 160, 200] = 160.
        let br = (4 + 3) * 4;
        assert_eq!(&down[br..br + 4], &[200, 160, 128, 255]);

        let mut scratch = Vec::new();
        let mut up = vec![0u8; (24 * 12 * 4) as usize];
        upscale_rgba_cas(
            &src,
            sw,
            sh,
            (sw * 4) as usize,
            &mut scratch,
            &mut up,
            24,
            12,
            24 * 4,
        );
        // Monotonic horizontal ramp stays bounded and preserves alpha.
        for x in 0..23usize {
            assert!(up[x * 4] <= up[(x + 1) * 4]);
            assert_eq!(up[x * 4 + 3], 255);
        }
    }
}
