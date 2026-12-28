use caracal_proto::{
    InputMsg, INPUT_TABLET_BUTTON, INPUT_TABLET_DOWN, INPUT_TABLET_MOTION,
    INPUT_TABLET_PROXIMITY_IN, INPUT_TABLET_PROXIMITY_OUT, INPUT_TABLET_UP, TABLET_TOOL_ERASER,
};
use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2, zwp_tablet_seat_v2, zwp_tablet_tool_v2, zwp_tablet_v2,
};
use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_surface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::CompState;

pub struct BoundTablet {
    pub client_id: ClientId,
    pub tablet: zwp_tablet_v2::ZwpTabletV2,
    pub pen: zwp_tablet_tool_v2::ZwpTabletToolV2,
    pub eraser: zwp_tablet_tool_v2::ZwpTabletToolV2,
}

pub struct TabletState {
    pub seats: Vec<BoundTablet>,
    pub active_tool_eraser: bool,
    pub in_proximity: bool,
}

impl TabletState {
    pub fn new() -> Self {
        Self {
            seats: Vec::new(),
            active_tool_eraser: false,
            in_proximity: false,
        }
    }
}

pub fn create_tablet_global(dh: &mut DisplayHandle) {
    dh.create_global::<CompState, zwp_tablet_manager_v2::ZwpTabletManagerV2, ()>(1, ());
}

pub fn unpack_tilt_degrees(packed: u32) -> (f64, f64) {
    let tx = (packed >> 16) as u16 as i16;
    let ty = (packed & 0xFFFF) as u16 as i16;
    ((tx as f64) / 100.0, (ty as f64) / 100.0)
}

pub fn clamp_pressure(raw: u32) -> u32 {
    raw.min(65_535)
}

pub fn handle_tablet_input(
    state: &mut CompState,
    cid: &ClientId,
    surf: &wl_surface::WlSurface,
    msg: &InputMsg,
) {
    let tms = msg.time_ms;
    match msg.input_type {
        INPUT_TABLET_PROXIMITY_IN => {
            let is_eraser = msg.code == TABLET_TOOL_ERASER;
            state.tablet.active_tool_eraser = is_eraser;
            state.tablet.in_proximity = true;
            let serial = state.next_serial();
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                tool.proximity_in(serial, &entry.tablet, surf);
                tool.motion(msg.value_x as f64, msg.value_y as f64);
                tool.frame(tms);
            }
        }
        INPUT_TABLET_PROXIMITY_OUT => {
            let is_eraser = state.tablet.active_tool_eraser;
            state.tablet.in_proximity = false;
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                tool.proximity_out();
                tool.frame(tms);
            }
        }
        INPUT_TABLET_DOWN => {
            let is_eraser = state.tablet.active_tool_eraser;
            let serial = state.next_serial();
            let pressure = clamp_pressure(msg.aux0);
            let (tx, ty) = unpack_tilt_degrees(msg.aux1);
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                if !state.tablet.in_proximity {
                    tool.proximity_in(serial, &entry.tablet, surf);
                }
                tool.motion(msg.value_x as f64, msg.value_y as f64);
                tool.pressure(pressure);
                tool.tilt(tx, ty);
                tool.down(serial);
                tool.frame(tms);
            }
            state.tablet.in_proximity = true;
        }
        INPUT_TABLET_UP => {
            let is_eraser = state.tablet.active_tool_eraser;
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                tool.up();
                tool.frame(tms);
            }
        }
        INPUT_TABLET_MOTION => {
            let is_eraser = state.tablet.active_tool_eraser;
            let pressure = clamp_pressure(msg.aux0);
            let (tx, ty) = unpack_tilt_degrees(msg.aux1);
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                tool.motion(msg.value_x as f64, msg.value_y as f64);
                if pressure > 0 {
                    tool.pressure(pressure);
                }
                tool.tilt(tx, ty);
                tool.frame(tms);
            }
        }
        INPUT_TABLET_BUTTON => {
            let is_eraser = state.tablet.active_tool_eraser;
            let serial = state.next_serial();
            let bstate = if msg.flags != 0 {
                zwp_tablet_tool_v2::ButtonState::Pressed
            } else {
                zwp_tablet_tool_v2::ButtonState::Released
            };
            for entry in &state.tablet.seats {
                if &entry.client_id != cid {
                    continue;
                }
                let tool = if is_eraser { &entry.eraser } else { &entry.pen };
                tool.button(serial, msg.code, bstate);
                tool.frame(tms);
            }
        }
        _ => {}
    }
}

impl GlobalDispatch<zwp_tablet_manager_v2::ZwpTabletManagerV2, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_tablet_manager_v2::ZwpTabletManagerV2>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<zwp_tablet_manager_v2::ZwpTabletManagerV2, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &zwp_tablet_manager_v2::ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request {
            let seat_res = data_init.init(tablet_seat, ());
            let ver = seat_res.version();
            let Ok(tablet) =
                client.create_resource::<zwp_tablet_v2::ZwpTabletV2, _, CompState>(dh, ver, ())
            else {
                return;
            };
            let Ok(pen) = client
                .create_resource::<zwp_tablet_tool_v2::ZwpTabletToolV2, _, CompState>(dh, ver, ())
            else {
                return;
            };
            let Ok(eraser) = client
                .create_resource::<zwp_tablet_tool_v2::ZwpTabletToolV2, _, CompState>(dh, ver, ())
            else {
                return;
            };

            seat_res.tablet_added(&tablet);
            tablet.name("Caracal Stylus".to_string());
            tablet.path("/dev/input/caracal-stylus".to_string());
            tablet.done();

            seat_res.tool_added(&pen);
            pen._type(zwp_tablet_tool_v2::Type::Pen);
            pen.capability(zwp_tablet_tool_v2::Capability::Tilt);
            pen.done();

            seat_res.tool_added(&eraser);
            eraser._type(zwp_tablet_tool_v2::Type::Eraser);
            eraser.capability(zwp_tablet_tool_v2::Capability::Tilt);
            eraser.done();

            state.tablet.seats.push(BoundTablet {
                client_id: client.id(),
                tablet,
                pen,
                eraser,
            });
        }
    }
}

impl Dispatch<zwp_tablet_seat_v2::ZwpTabletSeatV2, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_tablet_seat_v2::ZwpTabletSeatV2,
        _request: zwp_tablet_seat_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<zwp_tablet_v2::ZwpTabletV2, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_tablet_v2::ZwpTabletV2,
        _request: zwp_tablet_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<zwp_tablet_tool_v2::ZwpTabletToolV2, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_tablet_tool_v2::ZwpTabletToolV2,
        _request: zwp_tablet_tool_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_and_pressure_unpack_accurately() {
        let tx: i16 = -2350;
        let ty: i16 = 1475;
        let packed = ((tx as u16 as u32) << 16) | (ty as u16 as u32);
        let (dx, dy) = unpack_tilt_degrees(packed);
        assert!((dx - (-23.5)).abs() < 1e-6);
        assert!((dy - 14.75).abs() < 1e-6);
        assert_eq!(unpack_tilt_degrees(0), (0.0, 0.0));
        assert_eq!(clamp_pressure(32_768), 32_768);
        assert_eq!(clamp_pressure(99_999), 65_535);
    }
}
