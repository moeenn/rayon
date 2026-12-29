mod compositor;
pub mod foreign_toplevel;
pub mod gamma;
mod layer_shell;
pub mod output_power;
pub mod screencopy;
mod session_lock;
mod xdg_activation;
mod xdg_shell;
mod xdg_toplevel_icon;
mod xwayland;

use std::os::fd::OwnedFd;

use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::ImportDma},
    delegate_cursor_shape, delegate_data_control, delegate_data_device, delegate_dmabuf,
    delegate_output, delegate_primary_selection, delegate_seat, delegate_xdg_foreign,
    input::{Seat, SeatHandler, SeatState, pointer::CursorImageStatus},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::{
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        output::OutputHandler,
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            primary_selection::{
                PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        tablet_manager::TabletSeatHandler,
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
};

use crate::{focus::KeyboardFocusTarget, state::Rayon};

impl SeatHandler for Rayon {
    type KeyboardFocus = KeyboardFocusTarget;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&KeyboardFocusTarget>) {
        let dh = &self.display_handle;
        let client = focused
            .and_then(smithay::wayland::seat::WaylandFocus::wl_surface)
            .and_then(|s| dh.get_client(s.id()).ok());
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);

        // The keyboard is locked while this runs, so don't query it again.
        let focused_window = focused.and_then(|f| self.window_for_focus(f));
        for window in self.space.elements() {
            window.set_activated(Some(window) == focused_window.as_ref());
            if let Some(toplevel) = window.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
        self.queue_redraw();
    }
}

delegate_seat!(Rayon);

/// Required by cursor-shape-v1, which also serves tablet tools; we have no tablet support.
impl TabletSeatHandler for Rayon {}

// Clients pick cursors by name and the compositor draws them from the theme.
delegate_cursor_shape!(Rayon);

/// Clipboard contents are bridged between Wayland and X11 clients.
impl SelectionHandler for Rayon {
    type SelectionUserData = ();

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.new_selection(ty, source.map(|s| s.mime_types()))
        {
            tracing::warn!("failed to pass selection to XWayland: {err}");
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        _user_data: &(),
    ) {
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.send_selection(ty, mime_type, fd, self.loop_handle.clone())
        {
            tracing::warn!("failed to send selection to XWayland: {err}");
        }
    }
}

impl DataDeviceHandler for Rayon {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for Rayon {}
impl ServerDndGrabHandler for Rayon {}

delegate_data_device!(Rayon);

impl PrimarySelectionHandler for Rayon {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

delegate_primary_selection!(Rayon);

impl DataControlHandler for Rayon {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

delegate_data_control!(Rayon);

impl OutputHandler for Rayon {}

delegate_output!(Rayon);

impl DmabufHandler for Rayon {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let imported = self
            .backend
            .renderer()
            .is_some_and(|renderer| renderer.import_dmabuf(&dmabuf, None).is_ok());
        if imported {
            let _ = notifier.successful::<Rayon>();
        } else {
            notifier.failed();
        }
    }
}

delegate_dmabuf!(Rayon);

/// Lets clients name each other's windows as dialog parents, e.g. GTK apps passing their
/// window to a portal. libportal never sends the request if exporting the handle fails.
impl XdgForeignHandler for Rayon {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.xdg_foreign_state
    }
}

delegate_xdg_foreign!(Rayon);
