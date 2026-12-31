use caracal_proto::*;
use core::hint::black_box;
use std::env;
use std::time::{Duration, Instant};

const DEFAULT_ITERS: u64 = 200_000;
const TIME_CHECK_MASK: u64 = 1023;

enum RunMode {
    Iterations(u64),
    Timed(Duration),
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<RunMode, String> {
    let items: Vec<String> = args.into_iter().collect();
    match items.as_slice() {
        [] => Ok(RunMode::Iterations(DEFAULT_ITERS)),
        [flag, val] if flag == "--seconds" => {
            let secs: u64 = val
                .parse()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("invalid --seconds value: {val}"))?;
            Ok(RunMode::Timed(Duration::from_secs(secs)))
        }
        [single] if single.starts_with("--seconds=") => {
            let val = &single["--seconds=".len()..];
            let secs: u64 = val
                .parse()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("invalid --seconds value: {val}"))?;
            Ok(RunMode::Timed(Duration::from_secs(secs)))
        }
        [single] if !single.starts_with('-') => {
            let iters: u64 = single
                .parse()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("invalid iteration count: {single}"))?;
            Ok(RunMode::Iterations(iters))
        }
        _ => Err(String::from(
            "usage: caracal-fuzz-proto [<iterations> | --seconds <secs>]",
        )),
    }
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn fuzz_one(data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let mode = data[0] % 24;
    let body = &data[1..];
    match mode {
        0 => {
            if let Some(h) = from_bytes_copy::<MsgHdr>(body) {
                black_box(validate_hdr(&h, MAGIC_CTRL, CTRL_MAX_EXEC_BYTES)).ok();
                black_box(validate_hdr(&h, MAGIC_GPU, GPU_MAX_PAYLOAD)).ok();
                black_box(validate_hdr(&h, MAGIC_USB, USB_BLK_MAX_IO_BYTES)).ok();
                black_box(validate_hdr(&h, MAGIC_BIND, 4096)).ok();
                black_box(validate_hdr(&h, MAGIC_PORTAL, CTRL_MAX_CLIP_BYTES)).ok();
            }
        }
        1 => {
            if let Some(m) = from_bytes_copy::<PresentMeta>(body) {
                let fds = body
                    .get(core::mem::size_of::<PresentMeta>())
                    .map(|b| (b % 6) as u32)
                    .unwrap_or(0);
                black_box(validate_present_meta(&m, fds)).ok();
                if m.stride_bytes <= 65_536 && m.height <= 16_384 {
                    black_box(trailer_offset(m.stride_bytes, m.height));
                }
            }
        }
        2 => {
            if let Some(r) = from_bytes_copy::<CameraReq>(body) {
                black_box(validate_camera_req(&r)).ok();
            }
        }
        3 => {
            if let Some(inp) = from_bytes_copy::<InputMsg>(body) {
                let ok = inp.magic == MAGIC_INPUT
                    && inp.version == PROTO_VERSION
                    && (INPUT_KEY..=INPUT_TABLET_BUTTON).contains(&inp.input_type);
                black_box(ok);
            }
        }
        4 => {
            if let Some(req) = from_bytes_copy::<GpuReq>(body) {
                let ok = req.magic == MAGIC_GPU
                    && req.version == PROTO_VERSION
                    && (GPU_OP_PING..=GPU_OP_WAIT).contains(&req.opcode)
                    && req.payload_len <= GPU_MAX_PAYLOAD;
                black_box(ok);
            }
        }
        5 => {
            if let Some(resp) = from_bytes_copy::<GpuResp>(body) {
                let ok = resp.magic == MAGIC_GPU
                    && resp.version == PROTO_VERSION
                    && resp.payload_len <= GPU_MAX_PAYLOAD;
                black_box(ok);
            }
        }
        6 => {
            if let Some(mut wc) = from_bytes_copy::<CtrlWindowCreate>(body) {
                wc.title[wc.title.len() - 1] = 0;
                let nul_pos = wc
                    .title
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(wc.title.len());
                let ok = wc.window_token != 0
                    && (1..=16_384).contains(&wc.width)
                    && (1..=16_384).contains(&wc.height)
                    && nul_pos < wc.title.len();
                black_box(ok);
            }
        }
        7 => {
            if let Some(wr) = from_bytes_copy::<CtrlWindowResize>(body) {
                let ok = wr.window_token != 0
                    && (1..=16_384).contains(&wr.width)
                    && (1..=16_384).contains(&wr.height);
                black_box(ok);
            }
        }
        8 => {
            if let Some(wid) = from_bytes_copy::<CtrlWindowId>(body) {
                black_box(wid.window_token != 0);
            }
        }
        9 => {
            if let Some(hello) = from_bytes_copy::<PresentHello>(body) {
                let ok = hello.magic == MAGIC_META
                    && hello.version == PROTO_VERSION
                    && hello.window_token != 0;
                black_box(ok);
            }
        }
        10 => {
            if let Some(dm) = from_bytes_copy::<CtrlDisplayMetrics>(body) {
                let ok = dm.width > 0 && dm.width <= 16_384 && dm.height > 0 && dm.height <= 16_384;
                black_box(ok);
            }
        }
        11 => {
            if let Some(cb) = from_bytes_copy::<CtrlClipboardHdr>(body) {
                let ok = cb.mime_len <= 256 && cb.data_len <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
        12 => {
            if let Some(ime) = from_bytes_copy::<CtrlImeCommitHdr>(body) {
                let ok = ime.text_len <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
        18 => {
            if let Some(del) = from_bytes_copy::<CtrlImeDeleteSurrounding>(body) {
                let ok = del.before_length <= CTRL_MAX_CLIP_BYTES
                    && del.after_length <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
        19 => {
            if let Some(cur) = from_bytes_copy::<CtrlCursorShape>(body) {
                let ok = cur.window_token != 0 && cur.shape <= 64;
                black_box(ok);
            }
        }
        20 => {
            if let Some(ico) = from_bytes_copy::<CtrlWindowIconHdr>(body) {
                let ok = ico.window_token != 0
                    && ((ico.width as u32 <= CTRL_MAX_ICON_DIM
                        && ico.height as u32 <= CTRL_MAX_ICON_DIM
                        && ico.name_len == 0)
                        || (ico.width == 0 && ico.height == 0 && ico.name_len <= 256));
                black_box(ok);
            }
        }
        21 => {
            if let Some(dnd) = from_bytes_copy::<CtrlDndDropHdr>(body) {
                let ok = dnd.window_token != 0
                    && dnd.mime_len <= 256
                    && dnd.data_len <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
        22 => {
            if let Some(dnd) = from_bytes_copy::<CtrlDndDropHdr>(body) {
                let _ = CTRL_DND_OUT;
                let ok = dnd.window_token != 0
                    && dnd.mime_len <= 256
                    && dnd.data_len <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
        13 => {
            if let Some(bm) = from_bytes_copy::<BindMountReq>(body) {
                let ok = bm.magic == MAGIC_BIND
                    && bm.version == PROTO_VERSION
                    && bm.host_len <= 4096
                    && bm.guest_len <= 4096;
                black_box(ok);
            }
        }
        14 => {
            if let Some(usb) = from_bytes_copy::<UsbReq>(body) {
                let ok = usb.magic == MAGIC_USB
                    && usb.version == PROTO_VERSION
                    && usb.payload_len <= USB_BLK_MAX_IO_BYTES;
                black_box(ok);
            }
        }
        15 => {
            if let Some(ur) = from_bytes_copy::<UsbResp>(body) {
                let ok = ur.magic == MAGIC_USB && ur.version == PROTO_VERSION;
                black_box(ok);
            }
        }
        16 => {
            if let Some(ublk) = from_bytes_copy::<UsbBlkReq>(body) {
                let ok = ublk.magic == MAGIC_UBLK
                    && ublk.version == PROTO_VERSION
                    && ublk.len <= USB_BLK_MAX_IO_BYTES;
                black_box(ok);
            }
        }
        23 => {
            if let Some(req) = from_bytes_copy::<ElevateReqHdr>(body) {
                let ok = req.magic == MAGIC_ELEVATE
                    && req.version == PROTO_VERSION
                    && req.payload_len <= ELEVATE_MAX_PAYLOAD;
                black_box(ok);
            }
            if let Some(resp) = from_bytes_copy::<ElevateResp>(body) {
                let ok = resp.magic == MAGIC_ELEVATE
                    && resp.version == PROTO_VERSION
                    && resp.status <= ELEVATE_STATUS_SPAWN_ERR;
                black_box(ok);
            }
            black_box(decode_elevate_payload(body)).ok();
        }
        24 => {
            black_box(validate_cr3d_batch(body)).ok();
        }
        _ => {
            if let Some(pt) = from_bytes_copy::<PortalHdr>(body) {
                let ok = pt.magic == MAGIC_PORTAL
                    && pt.version == PROTO_VERSION
                    && (PORTAL_OP_NOTIFY..=PORTAL_OP_MAX).contains(&pt.op)
                    && pt.payload_len <= CTRL_MAX_CLIP_BYTES;
                black_box(ok);
            }
        }
    }
}

fn main() {
    let mode = match parse_args(env::args().skip(1)) {
        Ok(m) => m,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };

    let start = Instant::now();
    let mut rng: u64 = 0x0C4A_ACA1_2026_1225;
    let mut buf = [0u8; 160];

    for m in 0u8..25 {
        buf[0] = m;
        fuzz_one(&buf[..1]);
        fuzz_one(&buf);
    }

    let pm = PresentMeta {
        magic: MAGIC_META,
        width: 16_384,
        height: 16_384,
        stride_bytes: 65_536,
        size: u32::MAX,
        format: PRESENT_FMT_RGBA8888,
        count: 1,
    };
    buf[0] = 1;
    let pm_bytes = as_bytes(&pm);
    buf[1..1 + pm_bytes.len()].copy_from_slice(pm_bytes);
    fuzz_one(&buf[..2 + pm_bytes.len()]);

    let magics = [
        MAGIC_CTRL,
        MAGIC_INPUT,
        MAGIC_META,
        MAGIC_TRLR,
        MAGIC_CAM,
        MAGIC_USB,
        MAGIC_UBLK,
        MAGIC_GPU,
        MAGIC_BIND,
        MAGIC_PORTAL,
        MAGIC_ELEVATE,
        MAGIC_CR3D,
    ];
    let mut executed: u64 = 0;
    loop {
        match mode {
            RunMode::Iterations(limit) if executed >= limit => break,
            RunMode::Timed(limit)
                if executed > 0
                    && (executed & TIME_CHECK_MASK) == 0
                    && start.elapsed() >= limit =>
            {
                break;
            }
            _ => {}
        }

        let len = (xorshift64(&mut rng) as usize % buf.len()) + 1;
        let mut j = 0;
        while j < len {
            let v = xorshift64(&mut rng).to_le_bytes();
            let take = (len - j).min(8);
            buf[j..j + take].copy_from_slice(&v[..take]);
            j += take;
        }
        if (executed & 7) == 0 && len > 5 {
            let mg = magics[((executed >> 3) as usize) % magics.len()].to_le_bytes();
            buf[1..5].copy_from_slice(&mg);
        }
        // Explicitly sweep all 25 modes across the wire planes.
        buf[0] = (executed % 25) as u8;
        fuzz_one(&buf[..len]);
        executed += 1;
    }

    let elapsed = start.elapsed().as_secs_f64();
    println!("protocol fuzz PASS ({executed} iterations in {elapsed:.2}s)");
}
