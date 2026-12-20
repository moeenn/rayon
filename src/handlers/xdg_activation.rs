use std::time::Duration;

use smithay::{
    delegate_xdg_activation,
    input::Seat,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::{state::Rayon, window::WindowExt};

/// Tokens older than this no longer steal focus.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(10);

/// Lets a client hand focus to another window, e.g. a launcher to the app it started
/// or a notification to the app it belongs to.
impl XdgActivationHandler for Rayon {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation_state
    }

    /// Only tokens created in response to input the user gave since the keyboard
    /// last moved can activate anything; others are refused so they can't steal focus.
    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        self.xdg_activation_state
            .retain_tokens(|_, d| d.timestamp.elapsed() < TOKEN_TIMEOUT);
        let Some((serial, seat)) = &data.serial else {
            return false;
        };
        let Some(keyboard) = Seat::<Self>::from_resource(seat).and_then(|s| s.get_keyboard())
        else {
            return false;
        };
        keyboard
            .last_enter()
            .is_some_and(|last_enter| serial.is_no_older_than(&last_enter))
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.xdg_activation_state.remove_token(&token);
        if token_data.timestamp.elapsed() >= TOKEN_TIMEOUT || self.lock.is_locked() {
            return;
        }
        // Windows that are not placed yet get focus when they are.
        let Some(window) = self
            .window_for_surface(&surface)
            .filter(|w| !self.pending_windows.contains(w))
        else {
            return;
        };
        if let Some(index) = self.workspaces.index_of(&window) {
            self.switch_workspace(index);
        }
        if window.with_state(|s| s.minimized) {
            self.show_window(&window);
        }
        self.focus_window(&window);
        self.queue_redraw();
    }
}

delegate_xdg_activation!(Rayon);
