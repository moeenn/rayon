use std::borrow::Cow;

use smithay::{
    desktop::{PopupKind, Window, WindowSurface},
    input::{
        Seat,
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Serial},
    wayland::seat::WaylandFocus,
};

use crate::state::Rayon;

/// Anything that can hold keyboard focus: a managed window (Wayland or X11),
/// an open popup menu, or a bare surface such as a layer-shell client or a lock screen.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyboardFocusTarget {
    Window(Window),
    Popup(PopupKind),
    Surface(WlSurface),
}

impl IsAlive for KeyboardFocusTarget {
    fn alive(&self) -> bool {
        match self {
            Self::Window(w) => w.alive(),
            Self::Popup(p) => p.alive(),
            Self::Surface(s) => s.alive(),
        }
    }
}

impl WaylandFocus for KeyboardFocusTarget {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Self::Window(w) => w.wl_surface(),
            Self::Popup(p) => Some(Cow::Borrowed(p.wl_surface())),
            Self::Surface(s) => Some(Cow::Borrowed(s)),
        }
    }
}

impl From<Window> for KeyboardFocusTarget {
    fn from(w: Window) -> Self {
        Self::Window(w)
    }
}

impl From<PopupKind> for KeyboardFocusTarget {
    fn from(p: PopupKind) -> Self {
        Self::Popup(p)
    }
}

impl From<WlSurface> for KeyboardFocusTarget {
    fn from(s: WlSurface) -> Self {
        Self::Surface(s)
    }
}

/// Needed by smithay's popup grabs, which hand keyboard targets to the pointer.
impl From<KeyboardFocusTarget> for WlSurface {
    fn from(target: KeyboardFocusTarget) -> Self {
        target
            .wl_surface()
            .map(Cow::into_owned)
            .expect("popup grab root without a wl_surface")
    }
}

/// Dispatches a `KeyboardTarget` method to the concrete surface type behind the target.
macro_rules! forward {
    ($self:ident, $method:ident($($arg:expr),*)) => {
        match $self {
            KeyboardFocusTarget::Window(w) => match w.underlying_surface() {
                WindowSurface::Wayland(t) => KeyboardTarget::$method(t.wl_surface(), $($arg),*),
                WindowSurface::X11(x) => KeyboardTarget::$method(x, $($arg),*),
            },
            KeyboardFocusTarget::Popup(p) => KeyboardTarget::$method(p.wl_surface(), $($arg),*),
            KeyboardFocusTarget::Surface(s) => KeyboardTarget::$method(s, $($arg),*),
        }
    };
}

impl KeyboardTarget<Rayon> for KeyboardFocusTarget {
    fn enter(
        &self,
        seat: &Seat<Rayon>,
        data: &mut Rayon,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        forward!(self, enter(seat, data, keys, serial));
    }

    fn leave(&self, seat: &Seat<Rayon>, data: &mut Rayon, serial: Serial) {
        forward!(self, leave(seat, data, serial));
    }

    fn key(
        &self,
        seat: &Seat<Rayon>,
        data: &mut Rayon,
        key: KeysymHandle<'_>,
        state: smithay::backend::input::KeyState,
        serial: Serial,
        time: u32,
    ) {
        forward!(self, key(seat, data, key, state, serial, time));
    }

    fn modifiers(
        &self,
        seat: &Seat<Rayon>,
        data: &mut Rayon,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        forward!(self, modifiers(seat, data, modifiers, serial));
    }
}
