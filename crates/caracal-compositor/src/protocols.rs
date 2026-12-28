use std::os::fd::BorrowedFd;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1,
    zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::server::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::activation::v1::server::{xdg_activation_token_v1, xdg_activation_v1};
use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use wayland_protocols::xdg::shell::server::xdg_positioner;
use wayland_protocols::xdg::toplevel_icon::v1::server::{
    xdg_toplevel_icon_manager_v1, xdg_toplevel_icon_v1,
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::clipboard::{
    ClipboardSelection, ClipboardState, DataOfferData, DataSourceData, PendingClipRead,
};
use crate::{copy_shm_rect, CompState, ShmBufferData};
use caracal_proto::{
    as_bytes, CtrlCursorShape, CtrlPointerLock, CtrlWindowIconHdr, CTRL_CURSOR_SHAPE,
    CTRL_MAX_ICON_DIM, CTRL_POINTER_LOCK, CTRL_WINDOW_ICON, POINTER_LOCK_CONFINED,
    POINTER_LOCK_LOCKED, POINTER_LOCK_UNLOCKED,
};
use std::sync::Arc;

#[derive(Copy, Clone, Debug, Default)]
pub struct PositionerState {
    pub width: i32,
    pub height: i32,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_w: i32,
    pub anchor_h: i32,
    pub anchor: u32,
    pub gravity: u32,
    pub constraint_adj: u32,
    pub offset_x: i32,
    pub offset_y: i32,
}

fn anchor_point(pos: &PositionerState) -> (i32, i32) {
    let ax = match pos.anchor {
        a if a == xdg_positioner::Anchor::Left as u32
            || a == xdg_positioner::Anchor::TopLeft as u32
            || a == xdg_positioner::Anchor::BottomLeft as u32 =>
        {
            pos.anchor_x
        }
        a if a == xdg_positioner::Anchor::Right as u32
            || a == xdg_positioner::Anchor::TopRight as u32
            || a == xdg_positioner::Anchor::BottomRight as u32 =>
        {
            pos.anchor_x.saturating_add(pos.anchor_w)
        }
        _ => pos.anchor_x.saturating_add(pos.anchor_w / 2),
    };
    let ay = match pos.anchor {
        a if a == xdg_positioner::Anchor::Top as u32
            || a == xdg_positioner::Anchor::TopLeft as u32
            || a == xdg_positioner::Anchor::TopRight as u32 =>
        {
            pos.anchor_y
        }
        a if a == xdg_positioner::Anchor::Bottom as u32
            || a == xdg_positioner::Anchor::BottomLeft as u32
            || a == xdg_positioner::Anchor::BottomRight as u32 =>
        {
            pos.anchor_y.saturating_add(pos.anchor_h)
        }
        _ => pos.anchor_y.saturating_add(pos.anchor_h / 2),
    };
    (ax, ay)
}

fn apply_gravity(ax: i32, ay: i32, w: i32, h: i32, gravity: u32) -> (i32, i32) {
    let x = match gravity {
        g if g == xdg_positioner::Gravity::Left as u32
            || g == xdg_positioner::Gravity::TopLeft as u32
            || g == xdg_positioner::Gravity::BottomLeft as u32 =>
        {
            ax.saturating_sub(w)
        }
        g if g == xdg_positioner::Gravity::Right as u32
            || g == xdg_positioner::Gravity::TopRight as u32
            || g == xdg_positioner::Gravity::BottomRight as u32 =>
        {
            ax
        }
        _ => ax.saturating_sub(w / 2),
    };
    let y = match gravity {
        g if g == xdg_positioner::Gravity::Top as u32
            || g == xdg_positioner::Gravity::TopLeft as u32
            || g == xdg_positioner::Gravity::TopRight as u32 =>
        {
            ay.saturating_sub(h)
        }
        g if g == xdg_positioner::Gravity::Bottom as u32
            || g == xdg_positioner::Gravity::BottomLeft as u32
            || g == xdg_positioner::Gravity::BottomRight as u32 =>
        {
            ay
        }
        _ => ay.saturating_sub(h / 2),
    };
    (x, y)
}

pub fn compute_popup_rect(
    pos: &PositionerState,
    parent_w: i32,
    parent_h: i32,
) -> (i32, i32, i32, i32) {
    let w = pos.width.max(1);
    let h = pos.height.max(1);
    let (ax, ay) = anchor_point(pos);
    let (gx, gy) = apply_gravity(ax, ay, w, h, pos.gravity);
    let mut x = gx.saturating_add(pos.offset_x);
    let mut y = gy.saturating_add(pos.offset_y);

    let adj = pos.constraint_adj;
    let flip_x = (adj & xdg_positioner::ConstraintAdjustment::FlipX.bits()) != 0;
    let flip_y = (adj & xdg_positioner::ConstraintAdjustment::FlipY.bits()) != 0;
    let slide_x = (adj & xdg_positioner::ConstraintAdjustment::SlideX.bits()) != 0;
    let slide_y = (adj & xdg_positioner::ConstraintAdjustment::SlideY.bits()) != 0;

    if parent_w > 0 && flip_x && (x < 0 || x.saturating_add(w) > parent_w) {
        let flipped_x = pos.anchor_x.saturating_sub(w).saturating_add(pos.offset_x);
        if flipped_x >= 0 && flipped_x.saturating_add(w) <= parent_w {
            x = flipped_x;
        }
    }
    if parent_h > 0 && flip_y && (y < 0 || y.saturating_add(h) > parent_h) {
        let flipped_y = pos.anchor_y.saturating_sub(h).saturating_add(pos.offset_y);
        if flipped_y >= 0 && flipped_y.saturating_add(h) <= parent_h {
            y = flipped_y;
        }
    }
    if parent_w > 0 && slide_x {
        let max_x = (parent_w - w).max(0);
        x = x.clamp(0, max_x);
    }
    if parent_h > 0 && slide_y {
        let max_y = (parent_h - h).max(0);
        y = y.clamp(0, max_y);
    }
    (x, y, w, h)
}

pub fn fractional_scale_120(scale_fixed16: u32) -> u32 {
    if scale_fixed16 == 0 {
        return 120;
    }
    (((scale_fixed16 as u64) * 120 + 32_768) >> 16).max(120) as u32
}

pub fn negotiate_decoration_mode(
    requested: WEnum<zxdg_toplevel_decoration_v1::Mode>,
) -> zxdg_toplevel_decoration_v1::Mode {
    match requested {
        WEnum::Value(zxdg_toplevel_decoration_v1::Mode::ClientSide) => {
            zxdg_toplevel_decoration_v1::Mode::ClientSide
        }
        _ => zxdg_toplevel_decoration_v1::Mode::ServerSide,
    }
}

pub fn create_extension_globals(dh: &mut DisplayHandle) {
    dh.create_global::<CompState, zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, ()>(1, ());
    dh.create_global::<CompState, wp_viewporter::WpViewporter, ()>(1, ());
    dh.create_global::<CompState, wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()>(
        1,
        (),
    );
    dh.create_global::<CompState, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()>(1, ());
    dh.create_global::<CompState, zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1, ()>(1, ());
    dh.create_global::<CompState, zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()>(
        1,
        (),
    );
    dh.create_global::<CompState, zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()>(1, ());
    dh.create_global::<CompState, xdg_activation_v1::XdgActivationV1, ()>(1, ());
    dh.create_global::<CompState, xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, ()>(
        1,
        (),
    );
}

pub struct BoundPrimaryDevice {
    pub obj_id: ObjectId,
    pub client_id: ClientId,
    pub resource: zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
}

pub struct PrimarySelectionState {
    pub devices: Vec<BoundPrimaryDevice>,
    pub active_source: Option<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1>,
    pub current_selection: Option<ClipboardSelection>,
    pub pending_reads: Vec<PendingClipRead>,
}

impl PrimarySelectionState {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            active_source: None,
            current_selection: None,
            pending_reads: Vec::new(),
        }
    }

    pub fn reap_expired_reads(&mut self) {
        let now = Instant::now();
        self.pending_reads
            .retain(|r| now.duration_since(r.started) < Duration::from_secs(2));
    }

    pub fn send_selection_to_device(
        dh: &DisplayHandle,
        dev: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        sel: &ClipboardSelection,
    ) {
        let Some(client) = dh.get_client(dev.id()).ok() else {
            return;
        };
        let offer_data = DataOfferData {
            mime: sel.mime.clone(),
            data: sel.data.clone(),
        };
        if let Ok(offer) = client.create_resource::<
            zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
            DataOfferData,
            CompState,
        >(dh, dev.version(), offer_data)
        {
            offer.offer(sel.mime.clone());
            dev.data_offer(&offer);
            dev.selection(Some(&offer));
        }
    }
}

pub struct BoundRelativePointer {
    pub obj_id: ObjectId,
    pub client_id: ClientId,
    pub resource: zwp_relative_pointer_v1::ZwpRelativePointerV1,
}

pub struct BoundLockedPointer {
    pub obj_id: ObjectId,
    pub surface_id: ObjectId,
    pub resource: zwp_locked_pointer_v1::ZwpLockedPointerV1,
    pub hint: Option<(f64, f64)>,
    pub active: bool,
}

pub struct BoundConfinedPointer {
    pub obj_id: ObjectId,
    pub surface_id: ObjectId,
    pub resource: zwp_confined_pointer_v1::ZwpConfinedPointerV1,
    pub active: bool,
}

pub fn clamp_confined_coords(x: i32, y: i32, width: u32, height: u32) -> (i32, i32) {
    let max_x = width.saturating_sub(1).min(i32::MAX as u32) as i32;
    let max_y = height.saturating_sub(1).min(i32::MAX as u32) as i32;
    (x.clamp(0, max_x), y.clamp(0, max_y))
}

pub fn decode_fixed256_delta(vx: i32, vy: i32) -> (f64, f64) {
    (f64::from(vx) / 256.0, f64::from(vy) / 256.0)
}

impl CompState {
    pub fn send_relative_motion(&self, cid: &ClientId, time_ms: u32, dx: f64, dy: f64) {
        let utime = (time_ms as u64).saturating_mul(1000);
        let utime_hi = (utime >> 32) as u32;
        let utime_lo = utime as u32;
        for rp in &self.relative_pointers {
            if &rp.client_id == cid {
                rp.resource
                    .relative_motion(utime_hi, utime_lo, dx, dy, dx, dy);
            }
        }
    }

    pub fn window_id_for_surface(&self, surface_id: &ObjectId) -> Option<u64> {
        self.windows
            .iter()
            .find(|(_, w)| w.surface.id() == *surface_id)
            .map(|(&id, _)| id)
    }

    pub fn surface_pointer_lock_mode(&self, surface_id: &ObjectId) -> u32 {
        if self
            .locked_pointers
            .iter()
            .any(|lp| lp.active && lp.surface_id == *surface_id)
        {
            POINTER_LOCK_LOCKED
        } else if self
            .confined_pointers
            .iter()
            .any(|cp| cp.active && cp.surface_id == *surface_id)
        {
            POINTER_LOCK_CONFINED
        } else {
            POINTER_LOCK_UNLOCKED
        }
    }

    pub fn emit_pointer_lock_state(&self, surface_id: &ObjectId) {
        let Some(win_id) = self.window_id_for_surface(surface_id) else {
            return;
        };
        let Some(win) = self.windows.get(&win_id) else {
            return;
        };
        if !win.created || win.destroyed_sent || win.token == 0 {
            return;
        }
        let msg = CtrlPointerLock {
            window_token: win.token,
            mode: self.surface_pointer_lock_mode(surface_id),
            reserved: 0,
        };
        self.send_ctrl_msg(CTRL_POINTER_LOCK, as_bytes(&msg));
    }

    pub fn release_pointer_constraints_for_surface(&mut self, surface_id: &ObjectId) {
        let mut changed = false;
        for lp in &mut self.locked_pointers {
            if lp.active && lp.surface_id == *surface_id {
                lp.active = false;
                lp.resource.unlocked();
                changed = true;
            }
        }
        for cp in &mut self.confined_pointers {
            if cp.active && cp.surface_id == *surface_id {
                cp.active = false;
                cp.resource.unconfined();
                changed = true;
            }
        }
        if changed {
            self.emit_pointer_lock_state(surface_id);
        }
    }

    pub fn broadcast_preferred_scale(&self, scale_fixed16: u32) {
        let scale_120 = fractional_scale_120(scale_fixed16);
        for win in self.windows.values() {
            for fs in &win.fractional_scales {
                fs.preferred_scale(scale_120);
            }
        }
    }
}

// ---- zxdg_decoration_manager_v1 ----
impl GlobalDispatch<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        request: zxdg_decoration_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zxdg_decoration_manager_v1::Request::GetToplevelDecoration { id, .. } = request {
            let deco = data_init.init(id, ());
            deco.configure(zxdg_toplevel_decoration_v1::Mode::ServerSide);
        }
    }
}

impl Dispatch<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        resource: &zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zxdg_toplevel_decoration_v1::Request::SetMode { mode } => {
                resource.configure(negotiate_decoration_mode(mode));
            }
            zxdg_toplevel_decoration_v1::Request::UnsetMode => {
                resource.configure(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            }
            _ => {}
        }
    }
}

// ---- wp_viewporter ----
impl GlobalDispatch<wp_viewporter::WpViewporter, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wp_viewporter::WpViewporter>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wp_viewporter::WpViewporter,
        request: wp_viewporter::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, surface } = request {
            let win_id = surface.data::<u64>().copied().unwrap_or(0);
            data_init.init(id, win_id);
        }
    }
}

impl Dispatch<wp_viewport::WpViewport, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wp_viewport::WpViewport,
        request: wp_viewport::Request,
        &win_id: &u64,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewport::Request::SetDestination { width, height } = request {
            if let Some(win) = state.windows.get_mut(&win_id) {
                win.viewport_dst = if width > 0 && height > 0 {
                    Some((width as u32, height as u32))
                } else {
                    None
                };
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &wp_viewport::WpViewport,
        &win_id: &u64,
    ) {
        if let Some(win) = state.windows.get_mut(&win_id) {
            win.viewport_dst = None;
        }
    }
}

// ---- wp_fractional_scale_manager_v1 ----
impl GlobalDispatch<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, surface } = request
        {
            let win_id = surface.data::<u64>().copied().unwrap_or(0);
            let fs = data_init.init(id, win_id);
            fs.preferred_scale(fractional_scale_120(state.display_metrics.scale_fixed16));
            if let Some(win) = state.windows.get_mut(&win_id) {
                win.fractional_scales.push(fs);
            }
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, u64> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wp_fractional_scale_v1::WpFractionalScaleV1,
        _request: wp_fractional_scale_v1::Request,
        _data: &u64,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &wp_fractional_scale_v1::WpFractionalScaleV1,
        &win_id: &u64,
    ) {
        if let Some(win) = state.windows.get_mut(&win_id) {
            let oid = resource.id();
            win.fractional_scales.retain(|f| f.id() != oid);
        }
    }
}

// ---- wp_cursor_shape_manager_v1 ----
impl GlobalDispatch<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        request: wp_cursor_shape_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wp_cursor_shape_manager_v1::Request::GetPointer {
                cursor_shape_device,
                ..
            }
            | wp_cursor_shape_manager_v1::Request::GetTabletToolV2 {
                cursor_shape_device,
                ..
            } => {
                data_init.init(cursor_shape_device, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        request: wp_cursor_shape_device_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_cursor_shape_device_v1::Request::SetShape { shape, .. } = request {
            let win_id = state.focused_win.or(state.ptr_target_win);
            if let Some(token) = win_id
                .and_then(|id| state.windows.get(&id))
                .filter(|w| w.token != 0)
                .map(|w| w.token)
            {
                let shape_val: u32 = match shape {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                let msg = CtrlCursorShape {
                    window_token: token,
                    shape: shape_val,
                    reserved: 0,
                };
                state.send_ctrl_msg(CTRL_CURSOR_SHAPE, as_bytes(&msg));
            }
        }
    }
}

// ---- xdg_toplevel_icon_manager_v1 / xdg_toplevel_icon_v1 ----
#[derive(Default)]
pub struct XdgIconData {
    pub name: Option<String>,
    pub rgba: Option<(u16, u16, Vec<u8>)>,
}

pub fn downscale_rgba_nn(src: &[u8], src_w: u32, src_h: u32, max_dim: u32) -> (u16, u16, Vec<u8>) {
    if src_w == 0 || src_h == 0 || max_dim == 0 {
        return (0, 0, Vec::new());
    }
    let scale = (src_w.max(src_h) as f64 / max_dim as f64).max(1.0);
    let dst_w = ((src_w as f64 / scale).round() as u32).clamp(1, max_dim);
    let dst_h = ((src_h as f64 / scale).round() as u32).clamp(1, max_dim);
    if dst_w == src_w && dst_h == src_h {
        let needed = (src_w * src_h * 4) as usize;
        if src.len() >= needed {
            return (dst_w as u16, dst_h as u16, src[..needed].to_vec());
        }
        return (0, 0, Vec::new());
    }
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    for dy in 0..dst_h {
        let sy = ((dy as u64 * src_h as u64) / dst_h as u64).min(src_h as u64 - 1) as usize;
        for dx in 0..dst_w {
            let sx = ((dx as u64 * src_w as u64) / dst_w as u64).min(src_w as u64 - 1) as usize;
            let si = (sy * src_w as usize + sx) * 4;
            let di = (dy as usize * dst_w as usize + dx as usize) * 4;
            if si + 4 <= src.len() && di + 4 <= out.len() {
                out[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    (dst_w as u16, dst_h as u16, out)
}

pub fn encode_window_icon_msg(
    token: u64,
    rgba: Option<(u16, u16, &[u8])>,
    name: Option<&str>,
) -> Vec<u8> {
    if let Some((w, h, px)) = rgba {
        let expected = (w as usize) * (h as usize) * 4;
        if w > 0
            && h > 0
            && w as u32 <= CTRL_MAX_ICON_DIM
            && h as u32 <= CTRL_MAX_ICON_DIM
            && px.len() >= expected
        {
            let hdr = CtrlWindowIconHdr {
                window_token: token,
                width: w,
                height: h,
                name_len: 0,
                flags: 0,
            };
            let mut out = Vec::with_capacity(std::mem::size_of::<CtrlWindowIconHdr>() + expected);
            out.extend_from_slice(as_bytes(&hdr));
            out.extend_from_slice(&px[..expected]);
            return out;
        }
    }
    let name_bytes = name.unwrap_or("").as_bytes();
    let capped = name_bytes.len().min(256);
    let hdr = CtrlWindowIconHdr {
        window_token: token,
        width: 0,
        height: 0,
        name_len: capped as u16,
        flags: 0,
    };
    let mut out = Vec::with_capacity(std::mem::size_of::<CtrlWindowIconHdr>() + capped);
    out.extend_from_slice(as_bytes(&hdr));
    out.extend_from_slice(&name_bytes[..capped]);
    out
}

impl GlobalDispatch<xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let mgr = data_init.init(resource, ());
        mgr.icon_size(64);
        mgr.done();
    }
}

impl Dispatch<xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        request: xdg_toplevel_icon_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel_icon_manager_v1::Request::CreateIcon { id } => {
                data_init.init(id, Mutex::new(XdgIconData::default()));
            }
            xdg_toplevel_icon_manager_v1::Request::SetIcon { toplevel, icon } => {
                let Some(&win_id) = toplevel.data::<u64>() else {
                    return;
                };
                let Some(token) = state
                    .windows
                    .get(&win_id)
                    .filter(|w| w.token != 0)
                    .map(|w| w.token)
                else {
                    return;
                };
                let payload = if let Some(ico_res) = icon {
                    if let Some(mtx) = ico_res.data::<Mutex<XdgIconData>>() {
                        let guard = mtx.lock().unwrap_or_else(|e| e.into_inner());
                        let rgba_ref = guard
                            .rgba
                            .as_ref()
                            .map(|(w, h, px)| (*w, *h, px.as_slice()));
                        encode_window_icon_msg(token, rgba_ref, guard.name.as_deref())
                    } else {
                        encode_window_icon_msg(token, None, None)
                    }
                } else {
                    encode_window_icon_msg(token, None, None)
                };
                state.send_ctrl_msg(CTRL_WINDOW_ICON, &payload);
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_toplevel_icon_v1::XdgToplevelIconV1, Mutex<XdgIconData>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &xdg_toplevel_icon_v1::XdgToplevelIconV1,
        request: xdg_toplevel_icon_v1::Request,
        data: &Mutex<XdgIconData>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel_icon_v1::Request::SetName { icon_name } => {
                let trimmed = icon_name.trim();
                let mut guard = data.lock().unwrap_or_else(|e| e.into_inner());
                guard.name = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.chars().take(256).collect())
                };
            }
            xdg_toplevel_icon_v1::Request::AddBuffer { buffer, .. } => {
                let Some(shm) = buffer.data::<Arc<ShmBufferData>>() else {
                    return;
                };
                if shm.width == 0 || shm.height == 0 || shm.width > 1024 || shm.height > 1024 {
                    return;
                }
                let pool = shm.pool.lock().unwrap_or_else(|e| e.into_inner());
                if pool.map.is_null() {
                    return;
                }
                let min_end = shm
                    .offset
                    .saturating_add(shm.stride.saturating_mul(shm.height as usize));
                if min_end > pool.len {
                    return;
                }
                let src = unsafe {
                    std::slice::from_raw_parts(pool.map.add(shm.offset), min_end - shm.offset)
                };
                let dst_stride = (shm.width as usize) * 4;
                let mut full_rgba = vec![0u8; dst_stride * shm.height as usize];
                let _ = copy_shm_rect(
                    src,
                    shm.stride,
                    &mut full_rgba,
                    dst_stride,
                    0,
                    0,
                    shm.width as usize,
                    shm.height as usize,
                    shm.fmt,
                    false,
                );
                drop(pool);
                let (dw, dh, scaled) =
                    downscale_rgba_nn(&full_rgba, shm.width, shm.height, CTRL_MAX_ICON_DIM);
                if dw > 0 && dh > 0 {
                    let mut guard = data.lock().unwrap_or_else(|e| e.into_inner());
                    guard.rgba = Some((dw, dh, scaled));
                }
            }
            _ => {}
        }
    }
}

// ---- zwp_primary_selection_device_manager_v1 ----
impl GlobalDispatch<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1, ()>
    for CompState
{
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1, ()>
    for CompState
{
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        request: zwp_primary_selection_device_manager_v1::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_primary_selection_device_manager_v1::Request::CreateSource { id } => {
                data_init.init(id, Mutex::new(DataSourceData { mimes: Vec::new() }));
            }
            zwp_primary_selection_device_manager_v1::Request::GetDevice { id, .. } => {
                let dev = data_init.init(id, ());
                let cid = client.id();
                let is_focused = state
                    .focused_win
                    .and_then(|wid| state.windows.get(&wid))
                    .is_some_and(|w| w.client_id == cid);
                if is_focused {
                    if let Some(sel) = state.primary_selection.current_selection.as_ref() {
                        PrimarySelectionState::send_selection_to_device(dh, &dev, sel);
                    }
                }
                state.primary_selection.devices.push(BoundPrimaryDevice {
                    obj_id: dev.id(),
                    client_id: cid,
                    resource: dev,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, Mutex<DataSourceData>>
    for CompState
{
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        request: zwp_primary_selection_source_v1::Request,
        data: &Mutex<DataSourceData>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_source_v1::Request::Offer { mime_type } = request {
            let mut guard = data.lock().unwrap();
            if !guard.mimes.contains(&mime_type) {
                guard.mimes.push(mime_type);
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        _data: &Mutex<DataSourceData>,
    ) {
        if state
            .primary_selection
            .active_source
            .as_ref()
            .is_some_and(|s| s.id() == resource.id())
        {
            state.primary_selection.active_source = None;
        }
    }
}

impl Dispatch<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, DataOfferData>
    for CompState
{
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
        request: zwp_primary_selection_offer_v1::Request,
        data: &DataOfferData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = request {
            let matches = mime_type == data.mime
                || (mime_type == "text/plain" && data.mime == "text/plain;charset=utf-8");
            if matches && !data.data.is_empty() {
                let bytes = data.data.clone();
                let owned = fd;
                std::thread::spawn(move || {
                    use std::io::Write;
                    let mut f = std::fs::File::from(owned);
                    let _ = f.write_all(&bytes);
                });
            } else {
                drop(fd);
            }
        }
    }
}

impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        request: zwp_primary_selection_device_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_device_v1::Request::SetSelection { source, serial } = request {
            if let Some(prev_src) = state.primary_selection.active_source.take() {
                let same = source.as_ref().is_some_and(|s| s.id() == prev_src.id());
                if !same {
                    prev_src.cancelled();
                }
            }
            let Some(src) = source else {
                state.primary_selection.current_selection = None;
                return;
            };
            let offered = src
                .data::<Mutex<DataSourceData>>()
                .map(|d| d.lock().unwrap().mimes.clone())
                .unwrap_or_default();
            state.primary_selection.active_source = Some(src.clone());
            let Some(chosen_mime) = ClipboardState::pick_mime(&offered) else {
                return;
            };
            let mut pipe_fds = [-1i32; 2];
            if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) }
                != 0
            {
                return;
            }
            src.send(chosen_mime.clone(), unsafe {
                BorrowedFd::borrow_raw(pipe_fds[1])
            });
            unsafe { libc::close(pipe_fds[1]) };
            state.primary_selection.pending_reads.push(PendingClipRead {
                fd: pipe_fds[0],
                mime: chosen_mime,
                serial,
                buf: Vec::new(),
                started: Instant::now(),
                kind: crate::clipboard::PendingReadKind::Selection,
            });
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        _data: &(),
    ) {
        let oid = resource.id();
        state.primary_selection.devices.retain(|d| d.obj_id != oid);
    }
}

// ---- zwp_relative_pointer_manager_v1 ----
impl GlobalDispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()>
    for CompState
{
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        request: zwp_relative_pointer_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_relative_pointer_manager_v1::Request::GetRelativePointer { id, .. } = request {
            let rp = data_init.init(id, ());
            state.relative_pointers.push(BoundRelativePointer {
                obj_id: rp.id(),
                client_id: client.id(),
                resource: rp,
            });
        }
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        _request: zwp_relative_pointer_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        _data: &(),
    ) {
        let oid = resource.id();
        state.relative_pointers.retain(|r| r.obj_id != oid);
    }
}

// ---- zwp_pointer_constraints_v1 ----
impl GlobalDispatch<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        request: zwp_pointer_constraints_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_pointer_constraints_v1::Request::LockPointer { id, surface, .. } => {
                let surface_id = surface.id();
                let locked = data_init.init(id, ());
                let obj_id = locked.id();
                locked.locked();
                state.locked_pointers.push(BoundLockedPointer {
                    obj_id,
                    surface_id: surface_id.clone(),
                    resource: locked,
                    hint: None,
                    active: true,
                });
                state.emit_pointer_lock_state(&surface_id);
            }
            zwp_pointer_constraints_v1::Request::ConfinePointer { id, surface, .. } => {
                let surface_id = surface.id();
                let confined = data_init.init(id, ());
                let obj_id = confined.id();
                confined.confined();
                state.confined_pointers.push(BoundConfinedPointer {
                    obj_id,
                    surface_id: surface_id.clone(),
                    resource: confined,
                    active: true,
                });
                state.emit_pointer_lock_state(&surface_id);
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        request: zwp_locked_pointer_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_locked_pointer_v1::Request::SetCursorPositionHint {
            surface_x,
            surface_y,
        } = request
        {
            let oid = resource.id();
            if let Some(lp) = state.locked_pointers.iter_mut().find(|l| l.obj_id == oid) {
                lp.hint = Some((surface_x, surface_y));
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        _data: &(),
    ) {
        let oid = resource.id();
        let mut released_surface: Option<ObjectId> = None;
        let mut cursor_hint: Option<(f64, f64)> = None;
        state.locked_pointers.retain(|lp| {
            if lp.obj_id == oid {
                released_surface = Some(lp.surface_id.clone());
                cursor_hint = lp.hint;
                false
            } else {
                true
            }
        });
        if let Some((hx, hy)) = cursor_hint {
            state.ptr_x = hx.round() as i32;
            state.ptr_y = hy.round() as i32;
        }
        if let Some(sid) = released_surface {
            state.emit_pointer_lock_state(&sid);
        }
    }
}

impl Dispatch<zwp_confined_pointer_v1::ZwpConfinedPointerV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_confined_pointer_v1::ZwpConfinedPointerV1,
        _request: zwp_confined_pointer_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &zwp_confined_pointer_v1::ZwpConfinedPointerV1,
        _data: &(),
    ) {
        let oid = resource.id();
        let mut released_surface: Option<ObjectId> = None;
        state.confined_pointers.retain(|cp| {
            if cp.obj_id == oid {
                released_surface = Some(cp.surface_id.clone());
                false
            } else {
                true
            }
        });
        if let Some(sid) = released_surface {
            state.emit_pointer_lock_state(&sid);
        }
    }
}

// ---- xdg_activation_v1 ----
impl GlobalDispatch<xdg_activation_v1::XdgActivationV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<xdg_activation_v1::XdgActivationV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<xdg_activation_v1::XdgActivationV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &xdg_activation_v1::XdgActivationV1,
        request: xdg_activation_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_activation_v1::Request::GetActivationToken { id } => {
                data_init.init(id, ());
            }
            xdg_activation_v1::Request::Activate { surface, .. } => {
                if let Some(win_id) = surface.data::<u64>().copied() {
                    if state.windows.get(&win_id).is_some_and(|w| w.created) {
                        state.set_focus(Some(win_id));
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &xdg_activation_token_v1::XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let xdg_activation_token_v1::Request::Commit = request {
            let serial = state.next_serial();
            resource.done(format!("caracal-{serial}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_popup_rect_handles_anchor_gravity_flip_and_slide() {
        let pos = PositionerState {
            width: 120,
            height: 80,
            anchor_x: 10,
            anchor_y: 20,
            anchor_w: 40,
            anchor_h: 24,
            anchor: xdg_positioner::Anchor::BottomLeft as u32,
            gravity: xdg_positioner::Gravity::BottomRight as u32,
            constraint_adj: 0,
            offset_x: 4,
            offset_y: 2,
        };
        assert_eq!(compute_popup_rect(&pos, 640, 480), (14, 46, 120, 80));

        // FlipY moves popup above anchor when it overflows parent bottom.
        let flip_pos = PositionerState {
            anchor_y: 450,
            constraint_adj: xdg_positioner::ConstraintAdjustment::FlipY.bits(),
            ..pos
        };
        assert_eq!(compute_popup_rect(&flip_pos, 640, 480), (14, 372, 120, 80));

        // SlideX clamps popup horizontally into parent bounds.
        let slide_pos = PositionerState {
            anchor_x: 600,
            constraint_adj: xdg_positioner::ConstraintAdjustment::SlideX.bits(),
            ..pos
        };
        assert_eq!(compute_popup_rect(&slide_pos, 640, 480), (520, 46, 120, 80));
    }

    #[test]
    fn fractional_scale_and_decoration_helpers() {
        assert_eq!(fractional_scale_120(0), 120);
        assert_eq!(fractional_scale_120(65_536), 120);
        assert_eq!(fractional_scale_120(81_920), 150);
        assert_eq!(fractional_scale_120(131_072), 240);
        assert_eq!(
            negotiate_decoration_mode(WEnum::Value(zxdg_toplevel_decoration_v1::Mode::ClientSide)),
            zxdg_toplevel_decoration_v1::Mode::ClientSide
        );
        assert_eq!(
            negotiate_decoration_mode(WEnum::Value(zxdg_toplevel_decoration_v1::Mode::ServerSide)),
            zxdg_toplevel_decoration_v1::Mode::ServerSide
        );
    }

    #[test]
    fn icon_downscale_and_wire_encoding() {
        let big = vec![0xAAu8; 256 * 256 * 4];
        let (w, h, scaled) = downscale_rgba_nn(&big, 256, 256, CTRL_MAX_ICON_DIM);
        assert_eq!((w, h), (128, 128));
        assert_eq!(scaled.len(), 128 * 128 * 4);
        assert_eq!(scaled[0], 0xAA);

        let wire_rgba = encode_window_icon_msg(7, Some((2, 2, &[1u8; 16])), Some("ignored"));
        assert_eq!(
            wire_rgba.len(),
            std::mem::size_of::<CtrlWindowIconHdr>() + 16
        );

        let wire_name = encode_window_icon_msg(7, None, Some("org.kde.kate"));
        assert_eq!(
            wire_name.len(),
            std::mem::size_of::<CtrlWindowIconHdr>() + "org.kde.kate".len()
        );
    }

    #[test]
    fn pointer_constraint_coord_and_delta_helpers() {
        assert_eq!(clamp_confined_coords(-12, 999, 640, 480), (0, 479));
        assert_eq!(clamp_confined_coords(100, 200, 640, 480), (100, 200));
        assert_eq!(clamp_confined_coords(5, 5, 0, 0), (0, 0));
        let (dx, dy) = decode_fixed256_delta(384, -128);
        assert!((dx - 1.5).abs() < 1e-9);
        assert!((dy + 0.5).abs() < 1e-9);
    }
}
