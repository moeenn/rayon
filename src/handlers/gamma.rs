//! `wlr-gamma-control-unstable-v1`, used by gammastep to tint the screen.

use std::{fs::File, os::unix::fs::FileExt};

use smithay::reexports::{
    wayland_protocols_wlr::gamma_control::v1::server::{
        zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
        zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
    },
    wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, backend::ClientId,
    },
};

use crate::state::Rayon;

/// Only one client may control gamma at a time, as in wlroots.
#[derive(Debug, Default)]
pub struct GammaState {
    active: Option<ZwlrGammaControlV1>,
}

impl GammaState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Rayon, ZwlrGammaControlManagerV1, _>(1, ());
        Self::default()
    }
}

impl GlobalDispatch<ZwlrGammaControlManagerV1, ()> for Rayon {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrGammaControlManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwlrGammaControlManagerV1,
        request: zwlr_gamma_control_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_gamma_control_manager_v1::Request::GetGammaControl { id, output: _ } = request {
            let control = data_init.init(id, ());
            let size = state.backend.gamma_size();
            match size {
                Some(size) if state.gamma_state.active.is_none() => {
                    control.gamma_size(size);
                    state.gamma_state.active = Some(control);
                }
                _ => control.failed(),
            }
        }
    }
}

impl Dispatch<ZwlrGammaControlV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        control: &ZwlrGammaControlV1,
        request: zwlr_gamma_control_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_gamma_control_v1::Request::SetGamma { fd } => {
                if state.gamma_state.active.as_ref() != Some(control) {
                    return;
                }
                let Some(size) = state.backend.gamma_size() else {
                    control.failed();
                    return;
                };
                let size = size as usize;
                let mut bytes = vec![0u8; size * 3 * 2];
                // The table starts at offset 0 regardless of the fd's current position.
                if File::from(fd).read_exact_at(&mut bytes, 0).is_err() {
                    control.failed();
                    state.reset_gamma();
                    return;
                }
                let table: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_ne_bytes([c[0], c[1]]))
                    .collect();
                let (r, rest) = table.split_at(size);
                let (g, b) = rest.split_at(size);
                if !state.backend.set_gamma(r, g, b) {
                    control.failed();
                }
            }
            zwlr_gamma_control_v1::Request::Destroy => state.reset_gamma(),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, control: &ZwlrGammaControlV1, _data: &()) {
        if state.gamma_state.active.as_ref() == Some(control) {
            state.reset_gamma();
        }
    }
}

impl Rayon {
    /// Restores a linear gamma ramp and frees the control for another client.
    fn reset_gamma(&mut self) {
        if self.gamma_state.active.take().is_none() {
            return;
        }
        let Some(size) = self.backend.gamma_size() else {
            return;
        };
        let ramp: Vec<u16> = (0..size)
            .map(|i| {
                u16::try_from(u64::from(i) * 0xffff / (u64::from(size) - 1).max(1))
                    .unwrap_or(u16::MAX)
            })
            .collect();
        self.backend.set_gamma(&ramp, &ramp, &ramp);
    }

    /// Called by the backend when the session is re-activated and the CRTC state was reset.
    pub fn gamma_control_lost(&mut self) {
        if let Some(control) = self.gamma_state.active.take()
            && control.is_alive()
        {
            control.failed();
        }
    }
}
