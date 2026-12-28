use std::io::{self, Read, Write};

pub const FRAME_MAGIC: u32 = 0x4156_4631; // "AVF1"
pub const FRAME_VERSION: u32 = 1;
pub const MAX_FIELD_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_COLLECTION_COUNT: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnRequest {
    pub rootfs_path: String,
    pub working_dir: String,
    pub fake_root: bool,
    pub anon_exec: bool,
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
    pub bind_mounts: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecResponse {
    pub exit_code: i32,
    pub output: String,
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        if len > self.remaining() {
            return Err(format!(
                "truncated frame: need {len} bytes, have {}",
                self.remaining()
            ));
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.buf[start..self.pos])
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32_be(&mut self) -> Result<u32, String> {
        let raw = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn read_i32_be(&mut self) -> Result<i32, String> {
        let raw = self.read_bytes(4)?;
        Ok(i32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn read_count(&mut self, label: &str) -> Result<usize, String> {
        let count = self.read_u32_be()? as usize;
        if count > MAX_COLLECTION_COUNT {
            return Err(format!("invalid {label} count: {count}"));
        }
        Ok(count)
    }

    fn read_string(&mut self) -> Result<String, String> {
        let len = self.read_u32_be()? as usize;
        if len > MAX_FIELD_BYTES {
            return Err(format!("invalid string length: {len}"));
        }
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_owned())
            .map_err(|e| format!("invalid UTF-8 string: {e}"))
    }
}

fn write_string(out: &mut Vec<u8>, value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.len() > MAX_FIELD_BYTES {
        return Err(format!("field exceeds max length: {}", bytes.len()));
    }
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn read_header(cursor: &mut Cursor<'_>) -> Result<(), String> {
    let magic = cursor.read_u32_be()?;
    if magic != FRAME_MAGIC {
        return Err(format!("invalid AVF frame magic: 0x{magic:08x}"));
    }
    let version = cursor.read_u32_be()?;
    if version != FRAME_VERSION {
        return Err(format!("unsupported AVF frame version: {version}"));
    }
    Ok(())
}

#[allow(dead_code)]
pub fn encode_exec_request(req: &SpawnRequest) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    out.extend_from_slice(&FRAME_MAGIC.to_be_bytes());
    out.extend_from_slice(&FRAME_VERSION.to_be_bytes());
    write_string(&mut out, &req.rootfs_path)?;
    write_string(&mut out, &req.working_dir)?;
    out.push(u8::from(req.fake_root));
    out.push(u8::from(req.anon_exec));
    if req.command.len() > MAX_COLLECTION_COUNT
        || req.env.len() > MAX_COLLECTION_COUNT
        || req.bind_mounts.len() > MAX_COLLECTION_COUNT
    {
        return Err(String::from("collection count exceeds protocol limit"));
    }
    out.extend_from_slice(&(req.command.len() as u32).to_be_bytes());
    for arg in &req.command {
        write_string(&mut out, arg)?;
    }
    out.extend_from_slice(&(req.env.len() as u32).to_be_bytes());
    for (k, v) in &req.env {
        write_string(&mut out, k)?;
        write_string(&mut out, v)?;
    }
    out.extend_from_slice(&(req.bind_mounts.len() as u32).to_be_bytes());
    for (host, guest) in &req.bind_mounts {
        write_string(&mut out, host)?;
        write_string(&mut out, guest)?;
    }
    Ok(out)
}

pub fn decode_exec_request(bytes: &[u8]) -> Result<SpawnRequest, String> {
    let mut cur = Cursor::new(bytes);
    read_header(&mut cur)?;
    let rootfs_path = cur.read_string()?;
    let working_dir = cur.read_string()?;
    let fake_root = cur.read_u8()? != 0;
    let anon_exec = cur.read_u8()? != 0;
    let cmd_count = cur.read_count("command")?;
    let mut command = Vec::with_capacity(cmd_count);
    for _ in 0..cmd_count {
        command.push(cur.read_string()?);
    }
    let env_count = cur.read_count("env")?;
    let mut env = Vec::with_capacity(env_count);
    for _ in 0..env_count {
        env.push((cur.read_string()?, cur.read_string()?));
    }
    let mount_count = cur.read_count("bindMounts")?;
    let mut bind_mounts = Vec::with_capacity(mount_count);
    for _ in 0..mount_count {
        bind_mounts.push((cur.read_string()?, cur.read_string()?));
    }
    if cur.remaining() != 0 {
        return Err(format!("unexpected trailing bytes: {}", cur.remaining()));
    }
    Ok(SpawnRequest {
        rootfs_path,
        working_dir,
        fake_root,
        anon_exec,
        command,
        env,
        bind_mounts,
    })
}

pub fn encode_exec_result(resp: &ExecResponse) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(16 + resp.output.len());
    out.extend_from_slice(&FRAME_MAGIC.to_be_bytes());
    out.extend_from_slice(&FRAME_VERSION.to_be_bytes());
    out.extend_from_slice(&resp.exit_code.to_be_bytes());
    write_string(&mut out, &resp.output)?;
    Ok(out)
}

#[allow(dead_code)]
pub fn decode_exec_result(bytes: &[u8]) -> Result<ExecResponse, String> {
    let mut cur = Cursor::new(bytes);
    read_header(&mut cur)?;
    let exit_code = cur.read_i32_be()?;
    let output = cur.read_string()?;
    if cur.remaining() != 0 {
        return Err(format!("unexpected trailing bytes: {}", cur.remaining()));
    }
    Ok(ExecResponse { exit_code, output })
}

pub fn read_framed<R: Read>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let frame_len = u32::from_be_bytes(len_buf) as usize;
    if frame_len == 0 || frame_len > MAX_FIELD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid AVF wire frame length: {frame_len}"),
        ));
    }
    let mut payload = vec![0u8; frame_len];
    reader.read_exact(&mut payload)?;
    Ok(payload)
}

pub fn write_framed<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.is_empty() || payload.len() > MAX_FIELD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid AVF wire frame payload length: {}", payload.len()),
        ));
    }
    let len_be = (payload.len() as u32).to_be_bytes();
    writer.write_all(&len_be)?;
    writer.write_all(payload)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_response_roundtrip() {
        let req = SpawnRequest {
            rootfs_path: String::from("/rootfs"),
            working_dir: String::from("/home/caracal"),
            fake_root: true,
            anon_exec: false,
            command: vec![
                String::from("/bin/sh"),
                String::from("-c"),
                String::from("echo hi"),
            ],
            env: vec![(String::from("FOO"), String::from("bar"))],
            bind_mounts: vec![(String::from("/host"), String::from("/guest"))],
        };
        let encoded = encode_exec_request(&req).unwrap();
        let decoded = decode_exec_request(&encoded).unwrap();
        assert_eq!(decoded, req);

        let resp = ExecResponse {
            exit_code: 42,
            output: String::from("hello\n"),
        };
        let enc_resp = encode_exec_result(&resp).unwrap();
        let dec_resp = decode_exec_result(&enc_resp).unwrap();
        assert_eq!(dec_resp, resp);
    }

    #[test]
    fn golden_wire_format_matches_kotlin_codec() {
        let req = SpawnRequest {
            rootfs_path: String::from("/r"),
            working_dir: String::from("/"),
            fake_root: true,
            anon_exec: false,
            command: vec![String::from("id")],
            env: Vec::new(),
            bind_mounts: Vec::new(),
        };
        let bytes = encode_exec_request(&req).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&0x4156_4631u32.to_be_bytes());
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(&2u32.to_be_bytes());
        expected.extend_from_slice(b"/r");
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(b"/");
        expected.push(1); // fakeRoot = true
        expected.push(0); // anonExec = false
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(&2u32.to_be_bytes());
        expected.extend_from_slice(b"id");
        expected.extend_from_slice(&0u32.to_be_bytes()); // env count
        expected.extend_from_slice(&0u32.to_be_bytes()); // bindMounts count
        assert_eq!(bytes, expected);
    }

    #[test]
    fn rejects_bad_magic_version_truncation_trailing_and_oversized_counts() {
        let resp = ExecResponse {
            exit_code: 0,
            output: String::from("ok"),
        };
        let valid = encode_exec_result(&resp).unwrap();

        let mut bad_magic = valid.clone();
        bad_magic[0] = 0xFF;
        assert!(decode_exec_result(&bad_magic).is_err());

        let mut bad_ver = valid.clone();
        bad_ver[7] = 2;
        assert!(decode_exec_result(&bad_ver).is_err());

        assert!(decode_exec_result(&valid[..valid.len() - 1]).is_err());

        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(decode_exec_result(&trailing).is_err());

        let mut bad_count = Vec::new();
        bad_count.extend_from_slice(&FRAME_MAGIC.to_be_bytes());
        bad_count.extend_from_slice(&FRAME_VERSION.to_be_bytes());
        bad_count.extend_from_slice(&0u32.to_be_bytes()); // rootfs
        bad_count.extend_from_slice(&0u32.to_be_bytes()); // cwd
        bad_count.push(0);
        bad_count.push(0);
        bad_count.extend_from_slice(&((MAX_COLLECTION_COUNT as u32) + 1).to_be_bytes());
        assert!(decode_exec_request(&bad_count).is_err());
    }

    #[test]
    fn framed_io_roundtrip_and_limits() {
        let mut wire = Vec::new();
        write_framed(&mut wire, b"abc").unwrap();
        let got = read_framed(&mut wire.as_slice()).unwrap();
        assert_eq!(got, b"abc");

        let zero_len = 0u32.to_be_bytes();
        assert!(read_framed(&mut zero_len.as_slice()).is_err());

        let too_big = ((MAX_FIELD_BYTES as u32) + 1).to_be_bytes();
        assert!(read_framed(&mut too_big.as_slice()).is_err());
    }
}
