use caracal_proto::check_peercred;
use std::collections::HashMap;
use std::ffi::CString;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;

const XWAYLAND_BIN: &str = "/usr/bin/Xwayland";
const X11_IME_SOCK_NAME: &str = "x11-ime.sock";

const X11_OP_CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
const X11_OP_DESTROY_WINDOW: u8 = 4;
const X11_OP_MAP_WINDOW: u8 = 8;
const X11_OP_CONFIGURE_WINDOW: u8 = 12;
const X11_OP_INTERN_ATOM: u8 = 16;
const X11_OP_GET_PROPERTY: u8 = 20;
const X11_OP_SEND_EVENT: u8 = 25;
const X11_OP_SET_INPUT_FOCUS: u8 = 42;
const X11_OP_QUERY_EXTENSION: u8 = 98;

const X11_REPLY: u8 = 1;
const X11_EV_DESTROY_NOTIFY: u8 = 17;
const X11_EV_MAP_REQUEST: u8 = 20;
const X11_EV_CONFIGURE_REQUEST: u8 = 23;
const X11_EV_CLIENT_MESSAGE: u8 = 33;

const X11_XA_WM_NAME: u32 = 39;
const X11_CW_EVENT_MASK: u32 = 0x0000_0800;
const X11_SUBSTRUCTURE_REDIRECT_MASK: u32 = 0x0010_0000;
const X11_SUBSTRUCTURE_NOTIFY_MASK: u32 = 0x0008_0000;
const X11_COMPOSITE_REDIRECT_MANUAL: u8 = 1;
const X11_REVERT_TO_POINTER_ROOT: u8 = 1;
const X11_CFG_SIZE_MASK: u16 = 0x000C;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XwmEvent {
    SurfaceLinked { surface_id: u32, xwin: u32 },
    TitleChanged { surface_id: u32, title: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingReply {
    AtomWlSurfaceId,
    AtomWmProtocols,
    AtomWmDelete,
    AtomNetWmName,
    AtomUtf8String,
    ExtComposite,
    Title { xwin: u32, is_net_wm_name: bool },
}

fn pad4(n: usize) -> usize {
    (4 - (n % 4)) % 4
}

fn encode_string_req(opcode: u8, data1: u8, name: &[u8]) -> Vec<u8> {
    let pad = pad4(name.len());
    let total = 8 + name.len() + pad;
    let mut out = vec![0u8; total];
    out[0] = opcode;
    out[1] = data1;
    out[2..4].copy_from_slice(&((total / 4) as u16).to_le_bytes());
    out[4..6].copy_from_slice(&(name.len() as u16).to_le_bytes());
    out[8..8 + name.len()].copy_from_slice(name);
    out
}

fn encode_intern_atom(name: &str) -> Vec<u8> {
    encode_string_req(X11_OP_INTERN_ATOM, 0, name.as_bytes())
}

fn encode_query_extension(name: &str) -> Vec<u8> {
    encode_string_req(X11_OP_QUERY_EXTENSION, 0, name.as_bytes())
}

fn encode_change_event_mask(window: u32, event_mask: u32) -> Vec<u8> {
    let mut out = [0u8; 16];
    out[0] = X11_OP_CHANGE_WINDOW_ATTRIBUTES;
    out[2..4].copy_from_slice(&4u16.to_le_bytes());
    out[4..8].copy_from_slice(&window.to_le_bytes());
    out[8..12].copy_from_slice(&X11_CW_EVENT_MASK.to_le_bytes());
    out[12..16].copy_from_slice(&event_mask.to_le_bytes());
    out.to_vec()
}

fn encode_composite_query_version(major_opcode: u8) -> Vec<u8> {
    let mut out = [0u8; 12];
    out[0] = major_opcode;
    out[1] = 0;
    out[2..4].copy_from_slice(&3u16.to_le_bytes());
    out[4..8].copy_from_slice(&0u32.to_le_bytes());
    out[8..12].copy_from_slice(&4u32.to_le_bytes());
    out.to_vec()
}

fn encode_composite_redirect_subwindows(major_opcode: u8, root: u32) -> Vec<u8> {
    let mut out = [0u8; 12];
    out[0] = major_opcode;
    out[1] = 2;
    out[2..4].copy_from_slice(&3u16.to_le_bytes());
    out[4..8].copy_from_slice(&root.to_le_bytes());
    out[8] = X11_COMPOSITE_REDIRECT_MANUAL;
    out.to_vec()
}

fn encode_map_window(xwin: u32) -> Vec<u8> {
    let mut out = [0u8; 8];
    out[0] = X11_OP_MAP_WINDOW;
    out[2..4].copy_from_slice(&2u16.to_le_bytes());
    out[4..8].copy_from_slice(&xwin.to_le_bytes());
    out.to_vec()
}

fn encode_set_input_focus(xwin: u32) -> Vec<u8> {
    let mut out = [0u8; 12];
    out[0] = X11_OP_SET_INPUT_FOCUS;
    out[1] = X11_REVERT_TO_POINTER_ROOT;
    out[2..4].copy_from_slice(&3u16.to_le_bytes());
    out[4..8].copy_from_slice(&xwin.to_le_bytes());
    out.to_vec()
}

fn encode_destroy_window(xwin: u32) -> Vec<u8> {
    let mut out = [0u8; 8];
    out[0] = X11_OP_DESTROY_WINDOW;
    out[2..4].copy_from_slice(&2u16.to_le_bytes());
    out[4..8].copy_from_slice(&xwin.to_le_bytes());
    out.to_vec()
}

fn encode_configure_window(xwin: u32, mask: u16, values: &[u32]) -> Vec<u8> {
    let len_words = 3 + values.len();
    let mut out = Vec::with_capacity(len_words * 4);
    out.push(X11_OP_CONFIGURE_WINDOW);
    out.push(0);
    out.extend_from_slice(&(len_words as u16).to_le_bytes());
    out.extend_from_slice(&xwin.to_le_bytes());
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_get_property(xwin: u32, property: u32) -> Vec<u8> {
    let mut out = [0u8; 24];
    out[0] = X11_OP_GET_PROPERTY;
    out[2..4].copy_from_slice(&6u16.to_le_bytes());
    out[4..8].copy_from_slice(&xwin.to_le_bytes());
    out[8..12].copy_from_slice(&property.to_le_bytes());
    out[20..24].copy_from_slice(&256u32.to_le_bytes());
    out.to_vec()
}

fn encode_wm_delete_event(xwin: u32, wm_protocols: u32, wm_delete: u32) -> Vec<u8> {
    let mut out = [0u8; 44];
    out[0] = X11_OP_SEND_EVENT;
    out[1] = 0;
    out[2..4].copy_from_slice(&11u16.to_le_bytes());
    out[4..8].copy_from_slice(&xwin.to_le_bytes());
    // Embedded 32-byte ClientMessage event
    out[12] = X11_EV_CLIENT_MESSAGE;
    out[13] = 32;
    out[16..20].copy_from_slice(&xwin.to_le_bytes());
    out[20..24].copy_from_slice(&wm_protocols.to_le_bytes());
    out[24..28].copy_from_slice(&wm_delete.to_le_bytes());
    out.to_vec()
}

fn parse_x11_setup_root_window(buf: &[u8]) -> Result<Option<(usize, u32)>, ()> {
    if buf.len() < 8 {
        return Ok(None);
    }
    if buf[0] != 1 {
        return Err(());
    }
    let extra_words = u16::from_le_bytes([buf[6], buf[7]]) as usize;
    let total = 8 + extra_words * 4;
    if buf.len() < total {
        return Ok(None);
    }
    if total < 40 {
        return Err(());
    }
    let vendor_len = u16::from_le_bytes([buf[24], buf[25]]) as usize;
    let num_formats = buf[29] as usize;
    let vendor_pad = (vendor_len + 3) & !3;
    let screen_off = 40 + vendor_pad + num_formats * 8;
    if screen_off + 4 > total {
        return Err(());
    }
    let root = u32::from_le_bytes(buf[screen_off..screen_off + 4].try_into().unwrap());
    Ok(Some((total, root)))
}

fn set_cloexec(fd: RawFd, enabled: bool) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD, 0);
        if flags >= 0 {
            let next = if enabled {
                flags | libc::FD_CLOEXEC
            } else {
                flags & !libc::FD_CLOEXEC
            };
            let _ = libc::fcntl(fd, libc::F_SETFD, next);
        }
    }
}

struct XwaylandWm {
    fd: RawFd,
    setup_done: bool,
    root_window: u32,
    next_seq: u16,
    in_buf: Vec<u8>,
    out_buf: Vec<u8>,
    pending_replies: HashMap<u16, PendingReply>,
    wl_surface_id_atom: u32,
    wm_protocols_atom: u32,
    wm_delete_atom: u32,
    net_wm_name_atom: u32,
    utf8_string_atom: u32,
    surface_to_xwin: HashMap<u32, u32>,
    xwin_to_surface: HashMap<u32, u32>,
    xwin_titles: HashMap<u32, String>,
}

impl XwaylandWm {
    fn new(fd: RawFd) -> Self {
        let mut wm = Self {
            fd,
            setup_done: false,
            root_window: 0,
            next_seq: 1,
            in_buf: Vec::with_capacity(4096),
            out_buf: Vec::with_capacity(4096),
            pending_replies: HashMap::new(),
            wl_surface_id_atom: 0,
            wm_protocols_atom: 0,
            wm_delete_atom: 0,
            net_wm_name_atom: 0,
            utf8_string_atom: 0,
            surface_to_xwin: HashMap::new(),
            xwin_to_surface: HashMap::new(),
            xwin_titles: HashMap::new(),
        };
        // Little-endian X11.0 client connection setup without auth.
        wm.out_buf
            .extend_from_slice(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        wm.flush();
        wm
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
        self.pending_replies.clear();
    }

    fn send_req(&mut self, bytes: &[u8], expect: Option<PendingReply>) {
        if self.fd < 0 {
            return;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if let Some(kind) = expect {
            self.pending_replies.insert(seq, kind);
        }
        self.out_buf.extend_from_slice(bytes);
    }

    fn flush(&mut self) {
        while self.fd >= 0 && !self.out_buf.is_empty() {
            let n = unsafe {
                libc::send(
                    self.fd,
                    self.out_buf.as_ptr().cast(),
                    self.out_buf.len(),
                    libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                )
            };
            if n > 0 {
                self.out_buf.drain(..n as usize);
            } else if n < 0 {
                let e = last_errno();
                if e == libc::EINTR {
                    continue;
                }
                if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                    break;
                }
                self.close();
                break;
            } else {
                self.close();
                break;
            }
        }
    }

    fn send_init_requests(&mut self) {
        for (name, kind) in [
            ("WL_SURFACE_ID", PendingReply::AtomWlSurfaceId),
            ("WM_PROTOCOLS", PendingReply::AtomWmProtocols),
            ("WM_DELETE_WINDOW", PendingReply::AtomWmDelete),
            ("_NET_WM_NAME", PendingReply::AtomNetWmName),
            ("UTF8_STRING", PendingReply::AtomUtf8String),
        ] {
            let req = encode_intern_atom(name);
            self.send_req(&req, Some(kind));
        }
        let comp_req = encode_query_extension("Composite");
        self.send_req(&comp_req, Some(PendingReply::ExtComposite));
        let mask_req = encode_change_event_mask(
            self.root_window,
            X11_SUBSTRUCTURE_REDIRECT_MASK | X11_SUBSTRUCTURE_NOTIFY_MASK,
        );
        self.send_req(&mask_req, None);
        self.flush();
    }

    fn query_title(&mut self, xwin: u32) {
        if self.net_wm_name_atom != 0 {
            let req = encode_get_property(xwin, self.net_wm_name_atom);
            self.send_req(
                &req,
                Some(PendingReply::Title {
                    xwin,
                    is_net_wm_name: true,
                }),
            );
        }
        let req = encode_get_property(xwin, X11_XA_WM_NAME);
        self.send_req(
            &req,
            Some(PendingReply::Title {
                xwin,
                is_net_wm_name: false,
            }),
        );
    }

    fn poll(&mut self) -> Vec<XwmEvent> {
        let mut events = Vec::new();
        if self.fd < 0 {
            return events;
        }
        self.flush();
        if self.fd < 0 {
            return events;
        }

        let mut tmp = [0u8; 4096];
        loop {
            let n = unsafe {
                libc::recv(
                    self.fd,
                    tmp.as_mut_ptr().cast(),
                    tmp.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n > 0 {
                self.in_buf.extend_from_slice(&tmp[..n as usize]);
            } else if n == 0 {
                self.close();
                return events;
            } else {
                let e = last_errno();
                if e == libc::EINTR {
                    continue;
                }
                if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                    break;
                }
                self.close();
                return events;
            }
        }

        if !self.setup_done {
            match parse_x11_setup_root_window(&self.in_buf) {
                Ok(Some((consumed, root))) => {
                    self.in_buf.drain(..consumed);
                    self.root_window = root;
                    self.setup_done = true;
                    self.send_init_requests();
                }
                Ok(None) => return events,
                Err(()) => {
                    safe_eprintln!("caracal-compositor: Xwayland WM setup failed");
                    self.close();
                    return events;
                }
            }
        }

        while self.in_buf.len() >= 32 {
            let pkt_type = self.in_buf[0];
            if pkt_type == X11_REPLY {
                let extra_words =
                    u32::from_le_bytes(self.in_buf[4..8].try_into().unwrap()) as usize;
                let total = match extra_words.checked_mul(4).and_then(|v| v.checked_add(32)) {
                    Some(t) => t,
                    None => {
                        self.close();
                        return events;
                    }
                };
                if self.in_buf.len() < total {
                    break;
                }
                let pkt = self.in_buf.drain(..total).collect::<Vec<u8>>();
                self.handle_reply(&pkt, &mut events);
            } else {
                let ev = self.in_buf.drain(..32).collect::<Vec<u8>>();
                if pkt_type != 0 {
                    self.handle_event(&ev, &mut events);
                }
            }
        }

        self.flush();
        events
    }

    fn handle_reply(&mut self, pkt: &[u8], events: &mut Vec<XwmEvent>) {
        let seq = u16::from_le_bytes([pkt[2], pkt[3]]);
        let Some(kind) = self.pending_replies.remove(&seq) else {
            return;
        };
        match kind {
            PendingReply::AtomWlSurfaceId => {
                self.wl_surface_id_atom = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
            }
            PendingReply::AtomWmProtocols => {
                self.wm_protocols_atom = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
            }
            PendingReply::AtomWmDelete => {
                self.wm_delete_atom = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
            }
            PendingReply::AtomNetWmName => {
                self.net_wm_name_atom = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
            }
            PendingReply::AtomUtf8String => {
                self.utf8_string_atom = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
            }
            PendingReply::ExtComposite => {
                let present = pkt[8];
                let major_opcode = pkt[9];
                if present != 0 {
                    let qv = encode_composite_query_version(major_opcode);
                    self.send_req(&qv, None);
                    let redir =
                        encode_composite_redirect_subwindows(major_opcode, self.root_window);
                    self.send_req(&redir, None);
                }
            }
            PendingReply::Title {
                xwin,
                is_net_wm_name,
            } => {
                if pkt[1] == 8 && pkt.len() >= 32 {
                    let nbytes = u32::from_le_bytes(pkt[16..20].try_into().unwrap()) as usize;
                    let avail = pkt.len() - 32;
                    let slice = &pkt[32..32 + nbytes.min(avail)];
                    let title = String::from_utf8_lossy(slice)
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                    if !title.is_empty()
                        && (is_net_wm_name || !self.xwin_titles.contains_key(&xwin))
                    {
                        self.xwin_titles.insert(xwin, title.clone());
                        if let Some(&surface_id) = self.xwin_to_surface.get(&xwin) {
                            events.push(XwmEvent::TitleChanged { surface_id, title });
                        }
                    }
                }
            }
        }
    }

    fn handle_event(&mut self, ev: &[u8], events: &mut Vec<XwmEvent>) {
        match ev[0] & 0x7F {
            X11_EV_MAP_REQUEST => {
                let xwin = u32::from_le_bytes(ev[8..12].try_into().unwrap());
                let map_req = encode_map_window(xwin);
                self.send_req(&map_req, None);
                let focus_req = encode_set_input_focus(xwin);
                self.send_req(&focus_req, None);
                self.query_title(xwin);
            }
            X11_EV_CONFIGURE_REQUEST => {
                let xwin = u32::from_le_bytes(ev[8..12].try_into().unwrap());
                let x = i16::from_le_bytes([ev[16], ev[17]]) as i32 as u32;
                let y = i16::from_le_bytes([ev[18], ev[19]]) as i32 as u32;
                let w = u32::from(u16::from_le_bytes([ev[20], ev[21]]).max(1));
                let h = u32::from(u16::from_le_bytes([ev[22], ev[23]]).max(1));
                let bw = u32::from(u16::from_le_bytes([ev[24], ev[25]]));
                let mask = u16::from_le_bytes([ev[26], ev[27]]) & 0x001F;
                if mask != 0 {
                    let mut vals = Vec::with_capacity(5);
                    if (mask & 0x0001) != 0 {
                        vals.push(x);
                    }
                    if (mask & 0x0002) != 0 {
                        vals.push(y);
                    }
                    if (mask & 0x0004) != 0 {
                        vals.push(w);
                    }
                    if (mask & 0x0008) != 0 {
                        vals.push(h);
                    }
                    if (mask & 0x0010) != 0 {
                        vals.push(bw);
                    }
                    let cfg_req = encode_configure_window(xwin, mask, &vals);
                    self.send_req(&cfg_req, None);
                }
            }
            X11_EV_CLIENT_MESSAGE => {
                let xwin = u32::from_le_bytes(ev[4..8].try_into().unwrap());
                let atom = u32::from_le_bytes(ev[8..12].try_into().unwrap());
                if self.wl_surface_id_atom != 0 && atom == self.wl_surface_id_atom {
                    let surface_id = u32::from_le_bytes(ev[12..16].try_into().unwrap());
                    self.surface_to_xwin.insert(surface_id, xwin);
                    self.xwin_to_surface.insert(xwin, surface_id);
                    events.push(XwmEvent::SurfaceLinked { surface_id, xwin });
                    if let Some(title) = self.xwin_titles.get(&xwin).cloned() {
                        events.push(XwmEvent::TitleChanged { surface_id, title });
                    }
                }
            }
            X11_EV_DESTROY_NOTIFY => {
                let xwin = u32::from_le_bytes(ev[8..12].try_into().unwrap());
                if let Some(surface_id) = self.xwin_to_surface.remove(&xwin) {
                    self.surface_to_xwin.remove(&surface_id);
                }
                self.xwin_titles.remove(&xwin);
            }
            _ => {}
        }
    }

    fn title_for_surface(&self, surface_id: u32) -> Option<&str> {
        let xwin = self.surface_to_xwin.get(&surface_id)?;
        self.xwin_titles.get(xwin).map(String::as_str)
    }

    fn configure_window_size(&mut self, surface_id: u32, w: u32, h: u32) {
        let Some(&xwin) = self.surface_to_xwin.get(&surface_id) else {
            return;
        };
        let req = encode_configure_window(xwin, X11_CFG_SIZE_MASK, &[w.max(1), h.max(1)]);
        self.send_req(&req, None);
        self.flush();
    }

    #[allow(dead_code)]
    fn close_window(&mut self, surface_id: u32) {
        let Some(&xwin) = self.surface_to_xwin.get(&surface_id) else {
            return;
        };
        let req = if self.wm_protocols_atom != 0 && self.wm_delete_atom != 0 {
            encode_wm_delete_event(xwin, self.wm_protocols_atom, self.wm_delete_atom)
        } else {
            encode_destroy_window(xwin)
        };
        self.send_req(&req, None);
        self.flush();
    }
}

impl Drop for XwaylandWm {
    fn drop(&mut self) {
        self.close();
    }
}

fn last_errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn set_nonblock(fd: RawFd) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

fn bind_unix_listener(path: &str) -> Result<RawFd, i32> {
    let bytes = path.as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(-libc::ENAMETOOLONG);
    }
    let cpath = CString::new(path).map_err(|_| -libc::EINVAL)?;
    unsafe {
        libc::unlink(cpath.as_ptr());
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, &b) in bytes.iter().enumerate() {
        addr.sun_path[i] = b as libc::c_char;
    }

    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(-last_errno());
    }
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        let e = -last_errno();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    unsafe {
        libc::chmod(cpath.as_ptr(), 0o600);
    }
    if unsafe { libc::listen(fd, 8) } != 0 {
        let e = -last_errno();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    Ok(fd)
}

fn write_nonblock_all(fd: RawFd, data: &[u8]) -> Result<(), ()> {
    let mut off = 0usize;
    while off < data.len() {
        let rc = unsafe {
            libc::send(
                fd,
                data[off..].as_ptr().cast(),
                data.len() - off,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if rc < 0 {
            let e = last_errno();
            if e == libc::EINTR {
                continue;
            }
            return Err(());
        }
        if rc == 0 {
            return Err(());
        }
        off += rc as usize;
    }
    Ok(())
}

/// Optional rootless Xwayland process manager and X11 IME helper bridge socket.
///
/// Connected helper clients on `$CARACAL_HOST_DIR/x11-ime.sock` receive framed
/// committed UTF-8 strings: `[len_le: u32][utf8_bytes]`.
pub struct XwaylandManager {
    child: Option<Child>,
    wm: Option<XwaylandWm>,
    ime_sock_path: String,
    ime_listen_fd: RawFd,
    ime_clients: Vec<RawFd>,
}

impl XwaylandManager {
    pub fn start(host_dir: &str, wayland_display: &str) -> Self {
        let ime_sock_path = format!("{host_dir}/{X11_IME_SOCK_NAME}");
        let ime_listen_fd = match bind_unix_listener(&ime_sock_path) {
            Ok(fd) => fd,
            Err(e) => {
                safe_eprintln!(
                    "caracal-compositor: warning: failed to bind {ime_sock_path} (err={e})"
                );
                -1
            }
        };

        let want_xwayland = std::env::var("CARACAL_XWAYLAND").is_ok_and(|v| v == "1");
        let (child, wm) = if want_xwayland {
            Self::try_spawn_xwayland(wayland_display)
        } else {
            (None, None)
        };

        Self {
            child,
            wm,
            ime_sock_path,
            ime_listen_fd,
            ime_clients: Vec::new(),
        }
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    pub fn wm_fd(&self) -> RawFd {
        self.wm.as_ref().map_or(-1, |wm| wm.fd)
    }

    pub fn has_wm_pending_write(&self) -> bool {
        self.wm.as_ref().is_some_and(|wm| !wm.out_buf.is_empty())
    }

    pub fn poll_wm(&mut self) -> Vec<XwmEvent> {
        self.wm.as_mut().map_or_else(Vec::new, XwaylandWm::poll)
    }

    pub fn title_for_surface(&self, surface_id: u32) -> Option<&str> {
        self.wm
            .as_ref()
            .and_then(|wm| wm.title_for_surface(surface_id))
    }

    pub fn configure_window_size(&mut self, surface_id: u32, w: u32, h: u32) {
        if let Some(wm) = self.wm.as_mut() {
            wm.configure_window_size(surface_id, w, h);
        }
    }

    #[allow(dead_code)]
    pub fn close_window(&mut self, surface_id: u32) {
        if let Some(wm) = self.wm.as_mut() {
            wm.close_window(surface_id);
        }
    }

    fn should_use_xwayland_shm(glamor_env: Option<&str>, virtio_icd_exists: bool) -> bool {
        glamor_env != Some("1") && !virtio_icd_exists
    }

    fn build_xwayland_args(display_num: &str, wm_fd: &str, use_shm: bool) -> Vec<String> {
        let mut args = vec![
            display_num.to_string(),
            "-rootless".to_string(),
            "-noreset".to_string(),
        ];
        if use_shm {
            args.push("-shm".to_string());
        }
        args.push("-wm".to_string());
        args.push(wm_fd.to_string());
        args
    }

    fn try_spawn_xwayland(wayland_display: &str) -> (Option<Child>, Option<XwaylandWm>) {
        if !Path::new(XWAYLAND_BIN).exists() {
            safe_eprintln!(
                "caracal-compositor: CARACAL_XWAYLAND=1 set but {XWAYLAND_BIN} not found"
            );
            return (None, None);
        }
        let _ = std::fs::create_dir_all("/tmp/.X11-unix");
        let display_num = std::env::var("CARACAL_X11_DISPLAY").unwrap_or_else(|_| ":1".to_string());
        if let Some(num) = display_num.strip_prefix(':') {
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                let _ = std::fs::remove_file(format!("/tmp/.X{num}-lock"));
                let _ = std::fs::remove_file(format!("/tmp/.X11-unix/X{num}"));
            }
        }
        let mut fds = [-1 as RawFd; 2];
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) } != 0 {
            safe_eprintln!("caracal-compositor: failed to create Xwayland WM socketpair");
            return (None, None);
        }
        let wm_fd = fds[0];
        let xw_wm_fd = fds[1];
        set_nonblock(wm_fd);
        set_cloexec(wm_fd, true);
        set_cloexec(xw_wm_fd, false);
        let xw_wm_arg = xw_wm_fd.to_string();
        let glamor_env = std::env::var("CARACAL_XWAYLAND_GLAMOR").ok();
        let virtio_icd = Path::new("/usr/share/vulkan/icd.d/virtio_icd.json").exists();
        let use_shm = Self::should_use_xwayland_shm(glamor_env.as_deref(), virtio_icd);
        let args = Self::build_xwayland_args(&display_num, &xw_wm_arg, use_shm);

        let res = Command::new(XWAYLAND_BIN)
            .args(&args)
            .env("WAYLAND_DISPLAY", wayland_display)
            .env("TMPDIR", "/tmp")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn();
        unsafe {
            libc::close(xw_wm_fd);
        }
        match res {
            Ok(child) => {
                safe_eprintln!(
                    "caracal-compositor: started rootless Xwayland {display_num} pid={}",
                    child.id()
                );
                (Some(child), Some(XwaylandWm::new(wm_fd)))
            }
            Err(e) => {
                unsafe {
                    libc::close(wm_fd);
                }
                safe_eprintln!("caracal-compositor: failed to spawn {XWAYLAND_BIN}: {e}");
                (None, None)
            }
        }
    }

    pub fn ime_listen_fd(&self) -> RawFd {
        self.ime_listen_fd
    }

    pub fn ime_clients(&self) -> &[RawFd] {
        &self.ime_clients
    }

    pub fn accept_ime_clients(&mut self) {
        if self.ime_listen_fd < 0 {
            return;
        }
        let euid = unsafe { libc::geteuid() };
        loop {
            let cfd = unsafe {
                libc::accept4(
                    self.ime_listen_fd,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                )
            };
            if cfd < 0 {
                let e = last_errno();
                if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                    break;
                }
                if e == libc::EINTR {
                    continue;
                }
                break;
            }
            if check_peercred(cfd, euid).is_err() {
                unsafe { libc::close(cfd) };
                continue;
            }
            set_nonblock(cfd);
            self.ime_clients.push(cfd);
        }
    }

    pub fn handle_ime_client_event(&mut self, fd: RawFd, revents: i16) {
        let mut disconnect = (revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0;
        if !disconnect && (revents & libc::POLLIN) != 0 {
            let mut tmp = [0u8; 256];
            let n =
                unsafe { libc::recv(fd, tmp.as_mut_ptr().cast(), tmp.len(), libc::MSG_DONTWAIT) };
            if n == 0 {
                disconnect = true;
            } else if n < 0 {
                let e = last_errno();
                if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                    disconnect = true;
                }
            }
        }
        if disconnect {
            self.ime_clients.retain(|&c| c != fd);
            unsafe { libc::close(fd) };
        }
    }

    pub fn forward_ime_commit(&mut self, text: &str) {
        if self.ime_clients.is_empty() || text.is_empty() {
            return;
        }
        let bytes = text.as_bytes();
        let len_u32 = bytes.len().min(u32::MAX as usize) as u32;
        let len_hdr = len_u32.to_le_bytes();
        let mut frame = Vec::with_capacity(4 + bytes.len());
        frame.extend_from_slice(&len_hdr);
        frame.extend_from_slice(&bytes[..len_u32 as usize]);

        let mut i = 0;
        while i < self.ime_clients.len() {
            let fd = self.ime_clients[i];
            if write_nonblock_all(fd, &frame).is_err() {
                self.ime_clients.swap_remove(i);
                unsafe { libc::close(fd) };
            } else {
                i += 1;
            }
        }
    }
}

impl Drop for XwaylandManager {
    fn drop(&mut self) {
        self.wm.take();
        for fd in self.ime_clients.drain(..) {
            unsafe { libc::close(fd) };
        }
        if self.ime_listen_fd >= 0 {
            unsafe { libc::close(self.ime_listen_fd) };
            self.ime_listen_fd = -1;
            let _ = std::fs::remove_file(&self.ime_sock_path);
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn x11_ime_socket_lifecycle_and_framing() {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("caracal-xw-{}-{ns}", unsafe { libc::getpid() }));
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join(X11_IME_SOCK_NAME);

        {
            let mut mgr = XwaylandManager::start(dir.to_str().unwrap(), "wayland-test");
            assert!(mgr.ime_listen_fd() >= 0);
            let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);

            let mut client = UnixStream::connect(&sock_path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            mgr.accept_ime_clients();
            assert_eq!(mgr.ime_clients().len(), 1);

            // Empty text must emit nothing.
            mgr.forward_ime_commit("");
            mgr.forward_ime_commit("café");

            let mut len_buf = [0u8; 4];
            client.read_exact(&mut len_buf).unwrap();
            let len = u32::from_le_bytes(len_buf) as usize;
            let mut payload = vec![0u8; len];
            client.read_exact(&mut payload).unwrap();
            assert_eq!(payload, "café".as_bytes());

            let cfd = mgr.ime_clients()[0];
            mgr.handle_ime_client_event(cfd, libc::POLLHUP);
            assert!(mgr.ime_clients().is_empty());
        }

        assert!(!sock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn x11_wm_wire_encoding_and_setup_parsing() {
        let mut setup = vec![0u8; 40 + 8 + 8 + 4];
        setup[0] = 1;
        let extra_words = ((setup.len() - 8) / 4) as u16;
        setup[6..8].copy_from_slice(&extra_words.to_le_bytes());
        setup[24..26].copy_from_slice(&5u16.to_le_bytes()); // vendor len 5 -> padded to 8
        setup[29] = 1; // 1 pixmap format -> 8 bytes
        let root_off = 40 + 8 + 8;
        setup[root_off..root_off + 4].copy_from_slice(&0x0000_03ABu32.to_le_bytes());
        assert_eq!(parse_x11_setup_root_window(&setup[..4]), Ok(None));
        assert_eq!(
            parse_x11_setup_root_window(&setup),
            Ok(Some((setup.len(), 0x0000_03AB)))
        );

        let atom_req = encode_intern_atom("WL_SURFACE_ID");
        assert_eq!(atom_req[0], X11_OP_INTERN_ATOM);
        assert_eq!(atom_req.len(), 24);
        assert_eq!(u16::from_le_bytes([atom_req[2], atom_req[3]]), 6);
        assert_eq!(u16::from_le_bytes([atom_req[4], atom_req[5]]), 13);

        let ext_req = encode_query_extension("Composite");
        assert_eq!(ext_req[0], X11_OP_QUERY_EXTENSION);
        assert_eq!(ext_req.len(), 20);
        assert_eq!(u16::from_le_bytes([ext_req[2], ext_req[3]]), 5);
        assert_eq!(u16::from_le_bytes([ext_req[4], ext_req[5]]), 9);

        let redir = encode_composite_redirect_subwindows(142, 0x3AB);
        assert_eq!(redir.len(), 12);
        assert_eq!(redir[0], 142);
        assert_eq!(redir[1], 2);
        assert_eq!(u32::from_le_bytes(redir[4..8].try_into().unwrap()), 0x3AB);
        assert_eq!(redir[8], X11_COMPOSITE_REDIRECT_MANUAL);

        let cfg = encode_configure_window(0x1234, X11_CFG_SIZE_MASK, &[800, 600]);
        assert_eq!(cfg.len(), 20);
        assert_eq!(cfg[0], X11_OP_CONFIGURE_WINDOW);
        assert_eq!(u16::from_le_bytes([cfg[2], cfg[3]]), 5);
        assert_eq!(u32::from_le_bytes(cfg[4..8].try_into().unwrap()), 0x1234);
        assert_eq!(u16::from_le_bytes([cfg[8], cfg[9]]), X11_CFG_SIZE_MASK);
        assert_eq!(u32::from_le_bytes(cfg[12..16].try_into().unwrap()), 800);
        assert_eq!(u32::from_le_bytes(cfg[16..20].try_into().unwrap()), 600);
    }

    #[test]
    fn xwayland_shm_selection_and_args() {
        assert!(XwaylandManager::should_use_xwayland_shm(None, false));
        assert!(XwaylandManager::should_use_xwayland_shm(Some("0"), false));
        assert!(!XwaylandManager::should_use_xwayland_shm(Some("1"), false));
        assert!(!XwaylandManager::should_use_xwayland_shm(None, true));
        assert_eq!(
            XwaylandManager::build_xwayland_args(":1", "7", true),
            vec![":1", "-rootless", "-noreset", "-shm", "-wm", "7"]
        );
        assert_eq!(
            XwaylandManager::build_xwayland_args(":1", "7", false),
            vec![":1", "-rootless", "-noreset", "-wm", "7"]
        );
    }
}
