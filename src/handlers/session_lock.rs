use smithay::{
    delegate_session_lock,
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};

use crate::{
    focus::KeyboardFocusTarget,
    state::{LockState, Rayon},
};

impl SessionLockHandler for Rayon {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        self.switcher = None;
        self.lock = LockState::Locked(None);
        self.set_keyboard_focus(None);
        confirmation.lock();
    }

    fn unlock(&mut self) {
        self.lock = LockState::Unlocked;
        self.focus_next_available();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(output) = Output::from_resource(&output) else {
            return;
        };
        if let Some(mode) = output.current_mode() {
            let size = mode.size.to_logical(output.current_scale().integer_scale());
            surface.with_pending_state(|state| {
                state.size = Some((size.w.unsigned_abs(), size.h.unsigned_abs()).into());
            });
        }
        surface.send_configure();

        let wl_surface = surface.wl_surface().clone();
        self.lock = LockState::Locked(Some(surface));
        self.set_keyboard_focus(Some(KeyboardFocusTarget::Surface(wl_surface)));
    }
}

delegate_session_lock!(Rayon);
