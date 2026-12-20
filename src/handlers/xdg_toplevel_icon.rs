use smithay::{
    delegate_xdg_toplevel_icon,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    wayland::xdg_toplevel_icon::XdgToplevelIconHandler,
};

use crate::state::Rayon;

/// Window icons, shown in the Alt-Tab switcher. The icon is decoded when the
/// toplevel commits it (see the compositor handler).
impl XdgToplevelIconHandler for Rayon {
    fn set_icon(&mut self, _toplevel: XdgToplevel, wl_surface: WlSurface) {
        crate::icon::mark_pending(&wl_surface);
    }
}

delegate_xdg_toplevel_icon!(Rayon);
