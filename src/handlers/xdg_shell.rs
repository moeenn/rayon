use smithay::{
    delegate_xdg_decoration, delegate_xdg_dialog, delegate_xdg_shell,
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupPointerGrab, PopupUngrabStrategy, Window,
        find_popup_root_surface, get_popup_toplevel_coords,
    },
    input::{Seat, pointer::Focus},
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::protocol::{wl_output, wl_seat},
    },
    utils::Serial,
    wayland::{
        seat::WaylandFocus,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            decoration::XdgDecorationHandler, dialog::XdgDialogHandler,
        },
    },
};

use crate::{focus::KeyboardFocusTarget, state::Rayon, window::WindowExt};

impl XdgShellHandler for Rayon {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        // Decoration mode is only negotiated for clients that create an xdg-decoration
        // object; the rest draw their own (client-side) decorations.
        self.pending_windows
            .push(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.remove_window(&window);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            tracing::warn!("failed to track popup: {err}");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(seat) = Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let root: KeyboardFocusTarget = match self.window_for_surface(&root) {
            Some(window) => window.into(),
            None => root.into(),
        };

        let Ok(mut grab) = self.popups.grab_popup(root, kind, &seat, serial) else {
            return;
        };

        if let Some(keyboard) = seat.get_keyboard() {
            if keyboard.is_grabbed()
                && !(keyboard.has_grab(serial)
                    || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }
        if let Some(pointer) = seat.get_pointer() {
            if pointer.is_grabbed()
                && !(pointer.has_grab(serial)
                    || pointer.has_grab(grab.previous_serial().unwrap_or_else(|| grab.serial())))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            let popup_grab = PopupPointerGrab::new(&grab);
            self.dispatch_pointer(|rayon| {
                pointer.set_grab(rayon, popup_grab, serial, Focus::Keep);
            });
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.client_move_request(window, Some(serial));
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.client_resize_request(window, Some(serial), edges.into());
        }
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<wl_output::WlOutput>,
    ) {
        // Pending windows are found too, but `set_fullscreen` needs a placed window.
        if let Some(window) = self
            .window_for_surface(surface.wl_surface())
            .filter(|w| !self.pending_windows.contains(w))
        {
            self.set_fullscreen(&window, true);
        } else {
            // Not mapped yet: apply once it is placed.
            surface.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Fullscreen);
            });
            if surface.is_initial_configure_sent() {
                surface.send_pending_configure();
            }
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.set_fullscreen(&window, false);
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface())
            && self.pending_windows.contains(&window)
        {
            // Not mapped yet: configure the maximized size so its first frame has it.
            let usable = self.usable_area();
            surface.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Maximized);
                state.size = Some(usable.size);
            });
        } else if let Some(window) = self.window_for_surface(surface.wl_surface())
            && !window.is_maximized()
        {
            self.toggle_maximize(&window);
        }
        if surface.is_initial_configure_sent() {
            surface.send_pending_configure();
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface())
            && self.pending_windows.contains(&window)
        {
            surface.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Maximized);
                state.size = None;
            });
            if surface.is_initial_configure_sent() {
                surface.send_pending_configure();
            }
        } else if let Some(window) = self.window_for_surface(surface.wl_surface())
            && window.is_maximized()
        {
            self.toggle_maximize(&window);
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.minimize(&window);
        }
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.sync_foreign_toplevels();
    }

    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.sync_foreign_toplevels();
    }
}

impl Rayon {
    /// Keeps popups inside the output.
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self
            .space
            .elements()
            .find(|w| w.wl_surface().as_deref() == Some(&root))
        else {
            return;
        };
        let Some(window_geo) = self.space.element_geometry(window) else {
            return;
        };

        let mut target = self.usable_area();
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}

delegate_xdg_shell!(Rayon);

impl XdgDialogHandler for Rayon {
    fn modal_changed(&mut self, toplevel: ToplevelSurface, is_modal: bool) {
        if let Some(window) = self.window_for_surface(toplevel.wl_surface()) {
            window.with_state(|s| s.modal = is_modal);
        }
    }
}

delegate_xdg_dialog!(Rayon);

impl XdgDecorationHandler for Rayon {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        set_mode(&toplevel, DecorationMode::ServerSide);
    }

    // Honour an explicit preference (e.g. foot's `csd.preferred=client`); without one
    // we fall back to server-side.
    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        set_mode(&toplevel, mode);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        set_mode(&toplevel, DecorationMode::ServerSide);
    }
}

fn set_mode(toplevel: &ToplevelSurface, mode: DecorationMode) {
    toplevel.with_pending_state(|state| {
        state.decoration_mode = Some(mode);
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}

delegate_xdg_decoration!(Rayon);
