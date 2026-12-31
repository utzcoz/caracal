use caracal_proto::{
    as_bytes, from_bytes_copy, CtrlClipboardHdr, CtrlDndDropHdr, CTRL_MAX_CLIP_BYTES,
};
use std::io;
use std::mem::size_of;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::time::{Duration, Instant};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_surface,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::CompState;

pub const SUPPORTED_MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "image/png",
    "text/html",
    "text/uri-list",
];

pub const DRAG_MIMES: &[&str] = &[
    "text/uri-list",
    "image/png",
    "text/html",
    "text/plain;charset=utf-8",
    "text/plain",
];

const MAX_DND_MIME_BYTES: usize = 256;
const CLIP_READ_TIMEOUT: Duration = Duration::from_secs(2);
const CLIP_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingReadKind {
    Selection,
    DragOut { window_token: u64 },
}

pub struct ClipboardSelection {
    pub mime: String,
    pub data: Vec<u8>,
}

pub struct DataOfferData {
    pub mime: String,
    pub data: Vec<u8>,
}

pub struct DataSourceData {
    pub mimes: Vec<String>,
}

pub struct BoundDataDevice {
    pub obj_id: ObjectId,
    pub client_id: ClientId,
    pub resource: wl_data_device::WlDataDevice,
}

pub struct PendingClipRead {
    pub fd: RawFd,
    pub mime: String,
    pub serial: u32,
    pub buf: Vec<u8>,
    pub started: Instant,
    pub kind: PendingReadKind,
}

impl Drop for PendingClipRead {
    fn drop(&mut self) {
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }
}

pub struct ClipboardState {
    pub devices: Vec<BoundDataDevice>,
    pub active_source: Option<wl_data_source::WlDataSource>,
    pub active_drag_source: Option<wl_data_source::WlDataSource>,
    pub current_selection: Option<ClipboardSelection>,
    pub pending_reads: Vec<PendingClipRead>,
}

impl ClipboardState {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            active_source: None,
            active_drag_source: None,
            current_selection: None,
            pending_reads: Vec::new(),
        }
    }

    pub fn parse_ctrl_clipboard(payload: &[u8]) -> Option<ClipboardSelection> {
        let hdr = from_bytes_copy::<CtrlClipboardHdr>(payload)?;
        let hdr_len = size_of::<CtrlClipboardHdr>();
        let mime_len = hdr.mime_len as usize;
        let data_len = hdr.data_len as usize;
        if mime_len > CTRL_MAX_CLIP_BYTES as usize || data_len > CTRL_MAX_CLIP_BYTES as usize {
            return None;
        }
        let total = hdr_len.checked_add(mime_len)?.checked_add(data_len)?;
        if total > payload.len() {
            return None;
        }
        let mime_raw = &payload[hdr_len..hdr_len + mime_len];
        let nul = mime_raw
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(mime_raw.len());
        let mime = std::str::from_utf8(&mime_raw[..nul]).ok()?.to_string();
        let data = payload[hdr_len + mime_len..total].to_vec();
        Some(ClipboardSelection { mime, data })
    }

    pub fn encode_ctrl_clipboard(mime: &str, data: &[u8], serial: u32) -> Vec<u8> {
        let mime_bytes = mime.as_bytes();
        let max_total = CTRL_MAX_CLIP_BYTES as usize;
        let hdr_len = size_of::<CtrlClipboardHdr>();
        let capped_mime_len = mime_bytes.len().min(max_total.saturating_sub(hdr_len));
        let max_data_len = max_total
            .saturating_sub(hdr_len)
            .saturating_sub(capped_mime_len);
        let capped_data_len = data.len().min(max_data_len);

        let hdr = CtrlClipboardHdr {
            mime_len: capped_mime_len as u32,
            data_len: capped_data_len as u32,
            serial,
            flags: 0,
        };
        let mut out = Vec::with_capacity(hdr_len + capped_mime_len + capped_data_len);
        out.extend_from_slice(as_bytes(&hdr));
        out.extend_from_slice(&mime_bytes[..capped_mime_len]);
        out.extend_from_slice(&data[..capped_data_len]);
        out
    }

    pub fn pick_mime(offered: &[String]) -> Option<String> {
        for &pref in SUPPORTED_MIMES {
            if offered.iter().any(|m| m == pref) {
                return Some(pref.to_string());
            }
        }
        if offered.iter().any(|m| m == "text/plain") {
            return Some("text/plain".to_string());
        }
        offered.first().cloned()
    }

    pub fn pick_drag_mime(offered: &[String]) -> Option<String> {
        for &pref in DRAG_MIMES {
            if offered.iter().any(|m| m == pref) {
                return Some(pref.to_string());
            }
        }
        offered.first().cloned()
    }

    pub fn encode_ctrl_dnd_out(window_token: u64, mime: &str, data: &[u8]) -> Vec<u8> {
        let mime_bytes = mime.as_bytes();
        let max_total = CTRL_MAX_CLIP_BYTES as usize;
        let hdr_len = size_of::<CtrlDndDropHdr>();
        let max_mime = MAX_DND_MIME_BYTES.min(max_total.saturating_sub(hdr_len));
        let capped_mime_len = mime_bytes.len().min(max_mime);
        let max_data_len = max_total
            .saturating_sub(hdr_len)
            .saturating_sub(capped_mime_len);
        let capped_data_len = data.len().min(max_data_len);
        let hdr = CtrlDndDropHdr {
            window_token,
            x: 0,
            y: 0,
            mime_len: capped_mime_len as u32,
            data_len: capped_data_len as u32,
        };
        let mut out = Vec::with_capacity(hdr_len + capped_mime_len + capped_data_len);
        out.extend_from_slice(as_bytes(&hdr));
        out.extend_from_slice(&mime_bytes[..capped_mime_len]);
        out.extend_from_slice(&data[..capped_data_len]);
        out
    }

    pub fn reap_expired_reads(&mut self) {
        let now = Instant::now();
        let mut expired_drag = false;
        self.pending_reads.retain(|r| {
            let keep = now.duration_since(r.started) < CLIP_READ_TIMEOUT;
            if !keep && matches!(r.kind, PendingReadKind::DragOut { .. }) {
                expired_drag = true;
            }
            keep
        });
        if expired_drag {
            if let Some(src) = self.active_drag_source.take() {
                src.cancelled();
            }
        }
    }

    pub fn next_timeout_ms(&self) -> Option<i32> {
        if self.pending_reads.is_empty() {
            return None;
        }
        let now = Instant::now();
        let mut min_ms = CLIP_READ_TIMEOUT.as_millis() as i32;
        for r in &self.pending_reads {
            let elapsed = now.duration_since(r.started);
            if elapsed >= CLIP_READ_TIMEOUT {
                return Some(0);
            }
            let rem = (CLIP_READ_TIMEOUT - elapsed).as_millis() as i32;
            min_ms = min_ms.min(rem);
        }
        Some(min_ms)
    }

    pub fn send_selection_to_device(
        dh: &DisplayHandle,
        dev: &wl_data_device::WlDataDevice,
        sel: &ClipboardSelection,
    ) {
        let Some(client) = dev.client() else {
            return;
        };
        let offer_data = DataOfferData {
            mime: sel.mime.clone(),
            data: sel.data.clone(),
        };
        let Ok(offer) = client.create_resource::<wl_data_offer::WlDataOffer, _, CompState>(
            dh,
            dev.version(),
            offer_data,
        ) else {
            return;
        };
        dev.data_offer(&offer);
        offer.offer(sel.mime.clone());
        if sel.mime == "text/plain;charset=utf-8" || sel.mime == "text/uri-list" {
            offer.offer("text/plain".to_string());
        }
        dev.selection(Some(&offer));
    }

    pub fn parse_ctrl_dnd_drop(payload: &[u8]) -> Option<(u64, i32, i32, String, Vec<u8>)> {
        let hdr = from_bytes_copy::<CtrlDndDropHdr>(payload)?;
        let hdr_len = size_of::<CtrlDndDropHdr>();
        let mime_len = hdr.mime_len as usize;
        let data_len = hdr.data_len as usize;
        if hdr.window_token == 0 || mime_len > 256 || data_len > CTRL_MAX_CLIP_BYTES as usize {
            return None;
        }
        let total = hdr_len.checked_add(mime_len)?.checked_add(data_len)?;
        if total > payload.len() {
            return None;
        }
        let mime_raw = &payload[hdr_len..hdr_len + mime_len];
        let nul = mime_raw
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(mime_raw.len());
        let mime = std::str::from_utf8(&mime_raw[..nul]).ok()?.to_string();
        let data = payload[hdr_len + mime_len..total].to_vec();
        Some((hdr.window_token, hdr.x, hdr.y, mime, data))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_drop_to_device(
        dh: &DisplayHandle,
        dev: &wl_data_device::WlDataDevice,
        surface: &wl_surface::WlSurface,
        serial: u32,
        x: i32,
        y: i32,
        mime: String,
        data: Vec<u8>,
    ) {
        let Some(client) = dev.client() else {
            return;
        };
        let offer_data = DataOfferData {
            mime: mime.clone(),
            data,
        };
        let Ok(offer) = client.create_resource::<wl_data_offer::WlDataOffer, _, CompState>(
            dh,
            dev.version(),
            offer_data,
        ) else {
            return;
        };
        dev.data_offer(&offer);
        offer.offer(mime);
        if dev.version() >= 3 {
            offer.source_actions(wl_data_device_manager::DndAction::Copy);
            offer.action(wl_data_device_manager::DndAction::Copy);
        }
        dev.enter(serial, surface, x as f64, y as f64, Some(&offer));
        dev.drop();
        dev.leave();
    }
}

pub(crate) fn spawn_fd_writer(fd: OwnedFd, data: Vec<u8>) {
    std::thread::spawn(move || {
        let raw = fd.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(raw, libc::F_GETFL, 0);
            if flags >= 0 {
                let _ = libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        let deadline = Instant::now() + CLIP_WRITE_TIMEOUT;
        let mut off = 0usize;
        while off < data.len() {
            let rc = unsafe { libc::write(raw, data[off..].as_ptr().cast(), data.len() - off) };
            if rc > 0 {
                off += rc as usize;
                continue;
            }
            if rc == 0 {
                break;
            }
            let e = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if e == libc::EINTR {
                continue;
            }
            if e != libc::EAGAIN && e != libc::EWOULDBLOCK {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let rem_ms = deadline
                .duration_since(now)
                .as_millis()
                .clamp(1, i32::MAX as u128) as libc::c_int;
            let mut pfd = libc::pollfd {
                fd: raw,
                events: libc::POLLOUT,
                revents: 0,
            };
            let pr = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
            if pr <= 0
                && (pr == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR))
            {
                break;
            }
            if pr > 0 && (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                break;
            }
        }
        drop(fd);
    });
}

// ---- wl_data_device_manager / wl_data_device / wl_data_source / wl_data_offer ----
impl GlobalDispatch<wl_data_device_manager::WlDataDeviceManager, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_data_device_manager::WlDataDeviceManager>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &wl_data_device_manager::WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                data_init.init(
                    id,
                    std::sync::Mutex::new(DataSourceData { mimes: Vec::new() }),
                );
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let dev = data_init.init(id, ());
                let cid = client.id();
                let is_focused = state
                    .focused_win
                    .and_then(|wid| state.windows.get(&wid))
                    .is_some_and(|w| w.client_id == cid);
                if is_focused {
                    if let Some(sel) = state.clipboard.current_selection.as_ref() {
                        ClipboardState::send_selection_to_device(dh, &dev, sel);
                    }
                }
                state.clipboard.devices.push(BoundDataDevice {
                    obj_id: dev.id(),
                    client_id: cid,
                    resource: dev,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, std::sync::Mutex<DataSourceData>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_data_source::WlDataSource,
        request: wl_data_source::Request,
        data: &std::sync::Mutex<DataSourceData>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_source::Request::Offer { mime_type } = request {
            let mut guard = data.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.mimes.contains(&mime_type) {
                guard.mimes.push(mime_type);
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &wl_data_source::WlDataSource,
        _data: &std::sync::Mutex<DataSourceData>,
    ) {
        if state
            .clipboard
            .active_source
            .as_ref()
            .is_some_and(|s| s.id() == resource.id())
        {
            state.clipboard.active_source = None;
        }
        if state
            .clipboard
            .active_drag_source
            .as_ref()
            .is_some_and(|s| s.id() == resource.id())
        {
            state.clipboard.active_drag_source = None;
        }
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, DataOfferData> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_data_offer::WlDataOffer,
        request: wl_data_offer::Request,
        data: &DataOfferData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_offer::Request::Receive { mime_type, fd } = request {
            let matches = mime_type == data.mime
                || (mime_type == "text/plain" && data.mime == "text/plain;charset=utf-8");
            if matches && !data.data.is_empty() {
                spawn_fd_writer(fd, data.data.clone());
            } else {
                drop(fd);
            }
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_device::Request::StartDrag {
            source,
            origin,
            serial,
            ..
        } = request
        {
            if let Some(prev) = state.clipboard.active_drag_source.take() {
                prev.cancelled();
            }
            let Some(src) = source else {
                return;
            };
            let offered = src
                .data::<std::sync::Mutex<DataSourceData>>()
                .map(|d| d.lock().unwrap_or_else(|e| e.into_inner()).mimes.clone())
                .unwrap_or_default();
            let Some(chosen_mime) = ClipboardState::pick_drag_mime(&offered) else {
                src.cancelled();
                return;
            };
            let origin_id = origin.id();
            let window_token = state
                .windows
                .values()
                .find(|w| w.surface.id() == origin_id && w.token != 0)
                .map(|w| w.token)
                .or_else(|| {
                    state
                        .focused_win
                        .and_then(|wid| state.windows.get(&wid))
                        .map(|w| w.token)
                })
                .unwrap_or(0);
            if window_token == 0 {
                src.cancelled();
                return;
            }
            let mut pipe_fds = [-1 as RawFd; 2];
            if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) }
                != 0
            {
                src.cancelled();
                return;
            }
            let rd_fd = pipe_fds[0];
            let wr_fd = pipe_fds[1];
            if src.version() >= 3 {
                src.action(wl_data_device_manager::DndAction::Copy);
            }
            src.target(Some(chosen_mime.clone()));
            src.send(chosen_mime.clone(), unsafe {
                BorrowedFd::borrow_raw(wr_fd)
            });
            unsafe { libc::close(wr_fd) };
            state.clipboard.active_drag_source = Some(src);
            state.clipboard.pending_reads.push(PendingClipRead {
                fd: rd_fd,
                mime: chosen_mime,
                serial,
                buf: Vec::new(),
                started: Instant::now(),
                kind: PendingReadKind::DragOut { window_token },
            });
            return;
        }
        if let wl_data_device::Request::SetSelection { source, serial } = request {
            let prev = state.clipboard.active_source.take();
            if let Some(prev_src) = prev {
                let same = source.as_ref().is_some_and(|s| s.id() == prev_src.id());
                if !same {
                    prev_src.cancelled();
                }
            }
            let Some(src) = source else {
                state.clipboard.current_selection = None;
                let payload =
                    ClipboardState::encode_ctrl_clipboard("text/plain;charset=utf-8", &[], serial);
                state.send_ctrl_msg(caracal_proto::CTRL_CLIPBOARD_SET, &payload);
                return;
            };
            let offered = src
                .data::<std::sync::Mutex<DataSourceData>>()
                .map(|d| d.lock().unwrap_or_else(|e| e.into_inner()).mimes.clone())
                .unwrap_or_default();
            state.clipboard.active_source = Some(src.clone());

            let Some(chosen_mime) = ClipboardState::pick_mime(&offered) else {
                return;
            };
            let mut pipe_fds = [-1 as RawFd; 2];
            if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) }
                != 0
            {
                return;
            }
            let rd_fd = pipe_fds[0];
            let wr_fd = pipe_fds[1];
            src.send(chosen_mime.clone(), unsafe {
                BorrowedFd::borrow_raw(wr_fd)
            });
            unsafe { libc::close(wr_fd) };

            state.clipboard.pending_reads.push(PendingClipRead {
                fd: rd_fd,
                mime: chosen_mime,
                serial,
                buf: Vec::new(),
                started: Instant::now(),
                kind: PendingReadKind::Selection,
            });
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &wl_data_device::WlDataDevice,
        _data: &(),
    ) {
        let oid = resource.id();
        state.clipboard.devices.retain(|d| d.obj_id != oid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_clipboard_encode_parse_and_capping() {
        let encoded = ClipboardState::encode_ctrl_clipboard("text/plain;charset=utf-8", b"hi", 9);
        let parsed = ClipboardState::parse_ctrl_clipboard(&encoded).unwrap();
        assert_eq!(parsed.mime, "text/plain;charset=utf-8");
        assert_eq!(parsed.data, b"hi");

        // NUL-terminated MIME trimming.
        let hdr = CtrlClipboardHdr {
            mime_len: 12,
            data_len: 3,
            serial: 1,
            flags: 0,
        };
        let mut raw = Vec::new();
        raw.extend_from_slice(as_bytes(&hdr));
        raw.extend_from_slice(b"text/plain\0x");
        raw.extend_from_slice(b"abc");
        let nul_parsed = ClipboardState::parse_ctrl_clipboard(&raw).unwrap();
        assert_eq!(nul_parsed.mime, "text/plain");
        assert_eq!(nul_parsed.data, b"abc");

        // Invalid UTF-8 MIME is rejected.
        let mut bad_utf8 = raw.clone();
        bad_utf8[size_of::<CtrlClipboardHdr>()] = 0xFF;
        assert!(ClipboardState::parse_ctrl_clipboard(&bad_utf8).is_none());

        // Truncated payload and oversized lengths are rejected.
        assert!(ClipboardState::parse_ctrl_clipboard(&encoded[..encoded.len() - 1]).is_none());
        let bad_hdr = CtrlClipboardHdr {
            mime_len: CTRL_MAX_CLIP_BYTES + 1,
            data_len: 0,
            serial: 0,
            flags: 0,
        };
        assert!(ClipboardState::parse_ctrl_clipboard(as_bytes(&bad_hdr)).is_none());

        // Oversized MIME and data are capped cleanly to CTRL_MAX_CLIP_BYTES.
        let big_data = vec![0x42u8; CTRL_MAX_CLIP_BYTES as usize + 500];
        let capped = ClipboardState::encode_ctrl_clipboard("text/plain", &big_data, 2);
        assert_eq!(capped.len(), CTRL_MAX_CLIP_BYTES as usize);
        let capped_parsed = ClipboardState::parse_ctrl_clipboard(&capped).unwrap();
        assert_eq!(capped_parsed.mime, "text/plain");
        assert_eq!(
            capped_parsed.data.len(),
            CTRL_MAX_CLIP_BYTES as usize - size_of::<CtrlClipboardHdr>() - "text/plain".len()
        );
    }

    #[test]
    fn pick_mime_priority_and_pending_read_timeouts() {
        let s = |v: &str| v.to_string();
        assert_eq!(ClipboardState::pick_mime(&[]), None);
        assert_eq!(
            ClipboardState::pick_mime(&[s("application/octet-stream")]),
            Some(s("application/octet-stream"))
        );
        assert_eq!(
            ClipboardState::pick_mime(&[s("custom/x"), s("text/plain")]),
            Some(s("text/plain"))
        );
        assert_eq!(
            ClipboardState::pick_mime(&[s("text/plain"), s("text/uri-list")]),
            Some(s("text/uri-list"))
        );
        assert_eq!(
            ClipboardState::pick_mime(&[s("text/uri-list"), s("image/png")]),
            Some(s("image/png"))
        );
        assert_eq!(
            ClipboardState::pick_mime(&[s("image/png"), s("text/plain;charset=utf-8")]),
            Some(s("text/plain;charset=utf-8"))
        );

        let mut st = ClipboardState::new();
        assert_eq!(st.next_timeout_ms(), None);

        // Dummy fd = -1 so Drop does not close a real descriptor.
        st.pending_reads.push(PendingClipRead {
            fd: -1,
            mime: s("text/plain"),
            serial: 1,
            buf: Vec::new(),
            started: Instant::now() - Duration::from_secs(5),
            kind: PendingReadKind::Selection,
        });
        st.pending_reads.push(PendingClipRead {
            fd: -1,
            mime: s("image/png"),
            serial: 2,
            buf: Vec::new(),
            started: Instant::now(),
            kind: PendingReadKind::Selection,
        });
        assert_eq!(st.next_timeout_ms(), Some(0));
        st.reap_expired_reads();
        assert_eq!(st.pending_reads.len(), 1);
        assert_eq!(st.pending_reads[0].serial, 2);
        assert!(st.next_timeout_ms().is_some_and(|ms| ms > 0));
    }

    #[test]
    fn ctrl_dnd_drop_parsing_and_validation() {
        let hdr = CtrlDndDropHdr {
            window_token: 0x42,
            x: 15,
            y: 30,
            mime_len: 13,
            data_len: 12,
        };
        let mut raw = Vec::new();
        raw.extend_from_slice(as_bytes(&hdr));
        raw.extend_from_slice(b"text/uri-list");
        raw.extend_from_slice(b"file:///a\r\n\0");
        let (tok, x, y, mime, data) = ClipboardState::parse_ctrl_dnd_drop(&raw).unwrap();
        assert_eq!((tok, x, y), (0x42, 15, 30));
        assert_eq!(mime, "text/uri-list");
        assert_eq!(data.len(), 12);

        // Zero token or oversized mime rejected.
        let bad = CtrlDndDropHdr {
            window_token: 0,
            ..hdr
        };
        assert!(ClipboardState::parse_ctrl_dnd_drop(as_bytes(&bad)).is_none());
        let bad_mime = CtrlDndDropHdr {
            mime_len: 300,
            ..hdr
        };
        assert!(ClipboardState::parse_ctrl_dnd_drop(as_bytes(&bad_mime)).is_none());
    }

    #[test]
    fn pick_drag_mime_and_encode_ctrl_dnd_out() {
        let s = |v: &str| v.to_string();
        assert_eq!(ClipboardState::pick_drag_mime(&[]), None);
        assert_eq!(
            ClipboardState::pick_drag_mime(&[
                s("text/plain;charset=utf-8"),
                s("image/png"),
                s("text/uri-list"),
            ]),
            Some(s("text/uri-list"))
        );
        assert_eq!(
            ClipboardState::pick_drag_mime(&[s("text/plain"), s("image/png")]),
            Some(s("image/png"))
        );
        assert_eq!(
            ClipboardState::pick_drag_mime(&[s("application/x-custom")]),
            Some(s("application/x-custom"))
        );

        let encoded = ClipboardState::encode_ctrl_dnd_out(
            0x55,
            "text/uri-list",
            b"file:///home/caracal/a.txt\r\n",
        );
        let (tok, x, y, mime, data) = ClipboardState::parse_ctrl_dnd_drop(&encoded).unwrap();
        assert_eq!((tok, x, y), (0x55, 0, 0));
        assert_eq!(mime, "text/uri-list");
        assert_eq!(data, b"file:///home/caracal/a.txt\r\n");

        let long_mime = "a".repeat(400);
        let big_data = vec![0x7au8; CTRL_MAX_CLIP_BYTES as usize + 128];
        let capped = ClipboardState::encode_ctrl_dnd_out(0x77, &long_mime, &big_data);
        assert_eq!(capped.len(), CTRL_MAX_CLIP_BYTES as usize);
        let (_, _, _, pmime, pdata) = ClipboardState::parse_ctrl_dnd_drop(&capped).unwrap();
        assert_eq!(pmime.len(), MAX_DND_MIME_BYTES);
        assert_eq!(
            pdata.len(),
            CTRL_MAX_CLIP_BYTES as usize - size_of::<CtrlDndDropHdr>() - MAX_DND_MIME_BYTES
        );
    }

    #[test]
    fn spawn_fd_writer_transfers_data_and_handles_early_close() {
        use std::io::Read;
        use std::os::fd::FromRawFd;

        // Normal full transfer.
        let mut fds = [-1 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let mut rd = unsafe { std::fs::File::from_raw_fd(fds[0]) };
        let wr = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        let payload = b"hello-clipboard-writer".to_vec();
        spawn_fd_writer(wr, payload.clone());
        let mut got = Vec::new();
        rd.read_to_end(&mut got).unwrap();
        assert_eq!(got, payload);

        // Early reader close (EPIPE) must exit cleanly without panicking.
        let mut fds2 = [-1 as RawFd; 2];
        assert_eq!(
            unsafe { libc::pipe2(fds2.as_mut_ptr(), libc::O_CLOEXEC) },
            0
        );
        unsafe { libc::close(fds2[0]) };
        let wr2 = unsafe { OwnedFd::from_raw_fd(fds2[1]) };
        spawn_fd_writer(wr2, vec![0xABu8; 256 * 1024]);
        std::thread::sleep(Duration::from_millis(20));
    }
}
