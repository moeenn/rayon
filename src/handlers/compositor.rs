use smithay::{
    backend::renderer::utils::on_commit_buffer_handler,
    delegate_compositor, delegate_shm,
    desktop::{PopupKind, WindowSurface},
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    reexports::wayland_server::{
        Client,
        protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
    },
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface, with_states,
        },
        shell::xdg::XdgToplevelSurfaceData,
        shm::{ShmHandler, ShmState},
    },
    xwayland::XWaylandClientData,
};

use crate::{
    state::{ClientState, Rayon},
    window::WindowExt,
};

impl CompositorHandler for Rayon {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<XWaylandClientData>() {
            return &state.compositor_state;
        }
        &client
            .get_data::<ClientState>()
            .expect("every client is inserted with ClientState")
            .compositor_state
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);

        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            if let Some(window) = self.window_for_surface(&root) {
                window.on_commit();
                self.apply_resize_anchor(&window);
            }
        }

        if crate::icon::apply_pending(surface) && self.switcher.is_some() {
            self.queue_redraw();
        }
        self.handle_pending_toplevel(surface);
        self.handle_popup_commit(surface);
        self.handle_layer_commit(surface);
    }
}

impl Rayon {
    /// Sends the initial configure to new toplevels and places them once they have content.
    fn handle_pending_toplevel(&mut self, surface: &WlSurface) {
        let Some(idx) = self
            .pending_windows
            .iter()
            .position(|w| match w.underlying_surface() {
                WindowSurface::Wayland(t) => t.wl_surface() == surface,
                WindowSurface::X11(_) => false,
            })
        else {
            return;
        };

        let Some(toplevel) = self.pending_windows[idx].toplevel().cloned() else {
            return;
        };
        let initial_configure_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|data| data.lock().ok())
                .is_some_and(|data| data.initial_configure_sent)
        });

        if !initial_configure_sent {
            // New windows are focused as soon as they are placed, and must fit the usable
            // area; saying so up front lets the client draw its first frame in its final
            // state instead of redrawing right after appearing.
            let usable = self.usable_area();
            toplevel.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Activated);
                state.bounds = Some(usable.size);
            });
            toplevel.send_configure();
            return;
        }

        let window = &self.pending_windows[idx];
        window.on_commit();
        if !window.geometry().size.is_empty() {
            let window = self.pending_windows.remove(idx);
            let wants_fullscreen = toplevel
                .with_pending_state(|state| state.states.contains(xdg_toplevel::State::Fullscreen));
            // Maximized before mapping (see `maximize_request`): it already has the size.
            if toplevel
                .current_state()
                .states
                .contains(xdg_toplevel::State::Maximized)
            {
                let restore = self.default_restore_geometry();
                window.with_state(|s| s.saved_geometry = Some(restore));
            }
            self.place_new_window(&window);
            if wants_fullscreen {
                self.set_fullscreen(&window, true);
            }
        }
    }

    fn handle_popup_commit(&mut self, surface: &WlSurface) {
        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
        {
            popup.send_configure().expect("initial configure failed");
        }
    }
}

impl BufferHandler for Rayon {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Rayon {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

delegate_compositor!(Rayon);
delegate_shm!(Rayon);
