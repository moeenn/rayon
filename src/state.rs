use std::{cell::RefCell, ffi::OsString, process::Stdio, sync::Arc, time::Instant};

use smithay::{
    backend::renderer::element::solid::SolidColorBuffer,
    desktop::{
        PopupManager, Space, Window, WindowSurface, find_popup_root_surface, layer_map_for_output,
        space::SpaceElement,
    },
    input::{
        Seat, SeatState,
        keyboard::{KeyboardHandle, Keycode, XkbConfig},
        pointer::{CursorImageStatus, PointerHandle},
    },
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
            generic::Generic,
        },
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        cursor_shape::CursorShapeManagerState,
        dmabuf::DmabufState,
        output::OutputManagerState,
        seat::WaylandFocus,
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        session_lock::{LockSurface, SessionLockManagerState},
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{XdgShellState, decoration::XdgDecorationState, dialog::XdgDialogState},
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        xdg_activation::XdgActivationState,
        xdg_foreign::XdgForeignState,
        xdg_toplevel_icon::XdgToplevelIconManager,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::{X11Wm, XWayland, XWaylandEvent},
};

use crate::{
    backend::Backend,
    config,
    focus::KeyboardFocusTarget,
    grabs::Edges,
    handlers::{
        foreign_toplevel::ForeignToplevelState, gamma::GammaState, output_power::OutputPowerState,
        screencopy::PendingCopy,
    },
    outline::Outline,
    render::{SwitcherCache, cursor::Cursors, shaders::Shaders, text::TextRenderer},
    spawn::{run, spawn},
    window::WindowExt,
    workspace::Workspaces,
};

pub struct Rayon {
    pub start_time: Instant,
    pub display_handle: DisplayHandle,
    pub loop_handle: LoopHandle<'static, Rayon>,
    pub loop_signal: LoopSignal,
    pub socket_name: OsString,
    pub backend: Backend,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub xdg_decoration_state: XdgDecorationState,
    pub xdg_dialog_state: XdgDialogState,
    pub layer_shell_state: WlrLayerShellState,
    pub session_lock_state: SessionLockManagerState,
    pub xwayland_shell_state: XWaylandShellState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Rayon>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: DataControlState,
    pub xdg_foreign_state: XdgForeignState,
    pub xdg_activation_state: XdgActivationState,
    pub cursor_shape_state: CursorShapeManagerState,
    pub xdg_toplevel_icon_manager: XdgToplevelIconManager,
    pub gamma_state: GammaState,
    pub output_power_state: OutputPowerState,
    pub foreign_toplevel_state: ForeignToplevelState,
    pub popups: PopupManager,

    pub seat: Seat<Self>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer: PointerHandle<Self>,
    pub space: Space<Window>,
    pub workspaces: Workspaces,
    /// Toplevels that have not committed a buffer yet and so cannot be placed.
    pub pending_windows: Vec<Window>,
    pub switcher: Option<Switcher>,
    /// Keys whose press triggered a keybinding; their release is swallowed too.
    pub suppressed_keys: Vec<Keycode>,
    /// Timer repeating a held move/resize keybinding.
    pub key_repeat: Option<RegistrationToken>,
    pub workspace_indicator: Option<WorkspaceIndicator>,
    /// Windows being moved or resized while `MOVE_SHOW_CONTENT` is off.
    pub outlines: Vec<Outline>,
    pub lock: LockState,
    /// Last known usable area, to notice when layer-shell exclusive zones change.
    pub last_usable_area: Rectangle<i32, Logical>,

    pub xwm: Option<X11Wm>,
    pub xdisplay: Option<u32>,
    /// Startup commands run once `XWayland` is ready (or failed), only in a real session.
    pub pending_startup_commands: bool,

    pub cursor_status: CursorImageStatus,
    /// Nonzero while a pointer event is being dispatched. Smithay holds the pointer
    /// lock across grab callbacks, so code called from them must not touch the pointer.
    pub pointer_dispatch_depth: u32,
    pub cursors: Cursors,
    /// Set while the pointer is over (or dragging) a window edge: shows a resize
    /// cursor in place of whatever the client asked for.
    pub cursor_override: Option<Edges>,
    pub shaders: Option<Shaders>,
    pub text: RefCell<TextRenderer>,
    pub switcher_cache: RefCell<Option<SwitcherCache>>,
    pub lock_background: RefCell<SolidColorBuffer>,
    pub pending_screencopies: Vec<PendingCopy>,
}

/// Alt-Tab state while Alt is held.
#[derive(Debug)]
pub struct Switcher {
    pub windows: Vec<Window>,
    pub selected: usize,
}

/// The workspace grid shown after switching workspaces.
#[derive(Debug)]
pub struct WorkspaceIndicator {
    pub timer: RegistrationToken,
    /// The minimum display time has passed; it hides once the keys are released.
    pub expired: bool,
}

#[derive(Debug, Default)]
pub enum LockState {
    #[default]
    Unlocked,
    /// Locked; holds the lock client's surface once it has created one.
    Locked(Option<LockSurface>),
}

impl LockState {
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Locked(_))
    }

    pub fn surface(&self) -> Option<&LockSurface> {
        match self {
            Self::Locked(surface) => surface.as_ref(),
            Self::Unlocked => None,
        }
    }
}

impl Rayon {
    pub fn new(event_loop: &mut EventLoop<'static, Self>, display: Display<Self>) -> Self {
        let dh = display.handle();

        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let xdg_dialog_state = XdgDialogState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let data_control_state =
            DataControlState::new::<Self, _>(&dh, Some(&primary_selection_state), |_| true);
        let xdg_foreign_state = XdgForeignState::new::<Self>(&dh);
        let xdg_activation_state = XdgActivationState::new::<Self>(&dh);
        let cursor_shape_state = CursorShapeManagerState::new::<Self>(&dh);
        let mut xdg_toplevel_icon_manager = XdgToplevelIconManager::new::<Self>(&dh);
        xdg_toplevel_icon_manager.add_icon_size(config::SWITCHER_ICON_SIZE);
        let gamma_state = GammaState::new(&dh);
        let output_power_state = OutputPowerState::new(&dh);
        let foreign_toplevel_state = ForeignToplevelState::new::<Self>(&dh);
        crate::handlers::screencopy::init(&dh);

        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        let keyboard = seat
            .add_keyboard(
                XkbConfig::default(),
                config::REPEAT_DELAY,
                config::REPEAT_RATE,
            )
            .expect("failed to initialize keyboard");
        let pointer = seat.add_pointer();

        let socket_name = Self::init_wayland_listener(display, event_loop);
        let cursors = Cursors::load();

        Self {
            start_time: Instant::now(),
            display_handle: dh,
            loop_handle: event_loop.handle(),
            loop_signal: event_loop.get_signal(),
            socket_name,
            backend: Backend::None,
            compositor_state,
            xdg_shell_state,
            xdg_decoration_state,
            xdg_dialog_state,
            layer_shell_state,
            session_lock_state,
            xwayland_shell_state,
            shm_state,
            dmabuf_state: DmabufState::new(),
            output_manager_state,
            seat_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            xdg_foreign_state,
            xdg_activation_state,
            cursor_shape_state,
            xdg_toplevel_icon_manager,
            gamma_state,
            output_power_state,
            foreign_toplevel_state,
            popups: PopupManager::default(),
            seat,
            keyboard,
            pointer,
            space: Space::default(),
            workspaces: Workspaces::new(config::WORKSPACE_COLUMNS, config::WORKSPACE_ROWS),
            pending_windows: Vec::new(),
            switcher: None,
            suppressed_keys: Vec::new(),
            key_repeat: None,
            workspace_indicator: None,
            outlines: Vec::new(),
            lock: LockState::Unlocked,
            last_usable_area: Rectangle::default(),
            xwm: None,
            xdisplay: None,
            pending_startup_commands: false,
            cursor_status: CursorImageStatus::default_named(),
            pointer_dispatch_depth: 0,
            cursors,
            cursor_override: None,
            shaders: None,
            text: RefCell::new(TextRenderer::new()),
            switcher_cache: RefCell::new(None),
            lock_background: RefCell::new(SolidColorBuffer::default()),
            pending_screencopies: Vec::new(),
        }
    }

    fn init_wayland_listener(display: Display<Self>, event_loop: &mut EventLoop<Self>) -> OsString {
        let listening_socket =
            ListeningSocketSource::new_auto().expect("failed to create wayland socket");
        let socket_name = listening_socket.socket_name().to_os_string();
        let handle = event_loop.handle();

        handle
            .insert_source(listening_socket, move |client_stream, (), state| {
                if let Err(err) = state
                    .display_handle
                    .insert_client(client_stream, Arc::new(ClientState::default()))
                {
                    tracing::warn!("failed to insert client: {err}");
                }
            })
            .expect("failed to init wayland listener");

        handle
            .insert_source(
                Generic::new(display, Interest::READ, Mode::Level),
                |_, display, state| {
                    // Safety: the display is never dropped while the source is alive.
                    unsafe {
                        if let Err(err) = display.get_mut().dispatch_clients(state) {
                            tracing::warn!("failed to dispatch clients: {err}");
                        }
                    }
                    Ok(PostAction::Continue)
                },
            )
            .expect("failed to init wayland display source");

        socket_name
    }

    pub fn start_xwayland(&mut self) {
        let result = XWayland::spawn(
            &self.display_handle,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::null(),
            |_| (),
        );
        let (xwayland, client) = match result {
            Ok(x) => x,
            Err(err) => {
                tracing::error!("failed to start XWayland: {err}");
                self.run_startup_commands();
                return;
            }
        };

        let inserted =
            self.loop_handle
                .insert_source(xwayland, move |event, (), state| match event {
                    XWaylandEvent::Ready {
                        x11_socket,
                        display_number,
                    } => {
                        match X11Wm::start_wm(state.loop_handle.clone(), x11_socket, client.clone())
                        {
                            Ok(wm) => state.xwm = Some(wm),
                            Err(err) => {
                                tracing::error!("failed to start the X11 window manager: {err}");
                            }
                        }
                        state.xdisplay = Some(display_number);
                        tracing::info!("XWayland ready on DISPLAY=:{display_number}");
                        state.run_startup_commands();
                    }
                    XWaylandEvent::Error => {
                        tracing::error!("XWayland exited during startup");
                        state.run_startup_commands();
                    }
                });
        if let Err(err) = inserted {
            tracing::error!("failed to watch XWayland: {}", err.error);
        }
    }

    fn run_startup_commands(&mut self) {
        if std::mem::take(&mut self.pending_startup_commands) {
            // D-Bus-activated services (portals, notification daemons) get their environment
            // from systemd, not from us. Export it first, then restart the portal in case it
            // was activated earlier with a stale or missing environment.
            // Off the event loop: the restarted portal connects back to us, so waiting for it
            // here deadlocks the session (no input, no rendering) whenever a portal was running.
            let socket_name = self.socket_name.clone();
            let xdisplay = self.xdisplay;
            std::thread::spawn(move || {
                run(
                    "dbus-update-activation-environment --systemd \
                     WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
                     && systemctl --user try-restart xdg-desktop-portal.service",
                    &socket_name,
                    xdisplay,
                );
                for cmd in config::STARTUP_COMMANDS {
                    spawn(cmd, &socket_name, xdisplay);
                }
            });
        }
    }

    pub fn spawn(&self, cmd: &str) {
        spawn(cmd, &self.socket_name, self.xdisplay);
    }

    pub fn output(&self) -> Option<&Output> {
        self.space.outputs().next()
    }

    pub fn output_area(&self) -> Rectangle<i32, Logical> {
        self.output()
            .and_then(|o| self.space.output_geometry(o))
            .unwrap_or_default()
    }

    /// Area of the output windows may occupy: the output minus layer-shell exclusive zones.
    pub fn usable_area(&self) -> Rectangle<i32, Logical> {
        let Some(output) = self.output() else {
            return Rectangle::default();
        };
        let output_loc = self.output_area().loc;
        let mut zone = layer_map_for_output(output).non_exclusive_zone();
        zone.loc += output_loc;
        zone
    }

    pub fn focused_window(&self) -> Option<Window> {
        let focus = self.keyboard.current_focus()?;
        self.window_for_focus(&focus)
    }

    /// The window a focus target belongs to; popups resolve to their parent window.
    pub fn window_for_focus(&self, target: &KeyboardFocusTarget) -> Option<Window> {
        match target {
            KeyboardFocusTarget::Window(w) => Some(w.clone()),
            KeyboardFocusTarget::Popup(popup) => {
                let root = find_popup_root_surface(popup).ok()?;
                self.window_for_surface(&root)
            }
            KeyboardFocusTarget::Surface(_) => None,
        }
    }

    pub fn set_keyboard_focus(&mut self, target: Option<KeyboardFocusTarget>) {
        let serial = SERIAL_COUNTER.next_serial();
        self.keyboard.clone().set_focus(self, target, serial);
        self.sync_foreign_toplevels();
    }

    /// Gives keyboard focus to `window`, raises it (below its own dialogs) and marks it
    /// most recently used. A modal dialog of `window` takes the focus in its place.
    pub fn focus_window(&mut self, window: &Window) {
        self.raise_window(window);
        let target = self
            .modal_dialog_of(window)
            .unwrap_or_else(|| window.clone());
        // What `raise_element(.., true)` does, without restacking the target above its dialogs.
        for w in self.space.elements() {
            w.set_activate(w == &target);
        }
        let workspace = self.workspaces.current_mut();
        workspace.touch(window);
        workspace.touch(&target);
        if !self.lock.is_locked() {
            self.set_keyboard_focus(Some(target.into()));
        }
        // Raising the window may have covered a different window under the pointer.
        self.refresh_pointer_focus(self.pointer_time());
    }

    /// Raises `window` to the top of the stack, then its dialogs above it.
    fn raise_window(&mut self, window: &Window) {
        self.space.raise_element(window, false);
        self.raise_x11(window);
        self.raise_dialogs_of(window);
    }

    fn raise_x11(&mut self, window: &Window) {
        if let Some(x) = window.x11_surface()
            && let Some(xwm) = self.xwm.as_mut()
        {
            let _ = xwm.raise_window(x);
        }
    }

    /// Raises the mapped dialogs of `window`, and theirs, above it, keeping their order.
    fn raise_dialogs_of(&mut self, window: &Window) {
        // Doubles as a guard against parent cycles, which X11 clients can create.
        let mut raised = vec![window.clone()];
        let mut next = 0;
        while let Some(parent) = raised.get(next).cloned() {
            next += 1;
            let dialogs: Vec<_> = self
                .space
                .elements()
                .filter(|w| !raised.contains(w) && self.parent_of(w).as_ref() == Some(&parent))
                .cloned()
                .collect();
            for dialog in dialogs {
                self.space.raise_element(&dialog, false);
                self.raise_x11(&dialog);
                raised.push(dialog);
            }
        }
    }

    /// The mapped window `window` is a dialog of: its xdg parent, or the window
    /// an X11 client named in `WM_TRANSIENT_FOR`.
    fn parent_of(&self, window: &Window) -> Option<Window> {
        match window.underlying_surface() {
            WindowSurface::Wayland(t) => {
                let parent = t.parent()?;
                self.space
                    .elements()
                    .find(|w| w.wl_surface().as_deref() == Some(&parent))
                    .cloned()
            }
            WindowSurface::X11(x) => {
                let parent = x.is_transient_for()?;
                self.space
                    .elements()
                    .find(|w| w.x11_surface().is_some_and(|p| p.window_id() == parent))
                    .cloned()
            }
        }
    }

    /// The topmost modal dialog blocking `window`, following modal dialogs of dialogs.
    fn modal_dialog_of(&self, window: &Window) -> Option<Window> {
        let mut chain = vec![window.clone()];
        while let Some(modal) = self
            .space
            .elements()
            .rev()
            .find(|w| {
                w.with_state(|s| s.modal)
                    && !chain.contains(w)
                    && self.parent_of(w).as_ref() == chain.last()
            })
            .cloned()
        {
            chain.push(modal);
        }
        chain.pop().filter(|w| w != window)
    }

    /// Focuses the most recently used visible window on the current workspace, if any.
    pub fn focus_next_available(&mut self) {
        if self.lock.is_locked() {
            return;
        }
        let next = self
            .workspaces
            .current()
            .windows
            .iter()
            .find(|w| !w.with_state(|s| s.minimized))
            .cloned();
        if let Some(w) = next {
            self.focus_window(&w);
        } else {
            self.set_keyboard_focus(None);
            self.refresh_pointer_focus(self.pointer_time());
        }
    }

    /// Where a window that was maximized before it first appeared goes when un-maximized:
    /// two thirds of the usable area, centred.
    pub fn default_restore_geometry(&self) -> Rectangle<i32, Logical> {
        let area = self.usable_area();
        let size = Size::from((area.size.w * 2 / 3, area.size.h * 2 / 3));
        Rectangle::new(
            area.loc + Point::from(((area.size.w - size.w) / 2, (area.size.h - size.h) / 2)),
            size,
        )
    }

    /// Puts a freshly created window on screen, centred in the usable area.
    pub fn place_new_window(&mut self, window: &Window) {
        let area = self.usable_area();
        let size = window.geometry().size;
        let loc = Point::from((
            area.loc.x + ((area.size.w - size.w) / 2).max(0),
            area.loc.y + ((area.size.h - size.h) / 2).max(0),
        ));
        self.workspaces
            .current_mut()
            .windows
            .insert(0, window.clone());
        self.move_window(window, loc);
        self.focus_window(window);
    }

    /// Moves a mapped window, keeping X11 clients informed of their position.
    /// The window keeps its place in the stack.
    pub fn move_window(&mut self, window: &Window, loc: Point<i32, Logical>) {
        window.with_state(|s| s.location = loc);
        // `map_element` puts the window on top, so raise what was above it again.
        let above: Vec<_> = self
            .space
            .elements()
            .skip_while(|w| *w != window)
            .skip(1)
            .cloned()
            .collect();
        self.space.map_element(window.clone(), loc, false);
        for w in &above {
            self.space.raise_element(w, false);
        }
        if let Some(x) = window.x11_surface() {
            let _ = x.configure(Rectangle::new(loc, window.geometry().size));
        }
        self.sync_foreign_toplevels();
        self.refresh_pointer_focus(self.pointer_time());
    }

    /// Hides a window without forgetting where it was.
    pub fn hide_window(&mut self, window: &Window) {
        if let Some(loc) = self.space.element_location(window) {
            window.with_state(|s| s.location = loc);
        }
        self.space.unmap_elem(window);
        self.sync_foreign_toplevels();
    }

    /// Maps a hidden window back at its remembered location.
    pub fn show_window(&mut self, window: &Window) {
        let loc = window.with_state(|s| {
            s.minimized = false;
            s.location
        });
        self.space.map_element(window.clone(), loc, false);
        self.raise_dialogs_of(window);
        self.sync_foreign_toplevels();
    }

    /// Forgets a window that has been destroyed or unmapped by its client.
    pub fn remove_window(&mut self, window: &Window) {
        let was_focused = self.focused_window().as_ref() == Some(window);
        self.pending_windows.retain(|w| w != window);
        self.outlines.retain(|o| o.window != *window);
        self.workspaces.remove(window);
        self.space.unmap_elem(window);
        if let Some(switcher) = &mut self.switcher {
            switcher.windows.retain(|w| w != window);
            if switcher.windows.is_empty() {
                self.switcher = None;
            } else {
                switcher.selected %= switcher.windows.len();
            }
        }
        if was_focused {
            self.focus_next_available();
        }
        self.sync_foreign_toplevels();
        self.refresh_pointer_focus(self.pointer_time());
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.workspaces
            .all_windows()
            .chain(self.pending_windows.iter())
            .chain(self.space.elements())
            .find(|w| w.wl_surface().as_deref() == Some(surface))
            .cloned()
    }

    /// Asks the backend for another frame soon.
    pub fn queue_redraw(&mut self) {
        crate::backend::queue_redraw(self);
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
