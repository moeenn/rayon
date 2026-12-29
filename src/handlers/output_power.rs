//! `wlr-output-power-management-unstable-v1`, used by wlopm and swayidle setups to blank
//! the monitor.

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols_wlr::output_power_management::v1::server::{
            zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
            zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            backend::ClientId,
        },
    },
};

use crate::state::Rayon;

#[derive(Debug)]
pub struct OutputPowerState {
    /// The monitor is lit. Rayon drives a single output, so one flag covers it.
    pub on: bool,
    controls: Vec<ZwlrOutputPowerV1>,
}

impl OutputPowerState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Rayon, ZwlrOutputPowerManagerV1, _>(1, ());
        Self {
            on: true,
            controls: Vec::new(),
        }
    }

    fn mode(&self) -> Mode {
        if self.on { Mode::On } else { Mode::Off }
    }
}

impl GlobalDispatch<ZwlrOutputPowerManagerV1, ()> for Rayon {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputPowerManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwlrOutputPowerManagerV1,
        request: zwlr_output_power_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_output_power_manager_v1::Request::GetOutputPower { id, output } = request {
            let control = data_init.init(id, ());
            if Output::from_resource(&output).is_none() {
                control.failed();
                return;
            }
            control.mode(state.output_power_state.mode());
            state.output_power_state.controls.push(control);
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        control: &ZwlrOutputPowerV1,
        request: zwlr_output_power_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_output_power_v1::Request::SetMode { mode } = request {
            // Controls that were sent `failed` are inert.
            if !state.output_power_state.controls.contains(control) {
                return;
            }
            let on = match mode.into_result() {
                Ok(Mode::On) => true,
                Ok(Mode::Off) => false,
                _ => {
                    control.post_error(
                        zwlr_output_power_v1::Error::InvalidMode,
                        "invalid power mode",
                    );
                    return;
                }
            };
            state.set_output_power(on);
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, control: &ZwlrOutputPowerV1, _data: &()) {
        state.output_power_state.controls.retain(|c| c != control);
    }
}

impl Rayon {
    /// Blanks or lights the monitor and tells every power control about it.
    pub fn set_output_power(&mut self, on: bool) {
        if self.output_power_state.on == on {
            return;
        }
        self.output_power_state.on = on;
        self.backend.set_output_power(on);
        if on {
            self.queue_redraw();
        }
        let mode = self.output_power_state.mode();
        for control in &self.output_power_state.controls {
            control.mode(mode);
        }
    }
}
