//! Pure-Rust `org.freedesktop.portal.Desktop` D-Bus daemon bridging standard
//! Linux desktop portal calls (`Settings`, `OpenURI`, `Notification`,
//! `FileChooser`, `Print`, `ScreenCast`) to Caracal's host `portal.sock`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::mem::size_of;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use caracal_proto::{
    as_bytes, from_bytes_copy, PortalHdr, CTRL_MAX_CLIP_BYTES, MAGIC_PORTAL, PORTAL_OP_NOTIFY,
    PORTAL_OP_OPEN_FILE, PORTAL_OP_OPEN_URL, PORTAL_OP_PRINT_PDF, PORTAL_OP_SAVE_FILE,
    PORTAL_OP_SCREENCAST_START, PORTAL_OP_SCREENCAST_STOP, PROTO_VERSION,
};

const DBUS_ENDIAN_LE: u8 = b'l';
const DBUS_PROTO_VERSION: u8 = 1;
const DBUS_MSG_METHOD_CALL: u8 = 1;
const DBUS_MSG_METHOD_RETURN: u8 = 2;
const DBUS_MSG_ERROR: u8 = 3;
const DBUS_MSG_SIGNAL: u8 = 4;

const HDR_PATH: u8 = 1;
const HDR_INTERFACE: u8 = 2;
const HDR_MEMBER: u8 = 3;
const HDR_ERROR_NAME: u8 = 4;
const HDR_REPLY_SERIAL: u8 = 5;
const HDR_DESTINATION: u8 = 6;
const HDR_SENDER: u8 = 7;
const HDR_SIGNATURE: u8 = 8;
const HDR_UNIX_FDS: u8 = 9;

const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
#[cfg(test)]
const PORTAL_OBJ_PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const OPEN_URI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const NOTIFY_IFACE: &str = "org.freedesktop.portal.Notification";
const FILE_CHOOSER_IFACE: &str = "org.freedesktop.portal.FileChooser";
const PRINT_IFACE: &str = "org.freedesktop.portal.Print";
const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const MAX_DBUS_MSG_BYTES: usize = 256 * 1024;

const INTROSPECT_XML: &str = concat!(
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" ",
    "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n",
    "<node>\n",
    "  <interface name=\"org.freedesktop.DBus.Peer\">\n",
    "    <method name=\"Ping\"/>\n",
    "    <method name=\"GetMachineId\"><arg type=\"s\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.DBus.Introspectable\">\n",
    "    <method name=\"Introspect\"><arg type=\"s\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.DBus.Properties\">\n",
    "    <method name=\"Get\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method>\n",
    "    <method name=\"GetAll\"><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.Settings\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"Read\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method>\n",
    "    <method name=\"ReadOne\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method>\n",
    "    <method name=\"ReadAll\"><arg type=\"as\" direction=\"in\"/><arg type=\"a{sa{sv}}\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.OpenURI\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"OpenURI\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.Notification\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"AddNotification\"><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/></method>\n",
    "    <method name=\"RemoveNotification\"><arg type=\"s\" direction=\"in\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.FileChooser\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"OpenFile\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "    <method name=\"SaveFile\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.Print\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"PreparePrint\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "    <method name=\"Print\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"h\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "  <interface name=\"org.freedesktop.portal.ScreenCast\">\n",
    "    <property name=\"version\" type=\"u\" access=\"read\"/>\n",
    "    <property name=\"AvailableSourceTypes\" type=\"u\" access=\"read\"/>\n",
    "    <method name=\"CreateSession\"><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "    <method name=\"SelectSources\"><arg type=\"o\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "    <method name=\"Start\"><arg type=\"o\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"o\" direction=\"out\"/></method>\n",
    "  </interface>\n",
    "</node>\n"
);

#[derive(Clone, Debug, PartialEq, Eq)]
enum DbusVal {
    #[cfg_attr(not(test), allow(dead_code))]
    Str(String),
    U32(u32),
    StrArray(Vec<String>),
    Variant(Box<DbusVal>),
    DictStrVar(BTreeMap<String, DbusVal>),
}

impl DbusVal {
    fn sig(&self) -> &'static str {
        match self {
            Self::Str(_) => "s",
            Self::U32(_) => "u",
            Self::StrArray(_) => "as",
            Self::Variant(_) => "v",
            Self::DictStrVar(_) => "a{sv}",
        }
    }
}

struct DbusWriter {
    buf: Vec<u8>,
}

impl DbusWriter {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(128),
        }
    }

    fn align(&mut self, n: usize) {
        let rem = self.buf.len() % n;
        if rem != 0 {
            self.buf.resize(self.buf.len() + (n - rem), 0);
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_u32(&mut self, v: u32) {
        self.align(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_sig(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.write_u8(bytes.len() as u8);
        self.buf.extend_from_slice(bytes);
        self.buf.push(0);
    }

    fn write_str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.write_u32(bytes.len() as u32);
        self.buf.extend_from_slice(bytes);
        self.buf.push(0);
    }

    fn write_val(&mut self, val: &DbusVal) {
        match val {
            DbusVal::Str(s) => self.write_str(s),
            DbusVal::U32(u) => self.write_u32(*u),
            DbusVal::StrArray(items) => {
                self.align(4);
                let len_pos = self.buf.len();
                self.buf.extend_from_slice(&0u32.to_le_bytes());
                let start = self.buf.len();
                for item in items {
                    self.write_str(item);
                }
                let arr_len = (self.buf.len() - start) as u32;
                self.buf[len_pos..len_pos + 4].copy_from_slice(&arr_len.to_le_bytes());
            }
            DbusVal::Variant(inner) => {
                self.write_sig(inner.sig());
                self.write_val(inner);
            }
            DbusVal::DictStrVar(map) => {
                self.align(4);
                let len_pos = self.buf.len();
                self.buf.extend_from_slice(&0u32.to_le_bytes());
                self.align(8);
                let start = self.buf.len();
                for (k, v) in map {
                    self.align(8);
                    self.write_str(k);
                    match v {
                        DbusVal::Variant(_) => self.write_val(v),
                        other => {
                            self.write_sig(other.sig());
                            self.write_val(other);
                        }
                    }
                }
                let arr_len = (self.buf.len() - start) as u32;
                self.buf[len_pos..len_pos + 4].copy_from_slice(&arr_len.to_le_bytes());
            }
        }
    }

    fn write_field_str(&mut self, code: u8, sig: &str, value: &str) {
        self.align(8);
        self.write_u8(code);
        self.write_sig(sig);
        self.write_str(value);
    }

    fn write_field_u32(&mut self, code: u8, value: u32) {
        self.align(8);
        self.write_u8(code);
        self.write_sig("u");
        self.write_u32(value);
    }

    fn write_field_sig(&mut self, code: u8, value: &str) {
        self.align(8);
        self.write_u8(code);
        self.write_sig("g");
        self.write_sig(value);
    }
}

struct DbusReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> DbusReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn align(&mut self, n: usize) -> Option<()> {
        let rem = self.pos % n;
        if rem != 0 {
            self.pos = self.pos.checked_add(n - rem)?;
        }
        (self.pos <= self.buf.len()).then_some(())
    }

    fn read_u8(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_u32(&mut self) -> Option<u32> {
        self.align(4)?;
        let end = self.pos.checked_add(4)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_str(&mut self) -> Option<String> {
        let len = self.read_u32()? as usize;
        let end = self.pos.checked_add(len)?;
        let bytes = self.buf.get(self.pos..end)?;
        let nul = *self.buf.get(end)?;
        if nul != 0 {
            return None;
        }
        self.pos = end + 1;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_sig(&mut self) -> Option<String> {
        let len = self.read_u8()? as usize;
        let end = self.pos.checked_add(len)?;
        let bytes = self.buf.get(self.pos..end)?;
        let nul = *self.buf.get(end)?;
        if nul != 0 {
            return None;
        }
        self.pos = end + 1;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_str_array(&mut self) -> Option<Vec<String>> {
        let arr_len = self.read_u32()? as usize;
        let end = self.pos.checked_add(arr_len)?;
        if end > self.buf.len() {
            return None;
        }
        let mut out = Vec::new();
        while self.pos < end {
            out.push(self.read_str()?);
        }
        Some(out)
    }

    fn read_dict_str_var(&mut self) -> Option<BTreeMap<String, String>> {
        let arr_len = self.read_u32()? as usize;
        self.align(8)?;
        let end = self.pos.checked_add(arr_len)?;
        if end > self.buf.len() {
            return None;
        }
        let mut out = BTreeMap::new();
        while self.pos < end {
            self.align(8)?;
            if self.pos >= end {
                break;
            }
            let key = self.read_str()?;
            let sig = self.read_sig()?;
            if sig == "s" || sig == "o" {
                let val = self.read_str()?;
                out.insert(key, val);
            } else if sig == "u" || sig == "i" || sig == "b" || sig == "h" {
                let _ = self.read_u32()?;
            } else {
                // Stop safely on complex nested variant types after collecting prior keys.
                self.pos = end;
                break;
            }
        }
        self.pos = end;
        Some(out)
    }
}

#[derive(Default, Debug)]
struct DbusMsg {
    msg_type: u8,
    serial: u32,
    path: String,
    interface: String,
    member: String,
    destination: String,
    sender: String,
    reply_serial: Option<u32>,
    signature: String,
    body: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn encode_dbus_msg(
    msg_type: u8,
    serial: u32,
    path: Option<&str>,
    interface: Option<&str>,
    member: Option<&str>,
    error_name: Option<&str>,
    destination: Option<&str>,
    reply_serial: Option<u32>,
    body_sig: &str,
    body: &[u8],
) -> Vec<u8> {
    let mut w = DbusWriter::new();
    w.write_u8(DBUS_ENDIAN_LE);
    w.write_u8(msg_type);
    w.write_u8(0);
    w.write_u8(DBUS_PROTO_VERSION);
    w.write_u32(body.len() as u32);
    w.write_u32(serial);
    let fields_len_pos = w.buf.len();
    w.write_u32(0);
    let fields_start = w.buf.len();
    if let Some(p) = path {
        w.write_field_str(HDR_PATH, "o", p);
    }
    if let Some(i) = interface {
        w.write_field_str(HDR_INTERFACE, "s", i);
    }
    if let Some(m) = member {
        w.write_field_str(HDR_MEMBER, "s", m);
    }
    if let Some(e) = error_name {
        w.write_field_str(HDR_ERROR_NAME, "s", e);
    }
    if let Some(rs) = reply_serial {
        w.write_field_u32(HDR_REPLY_SERIAL, rs);
    }
    if let Some(d) = destination {
        w.write_field_str(HDR_DESTINATION, "s", d);
    }
    if !body_sig.is_empty() {
        w.write_field_sig(HDR_SIGNATURE, body_sig);
    }
    let fields_len = (w.buf.len() - fields_start) as u32;
    w.buf[fields_len_pos..fields_len_pos + 4].copy_from_slice(&fields_len.to_le_bytes());
    w.align(8);
    w.buf.extend_from_slice(body);
    w.buf
}

fn read_dbus_msg<R: Read>(r: &mut R) -> std::io::Result<DbusMsg> {
    let mut fixed = [0u8; 16];
    r.read_exact(&mut fixed)?;
    if fixed[0] != DBUS_ENDIAN_LE || fixed[3] != DBUS_PROTO_VERSION {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "unsupported dbus header",
        ));
    }
    let body_len = u32::from_le_bytes([fixed[4], fixed[5], fixed[6], fixed[7]]) as usize;
    let serial = u32::from_le_bytes([fixed[8], fixed[9], fixed[10], fixed[11]]);
    let fields_len = u32::from_le_bytes([fixed[12], fixed[13], fixed[14], fixed[15]]) as usize;
    let pad = (8 - (fields_len % 8)) % 8;
    let total_extra = fields_len.saturating_add(pad).saturating_add(body_len);
    if total_extra > MAX_DBUS_MSG_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "dbus message too large",
        ));
    }
    let mut fields = vec![0u8; fields_len];
    r.read_exact(&mut fields)?;
    if pad > 0 {
        let mut skip = [0u8; 8];
        r.read_exact(&mut skip[..pad])?;
    }
    let mut body = vec![0u8; body_len];
    r.read_exact(&mut body)?;

    let mut msg = DbusMsg {
        msg_type: fixed[1],
        serial,
        body,
        ..DbusMsg::default()
    };
    let mut fr = DbusReader::new(&fields);
    while fr.pos < fields.len() {
        if fr.align(8).is_none() || fr.pos >= fields.len() {
            break;
        }
        let Some(code) = fr.read_u8() else { break };
        let Some(sig) = fr.read_sig() else { break };
        match code {
            HDR_PATH => msg.path = fr.read_str().unwrap_or_default(),
            HDR_INTERFACE => msg.interface = fr.read_str().unwrap_or_default(),
            HDR_MEMBER => msg.member = fr.read_str().unwrap_or_default(),
            HDR_ERROR_NAME => {
                let _ = fr.read_str();
            }
            HDR_DESTINATION => msg.destination = fr.read_str().unwrap_or_default(),
            HDR_SENDER => msg.sender = fr.read_str().unwrap_or_default(),
            HDR_REPLY_SERIAL => msg.reply_serial = fr.read_u32(),
            HDR_SIGNATURE => msg.signature = fr.read_sig().unwrap_or_default(),
            HDR_UNIX_FDS => {
                let _ = fr.read_u32();
            }
            _ => match sig.as_str() {
                "s" | "o" => {
                    if fr.read_str().is_none() {
                        break;
                    }
                }
                "g" => {
                    if fr.read_sig().is_none() {
                        break;
                    }
                }
                "u" | "i" | "b" | "h" => {
                    if fr.read_u32().is_none() {
                        break;
                    }
                }
                _ => break,
            },
        }
    }
    Ok(msg)
}

fn portal_rpc(sock_path: &str, op: u16, payload: &[u8]) -> Result<String, String> {
    if payload.len() > CTRL_MAX_CLIP_BYTES as usize {
        return Err("payload too large".to_string());
    }
    let mut stream = UnixStream::connect(sock_path).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let hdr = PortalHdr {
        magic: MAGIC_PORTAL,
        version: PROTO_VERSION,
        op,
        payload_len: payload.len() as u32,
        flags: 0,
    };
    stream
        .write_all(as_bytes(&hdr))
        .map_err(|e| e.to_string())?;
    if !payload.is_empty() {
        stream.write_all(payload).map_err(|e| e.to_string())?;
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);

    let mut rhdr_buf = [0u8; size_of::<PortalHdr>()];
    if stream.read_exact(&mut rhdr_buf).is_err() {
        return Ok(String::new());
    }
    let rhdr = from_bytes_copy::<PortalHdr>(&rhdr_buf)
        .filter(|h| h.magic == MAGIC_PORTAL && h.version == PROTO_VERSION)
        .ok_or_else(|| "invalid portal response".to_string())?;
    let mut body = vec![0u8; (rhdr.payload_len as usize).min(CTRL_MAX_CLIP_BYTES as usize)];
    if !body.is_empty() {
        stream.read_exact(&mut body).map_err(|e| e.to_string())?;
    }
    let text = String::from_utf8_lossy(&body).into_owned();
    if rhdr.flags != 0 {
        Err(text)
    } else {
        Ok(text)
    }
}

fn read_color_scheme(xdg_runtime_dir: &str) -> u32 {
    let path = Path::new(xdg_runtime_dir).join("caracal-theme");
    match fs::read_to_string(path).ok().as_deref().map(str::trim) {
        Some("light") => 2,
        Some("dark") => 1,
        _ => 1,
    }
}

fn portal_version_for(iface: &str) -> Option<u32> {
    match iface {
        SETTINGS_IFACE => Some(2),
        OPEN_URI_IFACE => Some(4),
        NOTIFY_IFACE => Some(1),
        FILE_CHOOSER_IFACE => Some(3),
        PRINT_IFACE => Some(3),
        SCREENCAST_IFACE => Some(5),
        _ => None,
    }
}

fn encode_response_signal(
    serial: u32,
    req_path: &str,
    dest: Option<&str>,
    code: u32,
    results: BTreeMap<String, DbusVal>,
) -> Vec<u8> {
    let mut bw = DbusWriter::new();
    bw.write_u32(code);
    bw.write_val(&DbusVal::DictStrVar(results));
    encode_dbus_msg(
        DBUS_MSG_SIGNAL,
        serial,
        Some(req_path),
        Some(REQUEST_IFACE),
        Some("Response"),
        None,
        dest,
        None,
        "ua{sv}",
        &bw.buf,
    )
}

fn encode_obj_reply(serial: u32, reply_serial: u32, dest: Option<&str>, obj_path: &str) -> Vec<u8> {
    let mut bw = DbusWriter::new();
    bw.write_str(obj_path);
    encode_dbus_msg(
        DBUS_MSG_METHOD_RETURN,
        serial,
        None,
        None,
        None,
        None,
        dest,
        Some(reply_serial),
        "o",
        &bw.buf,
    )
}

fn msg_dest(msg: &DbusMsg) -> Option<&str> {
    (!msg.sender.is_empty()).then_some(msg.sender.as_str())
}

struct PortalServer {
    sock_path: String,
    xdg_runtime_dir: String,
    next_serial: u32,
    next_req: u32,
}

impl PortalServer {
    fn new(sock_path: String, xdg_runtime_dir: String) -> Self {
        Self {
            sock_path,
            xdg_runtime_dir,
            next_serial: 10,
            next_req: 1,
        }
    }

    fn alloc_serial(&mut self) -> u32 {
        let s = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        s
    }

    fn alloc_req_path(&mut self) -> String {
        let id = self.next_req;
        self.next_req = self.next_req.wrapping_add(1);
        format!("/org/freedesktop/portal/desktop/request/caracal/{id}")
    }

    fn handle_msg(&mut self, msg: &DbusMsg) -> Vec<Vec<u8>> {
        if msg.msg_type != DBUS_MSG_METHOD_CALL {
            return Vec::new();
        }
        let s = self.alloc_serial();
        let dest = msg_dest(msg);
        match (msg.interface.as_str(), msg.member.as_str()) {
            ("org.freedesktop.DBus.Peer", "Ping") => vec![encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                s,
                None,
                None,
                None,
                None,
                dest,
                Some(msg.serial),
                "",
                &[],
            )],
            ("org.freedesktop.DBus.Peer", "GetMachineId") => {
                let mut bw = DbusWriter::new();
                bw.write_str("0123456789abcdef0123456789abcdef");
                vec![encode_dbus_msg(
                    DBUS_MSG_METHOD_RETURN,
                    s,
                    None,
                    None,
                    None,
                    None,
                    dest,
                    Some(msg.serial),
                    "s",
                    &bw.buf,
                )]
            }
            ("org.freedesktop.DBus.Introspectable", "Introspect") => {
                let mut bw = DbusWriter::new();
                bw.write_str(INTROSPECT_XML);
                vec![encode_dbus_msg(
                    DBUS_MSG_METHOD_RETURN,
                    s,
                    None,
                    None,
                    None,
                    None,
                    dest,
                    Some(msg.serial),
                    "s",
                    &bw.buf,
                )]
            }
            ("org.freedesktop.DBus.Properties", "Get") => self.handle_prop_get(msg, s),
            ("org.freedesktop.DBus.Properties", "GetAll") => self.handle_prop_get_all(msg, s),
            (SETTINGS_IFACE, "Read") | (SETTINGS_IFACE, "ReadOne") => {
                self.handle_settings_read(msg, s)
            }
            (SETTINGS_IFACE, "ReadAll") => self.handle_settings_read_all(msg, s),
            (OPEN_URI_IFACE, "OpenURI") => self.handle_open_uri(msg, s),
            (NOTIFY_IFACE, "AddNotification") => self.handle_notify(msg, s),
            (NOTIFY_IFACE, "RemoveNotification") => vec![encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                s,
                None,
                None,
                None,
                None,
                dest,
                Some(msg.serial),
                "",
                &[],
            )],
            (FILE_CHOOSER_IFACE, "OpenFile") => self.handle_file_chooser(msg, s, false),
            (FILE_CHOOSER_IFACE, "SaveFile") => self.handle_file_chooser(msg, s, true),
            (PRINT_IFACE, "PreparePrint") | (PRINT_IFACE, "Print") => self.handle_print(msg, s),
            (SCREENCAST_IFACE, "CreateSession")
            | (SCREENCAST_IFACE, "SelectSources")
            | (SCREENCAST_IFACE, "Start") => self.handle_screencast(msg, s),
            _ => vec![self.error_reply(
                s,
                msg.serial,
                dest,
                "org.freedesktop.DBus.Error.UnknownMethod",
                "unsupported method",
            )],
        }
    }

    fn error_reply(
        &self,
        serial: u32,
        reply_serial: u32,
        dest: Option<&str>,
        name: &str,
        text: &str,
    ) -> Vec<u8> {
        let mut bw = DbusWriter::new();
        bw.write_str(text);
        encode_dbus_msg(
            DBUS_MSG_ERROR,
            serial,
            None,
            None,
            None,
            Some(name),
            dest,
            Some(reply_serial),
            "s",
            &bw.buf,
        )
    }

    fn handle_prop_get(&self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let iface = r.read_str().unwrap_or_default();
        let prop = r.read_str().unwrap_or_default();
        let dest = msg_dest(msg);
        let val = match (iface.as_str(), prop.as_str()) {
            (i, "version") => portal_version_for(i),
            (SCREENCAST_IFACE, "AvailableSourceTypes") => Some(1),
            _ => None,
        };
        if let Some(v) = val {
            let mut bw = DbusWriter::new();
            bw.write_val(&DbusVal::Variant(Box::new(DbusVal::U32(v))));
            vec![encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                serial,
                None,
                None,
                None,
                None,
                dest,
                Some(msg.serial),
                "v",
                &bw.buf,
            )]
        } else {
            vec![self.error_reply(
                serial,
                msg.serial,
                dest,
                "org.freedesktop.DBus.Error.InvalidArgs",
                "unknown property",
            )]
        }
    }

    fn handle_prop_get_all(&self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let iface = r.read_str().unwrap_or_default();
        let mut map = BTreeMap::new();
        if let Some(v) = portal_version_for(&iface) {
            map.insert("version".to_string(), DbusVal::U32(v));
        }
        if iface == SCREENCAST_IFACE {
            map.insert("AvailableSourceTypes".to_string(), DbusVal::U32(1));
        }
        let mut bw = DbusWriter::new();
        bw.write_val(&DbusVal::DictStrVar(map));
        vec![encode_dbus_msg(
            DBUS_MSG_METHOD_RETURN,
            serial,
            None,
            None,
            None,
            None,
            msg_dest(msg),
            Some(msg.serial),
            "a{sv}",
            &bw.buf,
        )]
    }

    fn handle_settings_read(&self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let ns = r.read_str().unwrap_or_default();
        let key = r.read_str().unwrap_or_default();
        let dest = msg_dest(msg);
        if ns == "org.freedesktop.appearance" && key == "color-scheme" {
            let scheme = read_color_scheme(&self.xdg_runtime_dir);
            let mut bw = DbusWriter::new();
            let inner = if msg.member == "ReadOne" {
                DbusVal::Variant(Box::new(DbusVal::U32(scheme)))
            } else {
                DbusVal::Variant(Box::new(DbusVal::Variant(Box::new(DbusVal::U32(scheme)))))
            };
            bw.write_val(&inner);
            vec![encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                serial,
                None,
                None,
                None,
                None,
                dest,
                Some(msg.serial),
                "v",
                &bw.buf,
            )]
        } else {
            vec![self.error_reply(
                serial,
                msg.serial,
                dest,
                "org.freedesktop.portal.Error.NotFound",
                "setting not found",
            )]
        }
    }

    fn handle_settings_read_all(&self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let namespaces = r.read_str_array().unwrap_or_default();
        let include = namespaces.is_empty()
            || namespaces
                .iter()
                .any(|n| n == "org.freedesktop.appearance" || n == "org.freedesktop.*");
        let mut bw = DbusWriter::new();
        bw.align(4);
        let len_pos = bw.buf.len();
        bw.buf.extend_from_slice(&0u32.to_le_bytes());
        bw.align(8);
        let start = bw.buf.len();
        if include {
            bw.align(8);
            bw.write_str("org.freedesktop.appearance");
            let mut inner = BTreeMap::new();
            inner.insert(
                "color-scheme".to_string(),
                DbusVal::U32(read_color_scheme(&self.xdg_runtime_dir)),
            );
            bw.write_val(&DbusVal::DictStrVar(inner));
        }
        let arr_len = (bw.buf.len() - start) as u32;
        bw.buf[len_pos..len_pos + 4].copy_from_slice(&arr_len.to_le_bytes());
        vec![encode_dbus_msg(
            DBUS_MSG_METHOD_RETURN,
            serial,
            None,
            None,
            None,
            None,
            msg_dest(msg),
            Some(msg.serial),
            "a{sa{sv}}",
            &bw.buf,
        )]
    }

    fn handle_open_uri(&mut self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let _parent = r.read_str().unwrap_or_default();
        let uri = r.read_str().unwrap_or_default();
        let dest = msg_dest(msg);
        let req_path = self.alloc_req_path();
        let ok = portal_rpc(&self.sock_path, PORTAL_OP_OPEN_URL, uri.as_bytes()).is_ok();
        let sig_serial = self.alloc_serial();
        let code = if ok { 0 } else { 1 };
        vec![
            encode_obj_reply(serial, msg.serial, dest, &req_path),
            encode_response_signal(sig_serial, &req_path, dest, code, BTreeMap::new()),
        ]
    }

    fn handle_notify(&self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let id = r.read_str().unwrap_or_default();
        let map = r.read_dict_str_var().unwrap_or_default();
        let title = map.get("title").cloned().unwrap_or(id);
        let body = map.get("body").cloned().unwrap_or_default();
        let payload = format!("{title}\n{body}");
        let _ = portal_rpc(&self.sock_path, PORTAL_OP_NOTIFY, payload.as_bytes());
        vec![encode_dbus_msg(
            DBUS_MSG_METHOD_RETURN,
            serial,
            None,
            None,
            None,
            None,
            msg_dest(msg),
            Some(msg.serial),
            "",
            &[],
        )]
    }

    fn handle_file_chooser(&mut self, msg: &DbusMsg, serial: u32, is_save: bool) -> Vec<Vec<u8>> {
        let mut r = DbusReader::new(&msg.body);
        let _parent = r.read_str().unwrap_or_default();
        let _title = r.read_str().unwrap_or_default();
        let opts = r.read_dict_str_var().unwrap_or_default();
        let dest = msg_dest(msg);
        let req_path = self.alloc_req_path();
        let (op, payload) = if is_save {
            let name = opts.get("current_name").cloned().unwrap_or_default();
            (PORTAL_OP_SAVE_FILE, name)
        } else {
            (PORTAL_OP_OPEN_FILE, "*/*".to_string())
        };
        let (code, mut results) = match portal_rpc(&self.sock_path, op, payload.as_bytes()) {
            Ok(path) if !path.trim().is_empty() => {
                let trimmed = path.trim();
                let uri = if trimmed.starts_with("file://") {
                    trimmed.to_string()
                } else {
                    format!("file://{trimmed}")
                };
                let mut m = BTreeMap::new();
                m.insert("uris".to_string(), DbusVal::StrArray(vec![uri]));
                (0u32, m)
            }
            _ => (1u32, BTreeMap::new()),
        };
        if code != 0 {
            results.clear();
        }
        let sig_serial = self.alloc_serial();
        vec![
            encode_obj_reply(serial, msg.serial, dest, &req_path),
            encode_response_signal(sig_serial, &req_path, dest, code, results),
        ]
    }

    fn handle_print(&mut self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let dest = msg_dest(msg);
        let req_path = self.alloc_req_path();
        let ok = if msg.member == "Print" {
            portal_rpc(&self.sock_path, PORTAL_OP_PRINT_PDF, &[]).is_ok()
        } else {
            true
        };
        let sig_serial = self.alloc_serial();
        vec![
            encode_obj_reply(serial, msg.serial, dest, &req_path),
            encode_response_signal(
                sig_serial,
                &req_path,
                dest,
                if ok { 0 } else { 1 },
                BTreeMap::new(),
            ),
        ]
    }

    fn handle_screencast(&mut self, msg: &DbusMsg, serial: u32) -> Vec<Vec<u8>> {
        let dest = msg_dest(msg);
        let req_path = self.alloc_req_path();
        let code = if msg.member == "Start" {
            if portal_rpc(&self.sock_path, PORTAL_OP_SCREENCAST_START, &[]).is_ok() {
                0
            } else {
                1
            }
        } else {
            if msg.member == "CreateSession" {
                let _ = portal_rpc(&self.sock_path, PORTAL_OP_SCREENCAST_STOP, &[]);
            }
            0
        };
        let sig_serial = self.alloc_serial();
        vec![
            encode_obj_reply(serial, msg.serial, dest, &req_path),
            encode_response_signal(sig_serial, &req_path, dest, code, BTreeMap::new()),
        ]
    }
}

fn dbus_socket_path() -> String {
    if let Ok(addr) = env::var("DBUS_SESSION_BUS_ADDRESS") {
        if let Some(rest) = addr.strip_prefix("unix:path=") {
            let p = rest.split(',').next().unwrap_or(rest).trim();
            if !p.is_empty() {
                return p.to_string();
            }
        }
    }
    let xdg = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".to_string());
    format!("{xdg}/bus")
}

fn sasl_external_handshake(stream: &mut UnixStream) -> std::io::Result<()> {
    let uid = unsafe { libc::getuid() };
    let uid_hex: String = uid
        .to_string()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    stream.write_all(format!("\0AUTH EXTERNAL {uid_hex}\r\n").as_bytes())?;
    stream.flush()?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 512 {
        stream.read_exact(&mut byte)?;
        line.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
    }
    if !line.starts_with(b"OK ") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("dbus auth rejected: {}", String::from_utf8_lossy(&line)),
        ));
    }
    stream.write_all(b"BEGIN\r\n")?;
    stream.flush()
}

fn connect_with_retry(bus_path: &str) -> std::io::Result<UnixStream> {
    let mut last_err = std::io::Error::new(std::io::ErrorKind::NotFound, "bus not ready");
    for _ in 0..40 {
        match UnixStream::connect(bus_path) {
            Ok(s) => return Ok(s),
            Err(e) => {
                last_err = e;
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Err(last_err)
}

fn claim_portal_name(stream: &mut UnixStream) -> std::io::Result<Vec<DbusMsg>> {
    let mut queued = Vec::new();
    let hello = encode_dbus_msg(
        DBUS_MSG_METHOD_CALL,
        1,
        Some("/org/freedesktop/DBus"),
        Some("org.freedesktop.DBus"),
        Some("Hello"),
        None,
        Some("org.freedesktop.DBus"),
        None,
        "",
        &[],
    );
    stream.write_all(&hello)?;
    stream.flush()?;
    loop {
        let reply = read_dbus_msg(stream)?;
        if reply.reply_serial == Some(1) {
            break;
        }
        if reply.msg_type == DBUS_MSG_METHOD_CALL {
            queued.push(reply);
        }
    }

    let mut bw = DbusWriter::new();
    bw.write_str(PORTAL_BUS_NAME);
    bw.write_u32(0x3);
    let req = encode_dbus_msg(
        DBUS_MSG_METHOD_CALL,
        2,
        Some("/org/freedesktop/DBus"),
        Some("org.freedesktop.DBus"),
        Some("RequestName"),
        None,
        Some("org.freedesktop.DBus"),
        None,
        "su",
        &bw.buf,
    );
    stream.write_all(&req)?;
    stream.flush()?;
    loop {
        let reply = read_dbus_msg(stream)?;
        if reply.reply_serial == Some(2) {
            break;
        }
        if reply.msg_type == DBUS_MSG_METHOD_CALL {
            queued.push(reply);
        }
    }
    Ok(queued)
}

macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

fn main() -> ExitCode {
    let bus_path = dbus_socket_path();
    let caps_dir =
        env::var("CARACAL_CAPS_DIR").unwrap_or_else(|_| "/run/caracal-host/caps".to_string());
    let xdg_dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".to_string());
    let sock_path = format!("{caps_dir}/portal.sock");

    let mut stream = match connect_with_retry(&bus_path) {
        Ok(s) => s,
        Err(e) => {
            safe_eprintln!("caracal-xdg-portal: failed to connect {bus_path}: {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = sasl_external_handshake(&mut stream) {
        safe_eprintln!("caracal-xdg-portal: auth failed: {e}");
        return ExitCode::from(1);
    }
    let queued = match claim_portal_name(&mut stream) {
        Ok(q) => q,
        Err(e) => {
            safe_eprintln!("caracal-xdg-portal: failed to claim {PORTAL_BUS_NAME}: {e}");
            return ExitCode::from(1);
        }
    };

    let mut server = PortalServer::new(sock_path, xdg_dir);
    for msg in queued {
        for reply in server.handle_msg(&msg) {
            if stream.write_all(&reply).is_err() {
                return ExitCode::SUCCESS;
            }
        }
        if stream.flush().is_err() {
            return ExitCode::SUCCESS;
        }
    }
    while let Ok(msg) = read_dbus_msg(&mut stream) {
        for reply in server.handle_msg(&msg) {
            if stream.write_all(&reply).is_err() {
                return ExitCode::SUCCESS;
            }
        }
        if stream.flush().is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::unix::net::UnixListener;

    #[test]
    fn dbus_msg_roundtrip_and_alignment() {
        let mut bw = DbusWriter::new();
        bw.write_str("org.freedesktop.appearance");
        bw.write_str("color-scheme");
        let raw = encode_dbus_msg(
            DBUS_MSG_METHOD_CALL,
            42,
            Some(PORTAL_OBJ_PATH),
            Some(SETTINGS_IFACE),
            Some("Read"),
            None,
            Some(PORTAL_BUS_NAME),
            None,
            "ss",
            &bw.buf,
        );
        let msg = read_dbus_msg(&mut Cursor::new(&raw)).expect("decode dbus msg");
        assert_eq!(msg.msg_type, DBUS_MSG_METHOD_CALL);
        assert_eq!(msg.serial, 42);
        assert_eq!(msg.path, PORTAL_OBJ_PATH);
        assert_eq!(msg.interface, SETTINGS_IFACE);
        assert_eq!(msg.member, "Read");
        assert_eq!(msg.destination, PORTAL_BUS_NAME);
        assert_eq!(msg.signature, "ss");
        let mut br = DbusReader::new(&msg.body);
        assert_eq!(br.read_str().as_deref(), Some("org.freedesktop.appearance"));
        assert_eq!(br.read_str().as_deref(), Some("color-scheme"));

        // Verify HDR_SENDER routing and HDR_UNIX_FDS skipping + 1-byte signature encoding.
        let mut fw = DbusWriter::new();
        fw.write_field_str(HDR_PATH, "o", PORTAL_OBJ_PATH);
        fw.write_field_str(HDR_SENDER, "s", ":1.42");
        fw.write_field_u32(HDR_UNIX_FDS, 1);
        fw.write_field_sig(HDR_SIGNATURE, "ss");
        let fields_len = fw.buf.len() as u32;
        fw.align(8);
        let mut frame = vec![DBUS_ENDIAN_LE, DBUS_MSG_METHOD_CALL, 0, DBUS_PROTO_VERSION];
        frame.extend_from_slice(&(bw.buf.len() as u32).to_le_bytes());
        frame.extend_from_slice(&99u32.to_le_bytes());
        frame.extend_from_slice(&fields_len.to_le_bytes());
        frame.extend_from_slice(&fw.buf);
        frame.extend_from_slice(&bw.buf);
        let parsed = read_dbus_msg(&mut Cursor::new(&frame)).expect("decode sender+fds msg");
        assert_eq!(parsed.sender, ":1.42");
        assert_eq!(parsed.signature, "ss");
    }

    #[test]
    fn settings_color_scheme_reads_theme_file() {
        let tmp = env::temp_dir().join(format!("caracal-portal-theme-{}", unsafe {
            libc::getpid()
        }));
        fs::create_dir_all(&tmp).unwrap();
        let theme_file = tmp.join("caracal-theme");
        fs::write(&theme_file, "light\n").unwrap();
        assert_eq!(read_color_scheme(tmp.to_str().unwrap()), 2);
        fs::write(&theme_file, "dark\n").unwrap();
        assert_eq!(read_color_scheme(tmp.to_str().unwrap()), 1);

        let mut srv = PortalServer::new("/nonexistent.sock".into(), tmp.to_str().unwrap().into());
        let mut bw = DbusWriter::new();
        bw.write_str("org.freedesktop.appearance");
        bw.write_str("color-scheme");
        let msg = DbusMsg {
            msg_type: DBUS_MSG_METHOD_CALL,
            serial: 7,
            interface: SETTINGS_IFACE.into(),
            member: "ReadOne".into(),
            sender: ":1.77".into(),
            body: bw.buf,
            ..DbusMsg::default()
        };
        let replies = srv.handle_msg(&msg);
        assert_eq!(replies.len(), 1);
        let rep = read_dbus_msg(&mut Cursor::new(&replies[0])).unwrap();
        assert_eq!(rep.msg_type, DBUS_MSG_METHOD_RETURN);
        assert_eq!(rep.reply_serial, Some(7));
        assert_eq!(rep.destination, ":1.77");
        let mut rr = DbusReader::new(&rep.body);
        assert_eq!(rr.read_sig().as_deref(), Some("u"));
        assert_eq!(rr.read_u32(), Some(1));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn open_uri_notify_and_file_chooser_roundtrip_mock_portal() {
        let tmp =
            env::temp_dir().join(format!("caracal-portal-mock-{}", unsafe { libc::getpid() }));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let sock_path = tmp.join("portal.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let handle = thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..3 {
                let (mut conn, _) = listener.accept().unwrap();
                let mut hbuf = [0u8; size_of::<PortalHdr>()];
                conn.read_exact(&mut hbuf).unwrap();
                let hdr = from_bytes_copy::<PortalHdr>(&hbuf).unwrap();
                let mut body = vec![0u8; hdr.payload_len as usize];
                if !body.is_empty() {
                    conn.read_exact(&mut body).unwrap();
                }
                seen.push((hdr.op, String::from_utf8_lossy(&body).into_owned()));
                let resp_body = if hdr.op == PORTAL_OP_OPEN_FILE {
                    b"/home/caracal/test.txt".as_slice()
                } else {
                    b"".as_slice()
                };
                let rhdr = PortalHdr {
                    magic: MAGIC_PORTAL,
                    version: PROTO_VERSION,
                    op: hdr.op,
                    payload_len: resp_body.len() as u32,
                    flags: 0,
                };
                conn.write_all(as_bytes(&rhdr)).unwrap();
                conn.write_all(resp_body).unwrap();
            }
            seen
        });

        let mut srv = PortalServer::new(
            sock_path.to_str().unwrap().into(),
            tmp.to_str().unwrap().into(),
        );

        // OpenURI
        let mut bw = DbusWriter::new();
        bw.write_str("");
        bw.write_str("https://example.org");
        bw.write_val(&DbusVal::DictStrVar(BTreeMap::new()));
        let r1 = srv.handle_msg(&DbusMsg {
            msg_type: DBUS_MSG_METHOD_CALL,
            serial: 1,
            interface: OPEN_URI_IFACE.into(),
            member: "OpenURI".into(),
            body: bw.buf,
            ..DbusMsg::default()
        });
        assert_eq!(r1.len(), 2);
        let sig1 = read_dbus_msg(&mut Cursor::new(&r1[1])).unwrap();
        assert_eq!(sig1.msg_type, DBUS_MSG_SIGNAL);
        assert_eq!(DbusReader::new(&sig1.body).read_u32(), Some(0));

        // Notification
        let mut nw = DbusWriter::new();
        nw.write_str("n1");
        let mut nm = BTreeMap::new();
        nm.insert("title".to_string(), DbusVal::Str("Hi".into()));
        nm.insert("body".to_string(), DbusVal::Str("Body".into()));
        nw.write_val(&DbusVal::DictStrVar(nm));
        let r2 = srv.handle_msg(&DbusMsg {
            msg_type: DBUS_MSG_METHOD_CALL,
            serial: 2,
            interface: NOTIFY_IFACE.into(),
            member: "AddNotification".into(),
            body: nw.buf,
            ..DbusMsg::default()
        });
        assert_eq!(r2.len(), 1);

        // FileChooser OpenFile
        let mut fw = DbusWriter::new();
        fw.write_str("");
        fw.write_str("Open");
        fw.write_val(&DbusVal::DictStrVar(BTreeMap::new()));
        let r3 = srv.handle_msg(&DbusMsg {
            msg_type: DBUS_MSG_METHOD_CALL,
            serial: 3,
            interface: FILE_CHOOSER_IFACE.into(),
            member: "OpenFile".into(),
            body: fw.buf,
            ..DbusMsg::default()
        });
        assert_eq!(r3.len(), 2);
        let sig3 = read_dbus_msg(&mut Cursor::new(&r3[1])).unwrap();
        assert_eq!(DbusReader::new(&sig3.body).read_u32(), Some(0));

        let seen = handle.join().unwrap();
        assert_eq!(seen[0], (PORTAL_OP_OPEN_URL, "https://example.org".into()));
        assert_eq!(seen[1], (PORTAL_OP_NOTIFY, "Hi\nBody".into()));
        assert_eq!(seen[2].0, PORTAL_OP_OPEN_FILE);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn claim_portal_name_preserves_queued_activation_method_call() {
        let (mut client, mut bus) = UnixStream::pair().expect("socketpair");
        let bus_thread = thread::spawn(move || {
            let hello = read_dbus_msg(&mut bus).expect("read hello");
            assert_eq!(hello.member, "Hello");
            let hello_rep = encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                1,
                None,
                None,
                None,
                None,
                None,
                Some(1),
                "",
                &[],
            );
            bus.write_all(&hello_rep).unwrap();

            let req = read_dbus_msg(&mut bus).expect("read RequestName");
            assert_eq!(req.member, "RequestName");

            let mut bw = DbusWriter::new();
            bw.write_str("org.freedesktop.appearance");
            bw.write_str("color-scheme");
            let mut fw = DbusWriter::new();
            fw.write_field_str(HDR_PATH, "o", PORTAL_OBJ_PATH);
            fw.write_field_str(HDR_INTERFACE, "s", SETTINGS_IFACE);
            fw.write_field_str(HDR_MEMBER, "s", "Read");
            fw.write_field_str(HDR_SENDER, "s", ":1.99");
            fw.write_field_str(HDR_DESTINATION, "s", PORTAL_BUS_NAME);
            fw.write_field_sig(HDR_SIGNATURE, "ss");
            let fields_len = fw.buf.len() as u32;
            fw.align(8);
            let mut queued_call = vec![DBUS_ENDIAN_LE, DBUS_MSG_METHOD_CALL, 0, DBUS_PROTO_VERSION];
            queued_call.extend_from_slice(&(bw.buf.len() as u32).to_le_bytes());
            queued_call.extend_from_slice(&55u32.to_le_bytes());
            queued_call.extend_from_slice(&fields_len.to_le_bytes());
            queued_call.extend_from_slice(&fw.buf);
            queued_call.extend_from_slice(&bw.buf);
            bus.write_all(&queued_call).unwrap();

            let req_rep = encode_dbus_msg(
                DBUS_MSG_METHOD_RETURN,
                2,
                None,
                None,
                None,
                None,
                None,
                Some(2),
                "",
                &[],
            );
            bus.write_all(&req_rep).unwrap();
            bus.flush().unwrap();
        });

        let queued = claim_portal_name(&mut client).expect("claim_portal_name");
        bus_thread.join().unwrap();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].serial, 55);
        assert_eq!(queued[0].member, "Read");

        let mut srv = PortalServer::new("/nonexistent.sock".into(), "/nonexistent".into());
        let replies = srv.handle_msg(&queued[0]);
        assert_eq!(replies.len(), 1);
        let rep = read_dbus_msg(&mut Cursor::new(&replies[0])).unwrap();
        assert_eq!(rep.msg_type, DBUS_MSG_METHOD_RETURN);
        assert_eq!(rep.reply_serial, Some(55));
        assert_eq!(rep.destination, ":1.99");
    }
}
