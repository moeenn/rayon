pub mod udev;
#[cfg(feature = "nested")]
pub mod winit;

use std::time::Duration;

use smithay::{
    backend::renderer::gles::GlesRenderer,
    desktop::{layer_map_for_output, utils::send_frames_surface_tree},
    input::pointer::CursorImageStatus,
    output::Output,
};

use crate::state::Rayon;

#[expect(
    clippy::large_enum_variant,
    reason = "a single Backend lives for the whole session; boxing would only add an indirection"
)]
pub enum Backend {
    /// Placeholder while a backend's data is temporarily taken out of the state.
    None,
    #[cfg(feature = "nested")]
    Winit(winit::WinitData),
    Udev(udev::UdevData),
}

impl Backend {
    pub fn renderer(&mut self) -> Option<&mut GlesRenderer> {
        match self {
            #[cfg(feature = "nested")]
            Self::Winit(data) => Some(data.backend.renderer()),
            Self::Udev(data) => Some(&mut data.renderer),
            Self::None => None,
        }
    }

    pub fn gamma_size(&self) -> Option<u32> {
        if let Self::Udev(data) = self {
            data.gamma_size()
        } else {
            None
        }
    }

    pub fn set_gamma(&mut self, r: &[u16], g: &[u16], b: &[u16]) -> bool {
        if let Self::Udev(data) = self {
            data.set_gamma(r, g, b)
        } else {
            false
        }
    }

    /// Blanks or relights the monitor; the nested backend has none to blank.
    pub fn set_output_power(&mut self, on: bool) {
        if let Self::Udev(data) = self {
            data.set_output_power(on);
        }
    }

    pub fn change_vt(&mut self, vt: i32) {
        if let Self::Udev(data) = self {
            data.change_vt(vt);
        }
    }
}

pub fn queue_redraw(state: &mut Rayon) {
    if let Backend::Udev(_) = state.backend {
        udev::schedule_render(state);
    }
    // The winit backend redraws continuously.
}

impl Rayon {
    /// Frame callbacks and cleanup after a frame was rendered for `output`.
    pub fn post_render(&mut self, output: &Output) {
        let time = self.start_time.elapsed();
        let throttle = Some(Duration::ZERO);

        for window in self.space.elements() {
            window.send_frame(output, time, throttle, |_, _| Some(output.clone()));
        }
        {
            let map = layer_map_for_output(output);
            for layer in map.layers() {
                layer.send_frame(output, time, throttle, |_, _| Some(output.clone()));
            }
        }
        if let Some(lock) = self.lock.surface() {
            send_frames_surface_tree(lock.wl_surface(), output, time, throttle, |_, _| {
                Some(output.clone())
            });
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor_status {
            send_frames_surface_tree(surface, output, time, throttle, |_, _| Some(output.clone()));
        }

        self.space.refresh();
        self.popups.cleanup();
        layer_map_for_output(output).cleanup();
        let _ = self.display_handle.flush_clients();
    }
}
