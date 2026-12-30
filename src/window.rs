use std::{cell::RefCell, sync::Arc};

use smithay::{
    desktop::{Window, WindowSurface},
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{compositor::with_states, shell::xdg::SurfaceCachedState},
};

use crate::{actions::Direction, config::MIN_WINDOW_SIZE, grabs::ResizeAnchor, icon::Icon};

/// Compositor-side bookkeeping attached to every managed window.
#[derive(Debug, Default)]
pub struct WindowState {
    /// Geometry to restore when un-maximizing. `Some` means the window is maximized.
    pub saved_geometry: Option<Rectangle<i32, Logical>>,
    /// Geometry to restore when leaving fullscreen. `Some` means the window is fullscreen.
    pub fullscreen_saved: Option<Rectangle<i32, Logical>>,
    pub minimized: bool,
    /// Set through xdg-dialog: the window blocks input to its parent, which then
    /// hands keyboard focus over to it.
    pub modal: bool,
    /// Side the window was snapped to, if any.
    pub snap: Option<Direction>,
    /// Where the window was last mapped, so it can be restored after being
    /// hidden by minimizing or switching workspaces.
    pub location: Point<i32, Logical>,
    /// Set while the window is resized with the pointer, and until it commits the final size.
    pub resize_anchor: Option<ResizeAnchor>,
}

pub trait WindowExt {
    fn with_state<T>(&self, f: impl FnOnce(&mut WindowState) -> T) -> T;
    fn is_maximized(&self) -> bool;
    fn is_fullscreen(&self) -> bool;
    /// Whether the compositor draws rounded corners, a border and a shadow for this window.
    fn is_decorated(&self) -> bool;
    fn title(&self) -> String;
    fn app_id(&self) -> String;
    /// The icon set through xdg-toplevel-icon, if any.
    fn icon(&self) -> Option<Arc<Icon>>;
    fn min_size(&self) -> Size<i32, Logical>;
    /// The client's maximum size; 0 in a dimension means unbounded.
    fn max_size(&self) -> Size<i32, Logical>;
    /// Asks the client to take on a new size (and, for X11, position).
    fn request_geometry(&self, geometry: Rectangle<i32, Logical>, maximized: bool);
    fn request_fullscreen(&self, geometry: Rectangle<i32, Logical>, fullscreen: bool);
    /// Tells the client an interactive resize is in progress.
    fn set_resizing(&self, resizing: bool);
    fn close(&self);
}

impl WindowExt for Window {
    fn with_state<T>(&self, f: impl FnOnce(&mut WindowState) -> T) -> T {
        let state = self
            .user_data()
            .get_or_insert(|| RefCell::new(WindowState::default()));
        f(&mut state.borrow_mut())
    }

    fn is_maximized(&self) -> bool {
        self.with_state(|s| s.saved_geometry.is_some())
    }

    fn is_fullscreen(&self) -> bool {
        self.with_state(|s| s.fullscreen_saved.is_some())
    }

    fn is_decorated(&self) -> bool {
        let override_redirect = self
            .x11_surface()
            .is_some_and(smithay::xwayland::X11Surface::is_override_redirect);
        !override_redirect && !self.is_fullscreen()
    }

    fn title(&self) -> String {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                let Some(data) = states
                    .data_map
                    .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok())
                else {
                    return String::new();
                };
                data.title
                    .clone()
                    .filter(|t| !t.is_empty())
                    .or_else(|| data.app_id.clone())
                    .unwrap_or_default()
            }),
            WindowSurface::X11(x) => {
                let title = x.title();
                if title.is_empty() { x.class() } else { title }
            }
        }
    }

    fn app_id(&self) -> String {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                states
                    .data_map
                    .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok())
                    .and_then(|data| data.app_id.clone())
                    .unwrap_or_default()
            }),
            WindowSurface::X11(x) => {
                let class = x.class();
                if class.is_empty() {
                    x.instance()
                } else {
                    class
                }
            }
        }
    }

    fn icon(&self) -> Option<Arc<Icon>> {
        crate::icon::surface_icon(self.toplevel()?.wl_surface())
    }

    fn min_size(&self) -> Size<i32, Logical> {
        let client_min = match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .min_size
            }),
            WindowSurface::X11(x) => x.min_size().unwrap_or_default(),
        };
        (
            client_min.w.max(MIN_WINDOW_SIZE),
            client_min.h.max(MIN_WINDOW_SIZE),
        )
            .into()
    }

    fn max_size(&self) -> Size<i32, Logical> {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .max_size
            }),
            WindowSurface::X11(x) => x.max_size().unwrap_or_default(),
        }
    }

    fn request_geometry(&self, geometry: Rectangle<i32, Logical>, maximized: bool) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => {
                t.with_pending_state(|state| {
                    state.size = Some(geometry.size);
                    if maximized {
                        state.states.set(xdg_toplevel::State::Maximized);
                    } else {
                        state.states.unset(xdg_toplevel::State::Maximized);
                    }
                });
                if t.is_initial_configure_sent() {
                    t.send_pending_configure();
                }
            }
            WindowSurface::X11(x) => {
                let _ = x.set_maximized(maximized);
                let _ = x.configure(geometry);
            }
        }
    }

    fn request_fullscreen(&self, geometry: Rectangle<i32, Logical>, fullscreen: bool) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => {
                t.with_pending_state(|state| {
                    state.size = Some(geometry.size);
                    if fullscreen {
                        state.states.set(xdg_toplevel::State::Fullscreen);
                    } else {
                        state.states.unset(xdg_toplevel::State::Fullscreen);
                    }
                });
                if t.is_initial_configure_sent() {
                    t.send_pending_configure();
                }
            }
            WindowSurface::X11(x) => {
                let _ = x.set_fullscreen(fullscreen);
                let _ = x.configure(geometry);
            }
        }
    }

    fn set_resizing(&self, resizing: bool) {
        // X11 has no equivalent state.
        let Some(t) = self.toplevel() else {
            return;
        };
        t.with_pending_state(|state| {
            if resizing {
                state.states.set(xdg_toplevel::State::Resizing);
            } else {
                state.states.unset(xdg_toplevel::State::Resizing);
            }
        });
        if t.is_initial_configure_sent() {
            t.send_pending_configure();
        }
    }

    fn close(&self) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => t.send_close(),
            WindowSurface::X11(x) => {
                let _ = x.close();
            }
        }
    }
}
