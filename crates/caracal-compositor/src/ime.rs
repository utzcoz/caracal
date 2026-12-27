use caracal_proto::{
    from_bytes_copy, CtrlImeCommitHdr, CtrlImeDeleteSurrounding, CTRL_MAX_CLIP_BYTES,
};
use std::mem::size_of;
use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3, zwp_text_input_v3,
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::protocol::wl_surface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::CompState;

pub struct TextInputEntry {
    pub obj_id: ObjectId,
    pub client_id: ClientId,
    pub resource: zwp_text_input_v3::ZwpTextInputV3,
    pub entered: bool,
    pub pending_enabled: bool,
    pub enabled: bool,
    pub has_preedit: bool,
    pub cursor_rect: Option<(i32, i32, i32, i32)>,
    pub commit_serial: u32,
}

pub struct ImeState {
    pub inputs: Vec<TextInputEntry>,
}

impl ImeState {
    pub fn new() -> Self {
        Self { inputs: Vec::new() }
    }

    pub fn parse_ctrl_ime_commit(payload: &[u8]) -> Option<String> {
        let hdr = from_bytes_copy::<CtrlImeCommitHdr>(payload)?;
        let hdr_len = size_of::<CtrlImeCommitHdr>();
        let text_len = hdr.text_len as usize;
        if text_len > CTRL_MAX_CLIP_BYTES as usize {
            return None;
        }
        let total = hdr_len.checked_add(text_len)?;
        if total > payload.len() {
            return None;
        }
        let raw = &payload[hdr_len..total];
        let text = String::from_utf8_lossy(raw);
        // Wayland wire strings must not contain interior NUL bytes.
        Some(text.replace('\0', ""))
    }

    pub fn parse_ctrl_ime_preedit(payload: &[u8]) -> Option<(String, i32, i32)> {
        let hdr = from_bytes_copy::<CtrlImeCommitHdr>(payload)?;
        let hdr_len = size_of::<CtrlImeCommitHdr>();
        let text_len = hdr.text_len as usize;
        if text_len > CTRL_MAX_CLIP_BYTES as usize {
            return None;
        }
        let total = hdr_len.checked_add(text_len)?;
        if total > payload.len() {
            return None;
        }
        let raw = &payload[hdr_len..total];
        let text = String::from_utf8_lossy(raw).replace('\0', "");
        let max_len = text.len() as i32;
        let begin = hdr.cursor_pos.clamp(0, max_len);
        let end = (hdr.reserved.min(i32::MAX as u32) as i32).clamp(begin, max_len);
        Some((text, begin, end))
    }

    pub fn parse_ctrl_ime_delete_surrounding(payload: &[u8]) -> Option<(u32, u32)> {
        let body = from_bytes_copy::<CtrlImeDeleteSurrounding>(payload)?;
        if body.before_length > CTRL_MAX_CLIP_BYTES || body.after_length > CTRL_MAX_CLIP_BYTES {
            return None;
        }
        Some((body.before_length, body.after_length))
    }

    pub fn on_focus_change(
        &mut self,
        prev_client: Option<(ClientId, wl_surface::WlSurface)>,
        next_client: Option<(ClientId, wl_surface::WlSurface)>,
    ) {
        if let Some((prev_cid, prev_surf)) = prev_client {
            for ti in &mut self.inputs {
                if ti.client_id == prev_cid && ti.entered {
                    ti.resource.leave(&prev_surf);
                    ti.entered = false;
                    ti.enabled = false;
                    ti.pending_enabled = false;
                    ti.has_preedit = false;
                    ti.cursor_rect = None;
                }
            }
        }
        if let Some((next_cid, next_surf)) = next_client {
            for ti in &mut self.inputs {
                if ti.client_id == next_cid && !ti.entered {
                    ti.resource.enter(&next_surf);
                    ti.entered = true;
                }
            }
        }
    }

    pub fn forward_preedit_string(&mut self, text: &str, cursor_begin: i32, cursor_end: i32) {
        for ti in &mut self.inputs {
            if ti.entered && ti.enabled {
                if text.is_empty() {
                    ti.resource.preedit_string(None, 0, 0);
                    ti.has_preedit = false;
                } else {
                    ti.resource
                        .preedit_string(Some(text.to_string()), cursor_begin, cursor_end);
                    ti.has_preedit = true;
                }
                ti.resource.done(ti.commit_serial);
            }
        }
    }

    pub fn forward_commit_string(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        for ti in &mut self.inputs {
            if ti.entered && ti.enabled {
                if ti.has_preedit {
                    ti.resource.preedit_string(None, 0, 0);
                    ti.has_preedit = false;
                }
                ti.resource.commit_string(Some(text.to_string()));
                ti.resource.done(ti.commit_serial);
            }
        }
    }

    pub fn forward_delete_surrounding(&mut self, before_bytes: u32, after_bytes: u32) {
        if before_bytes == 0 && after_bytes == 0 {
            return;
        }
        for ti in &mut self.inputs {
            if ti.entered && ti.enabled {
                ti.resource
                    .delete_surrounding_text(before_bytes, after_bytes);
                ti.resource.done(ti.commit_serial);
            }
        }
    }
}

impl GlobalDispatch<zwp_text_input_manager_v3::ZwpTextInputManagerV3, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zwp_text_input_manager_v3::ZwpTextInputManagerV3, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
            let ti = data_init.init(id, ());
            let cid = client.id();
            let focus_surf = state.focused_win.and_then(|wid| {
                state
                    .windows
                    .get(&wid)
                    .filter(|w| w.client_id == cid)
                    .map(|w| w.surface.clone())
            });
            let entered = if let Some(surf) = focus_surf {
                ti.enter(&surf);
                true
            } else {
                false
            };
            state.ime.inputs.push(TextInputEntry {
                obj_id: ti.id(),
                client_id: cid,
                resource: ti,
                entered,
                pending_enabled: false,
                enabled: false,
                has_preedit: false,
                cursor_rect: None,
                commit_serial: 0,
            });
        }
    }
}

impl Dispatch<zwp_text_input_v3::ZwpTextInputV3, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &zwp_text_input_v3::ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let oid = resource.id();
        let Some(entry) = state.ime.inputs.iter_mut().find(|t| t.obj_id == oid) else {
            return;
        };
        match request {
            zwp_text_input_v3::Request::Enable => {
                entry.pending_enabled = true;
            }
            zwp_text_input_v3::Request::Disable => {
                entry.pending_enabled = false;
            }
            zwp_text_input_v3::Request::SetCursorRectangle {
                x,
                y,
                width,
                height,
            } => {
                entry.cursor_rect = Some((x, y, width, height));
            }
            zwp_text_input_v3::Request::Commit => {
                entry.enabled = entry.pending_enabled;
                entry.commit_serial = entry.commit_serial.wrapping_add(1);
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_text_input_v3::ZwpTextInputV3,
        _data: &(),
    ) {
        let oid = resource.id();
        state.ime.inputs.retain(|t| t.obj_id != oid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caracal_proto::as_bytes;

    fn encode_ime(text: &[u8]) -> Vec<u8> {
        let hdr = CtrlImeCommitHdr {
            text_len: text.len() as u32,
            cursor_pos: text.len() as i32,
            flags: 0,
            reserved: 0,
        };
        let mut out = Vec::with_capacity(size_of::<CtrlImeCommitHdr>() + text.len());
        out.extend_from_slice(as_bytes(&hdr));
        out.extend_from_slice(text);
        out
    }

    #[test]
    fn parse_ctrl_ime_commit_utf8_and_bounds() {
        assert_eq!(
            ImeState::parse_ctrl_ime_commit(&encode_ime(b"hello")),
            Some("hello".to_string())
        );
        assert_eq!(
            ImeState::parse_ctrl_ime_commit(&encode_ime("日本語🚀".as_bytes())),
            Some("日本語🚀".to_string())
        );
        assert_eq!(
            ImeState::parse_ctrl_ime_commit(&encode_ime(b"ab\0cd\0")),
            Some("abcd".to_string())
        );
        assert_eq!(
            ImeState::parse_ctrl_ime_commit(&encode_ime(b"")),
            Some(String::new())
        );
        // Invalid UTF-8 is decoded lossily instead of panicking.
        let lossy = ImeState::parse_ctrl_ime_commit(&encode_ime(&[b'a', 0xFF, b'b'])).unwrap();
        assert_eq!(lossy, "a\u{FFFD}b");

        // Short header -> None.
        assert_eq!(ImeState::parse_ctrl_ime_commit(&[0u8; 4]), None);

        // Truncated payload -> None.
        let mut trunc = encode_ime(b"abcdef");
        trunc.pop();
        assert_eq!(ImeState::parse_ctrl_ime_commit(&trunc), None);

        // Oversized text_len -> None.
        let too_big = CtrlImeCommitHdr {
            text_len: CTRL_MAX_CLIP_BYTES + 1,
            cursor_pos: 0,
            flags: 0,
            reserved: 0,
        };
        assert_eq!(ImeState::parse_ctrl_ime_commit(as_bytes(&too_big)), None);
    }

    #[test]
    fn parse_ctrl_ime_preedit_and_delete_surrounding() {
        let cjk = "中文测试".as_bytes();
        let hdr = CtrlImeCommitHdr {
            text_len: cjk.len() as u32,
            cursor_pos: 6,
            flags: 1,
            reserved: 99,
        };
        let mut buf = Vec::with_capacity(size_of::<CtrlImeCommitHdr>() + cjk.len());
        buf.extend_from_slice(as_bytes(&hdr));
        buf.extend_from_slice(cjk);
        assert_eq!(
            ImeState::parse_ctrl_ime_preedit(&buf),
            Some(("中文测试".to_string(), 6, cjk.len() as i32))
        );

        let clear = encode_ime(b"");
        assert_eq!(
            ImeState::parse_ctrl_ime_preedit(&clear),
            Some((String::new(), 0, 0))
        );

        let del = CtrlImeDeleteSurrounding {
            before_length: 3,
            after_length: 1,
            flags: 0,
            reserved: 0,
        };
        assert_eq!(
            ImeState::parse_ctrl_ime_delete_surrounding(as_bytes(&del)),
            Some((3, 1))
        );
        let bad_del = CtrlImeDeleteSurrounding {
            before_length: CTRL_MAX_CLIP_BYTES + 1,
            after_length: 0,
            flags: 0,
            reserved: 0,
        };
        assert_eq!(
            ImeState::parse_ctrl_ime_delete_surrounding(as_bytes(&bad_del)),
            None
        );
    }
}
