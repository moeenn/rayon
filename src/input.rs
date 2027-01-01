use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    desktop::{Window, WindowSurfaceType, layer_map_for_output},
    input::{
        keyboard::{FilterResult, ModifiersState, keysyms},
        pointer::{AxisFrame, ButtonEvent, Focus, GrabStartData, MotionEvent, RelativeMotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::shell::wlr_layer::{KeyboardInteractivity, Layer},
};

use crate::{
    actions::Action,
    config::{self, KEYBINDINGS},
    focus::KeyboardFocusTarget,
    grabs::{Edges, MoveGrab, ResizeAnchor, ResizeGrab},
    state::Rayon,
    window::WindowExt,
};

pub const BTN_LEFT: u32 = 0x110;

fn modifier_mask(mods: &ModifiersState) -> u8 {
    let mut mask = 0;
    if mods.logo {
        mask |= config::LOGO;
    }
    if mods.ctrl {
        mask |= config::CTRL;
    }
    if mods.alt {
        mask |= config::ALT;
    }
    if mods.shift {
        mask |= config::SHIFT;
    }
    mask
}

/// Under the pointer: either a window or a bare surface (layer shell, lock screen).
enum Under {
    Window(Window),
    Layer(WlSurface, KeyboardInteractivity),
    Other,
}

impl Rayon {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event } => self.on_keyboard::<I>(&event),
            InputEvent::PointerMotion { event } => self.on_pointer_motion_relative::<I>(&event),
            InputEvent::PointerMotionAbsolute { event } => {
                let area = self.output_area();
                let pos = event.position_transformed(area.size) + area.loc.to_f64();
                self.on_pointer_motion(pos, event.time_msec());
            }
            InputEvent::PointerButton { event } => self.on_pointer_button::<I>(&event),
            InputEvent::PointerAxis { event } => self.on_pointer_axis::<I>(&event),
            _ => {}
        }
    }

    fn on_keyboard<I: InputBackend>(&mut self, event: &I::KeyboardKeyEvent) {
        let serial = SERIAL_COUNTER.next_serial();
        let time = Event::time_msec(event);
        let key_state = event.state();
        let keyboard = self.keyboard.clone();
        // libinput sends no repeats, so any key change ends a held keybinding.
        self.stop_key_repeat();

        let action = keyboard.input(
            self,
            event.key_code(),
            key_state,
            serial,
            time,
            |state, mods, handle| {
                let keycode = handle.raw_code();
                if key_state == KeyState::Pressed {
                    // VT switching must work even while locked.
                    let vt = handle.modified_sym().raw();
                    if (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&vt)
                        && let Ok(n) = i32::try_from(vt - keysyms::KEY_XF86Switch_VT_1 + 1)
                    {
                        state.suppressed_keys.push(keycode);
                        return FilterResult::Intercept(Action::SwitchVt(n));
                    }
                    if state.lock.is_locked() {
                        return FilterResult::Forward;
                    }
                    let mask = modifier_mask(mods);
                    for sym in handle.raw_syms() {
                        if let Some(binding) = KEYBINDINGS
                            .iter()
                            .find(|b| b.mods == mask && b.keysym == sym.raw())
                        {
                            state.suppressed_keys.push(keycode);
                            return FilterResult::Intercept(binding.action);
                        }
                    }
                } else if let Some(idx) = state.suppressed_keys.iter().position(|k| *k == keycode) {
                    state.suppressed_keys.remove(idx);
                    return FilterResult::Intercept(Action::None);
                }
                FilterResult::Forward
            },
        );

        if let Some(action) = action {
            self.run_action(action);
            if action.repeats() {
                self.start_key_repeat(action);
            }
        }

        if self.switcher.is_some() && !keyboard.modifier_state().alt {
            self.switcher_finish();
        }
        self.update_workspace_indicator();
        self.update_keyboard_outlines(modifier_mask(&keyboard.modifier_state()) != 0);
    }

    /// Runs a pointer operation that may call into a grab callback. Smithay holds the
    /// pointer lock for the duration of such a call, so code running inside a grab must
    /// not touch `self.pointer` again (it would deadlock).
    pub(crate) fn dispatch_pointer<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.pointer_dispatch_depth += 1;
        let result = f(self);
        self.pointer_dispatch_depth -= 1;
        result
    }

    fn on_pointer_motion_relative<I: InputBackend>(&mut self, event: &I::PointerMotionEvent) {
        let pointer = self.pointer.clone();
        let area = self.output_area().to_f64();
        let mut pos = pointer.current_location() + event.delta();
        pos.x = pos.x.clamp(area.loc.x, area.loc.x + area.size.w - 1.0);
        pos.y = pos.y.clamp(area.loc.y, area.loc.y + area.size.h - 1.0);

        let under = self.pointer_focus_at(pos);
        self.dispatch_pointer(|state| {
            pointer.relative_motion(
                state,
                under,
                &RelativeMotionEvent {
                    delta: event.delta(),
                    delta_unaccel: event.delta_unaccel(),
                    utime: event.time(),
                },
            );
        });
        self.on_pointer_motion(pos, event.time_msec());
    }

    fn on_pointer_motion(&mut self, pos: Point<f64, Logical>, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        let pointer = self.pointer.clone();
        let under = self.pointer_focus_at(pos);
        self.dispatch_pointer(|state| {
            pointer.motion(
                state,
                under,
                &MotionEvent {
                    location: pos,
                    serial,
                    time,
                },
            );
            pointer.frame(state);
        });
    }

    fn on_pointer_button<I: InputBackend>(&mut self, event: &I::PointerButtonEvent) {
        let serial = SERIAL_COUNTER.next_serial();
        let button = event.button_code();
        let state = event.state();
        let pointer = self.pointer.clone();

        // A click dismisses the switcher, so releasing Alt doesn't override the clicked focus.
        let dismissed_switcher = state == ButtonState::Pressed && self.switcher.take().is_some();
        if dismissed_switcher {
            self.queue_redraw();
        }
        // The stack or workspace may have changed since the last motion (Alt-Tab,
        // switching workspaces, a new window): make sure the button goes to what is
        // actually under the pointer now, not the surface that used to be there.
        self.refresh_pointer_focus(event.time_msec());

        if state == ButtonState::Pressed && !pointer.is_grabbed() && !self.lock.is_locked() {
            if button == BTN_LEFT
                && !dismissed_switcher
                && let Some((window, edges)) = self.resize_edge_under(pointer.current_location())
            {
                self.focus_window(&window);
                self.start_resize_grab(window, edges, serial, button);
                return;
            }
            match self.element_under(pointer.current_location()) {
                Under::Window(window) => {
                    self.focus_window(&window);
                    let alt = self.keyboard.modifier_state().alt;
                    if alt && !dismissed_switcher && button == BTN_LEFT && window.is_decorated() {
                        self.start_move_grab(window, serial, button);
                        return;
                    }
                }
                Under::Layer(surface, interactivity)
                    if interactivity != KeyboardInteractivity::None =>
                {
                    self.set_keyboard_focus(Some(KeyboardFocusTarget::Surface(surface)));
                }
                _ => {}
            }
        }

        self.dispatch_pointer(|rayon| {
            pointer.button(
                rayon,
                &ButtonEvent {
                    button,
                    state,
                    serial,
                    time: event.time_msec(),
                },
            );
            pointer.frame(rayon);
        });
    }

    fn on_pointer_axis<I: InputBackend>(&mut self, event: &I::PointerAxisEvent) {
        let source = event.source();
        let amount = |axis| {
            event
                .amount(axis)
                .unwrap_or_else(|| event.amount_v120(axis).unwrap_or(0.0) * 15.0 / 120.0)
        };

        let sign = if config::NATURAL_SCROLLING { -1.0 } else { 1.0 };

        let mut frame = AxisFrame::new(event.time_msec()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let value = amount(axis);
            if value != 0.0 {
                frame = frame.value(axis, value * sign);
                if let Some(discrete) = event.amount_v120(axis) {
                    #[expect(clippy::cast_possible_truncation, reason = "v120 steps are whole")]
                    let discrete = (discrete * sign) as i32;
                    frame = frame.v120(axis, discrete);
                }
            }
            if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                frame = frame.stop(axis);
            }
        }

        let pointer = self.pointer.clone();
        // Scroll goes to whatever is under the cursor now, without focusing it, even if
        // the stack changed (workspace switch, raise, new window) since the last motion.
        // Resize edges don't swallow it: scrollbars usually sit right on a window's edge,
        // and the resize cursor still wins over whatever cursor the client sets.
        if !pointer.is_grabbed() {
            let pos = pointer.current_location();
            self.pointer_focus_at(pos);
            let under = self.surface_under(pos);
            if under.as_ref().map(|(s, _)| s) != pointer.current_focus().as_ref() {
                self.dispatch_pointer(|rayon| {
                    pointer.motion(
                        rayon,
                        under,
                        &MotionEvent {
                            location: pos,
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                        },
                    );
                });
            }
        }
        self.dispatch_pointer(|rayon| {
            pointer.axis(rayon, frame);
            pointer.frame(rayon);
        });
    }

    /// Re-checks what is under the pointer and updates pointer focus if it changed.
    pub(crate) fn refresh_pointer_focus(&mut self, time: u32) {
        // A pointer event is already being dispatched and holds the pointer lock.
        if self.pointer_dispatch_depth > 0 {
            return;
        }
        let pointer = self.pointer.clone();
        if pointer.is_grabbed() {
            return;
        }
        let pos = pointer.current_location();
        let under = self.pointer_focus_at(pos);
        if under.as_ref().map(|(s, _)| s) == pointer.current_focus().as_ref() {
            return;
        }
        self.dispatch_pointer(|rayon| {
            pointer.motion(
                rayon,
                under,
                &MotionEvent {
                    location: pos,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(rayon);
        });
    }

    /// A timestamp for pointer events synthesized outside of an input event.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "timestamps wrap, as the kernel's do"
    )]
    pub(crate) fn pointer_time(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }

    /// Layers drawn above windows; a fullscreen window covers the top layer.
    fn top_layers(&self) -> &'static [Layer] {
        if self.focused_window().is_some_and(|w| w.is_fullscreen()) {
            &[Layer::Overlay]
        } else {
            &[Layer::Overlay, Layer::Top]
        }
    }

    fn layer_surface_under(
        &self,
        layers: &[Layer],
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>, KeyboardInteractivity)> {
        let output = self.output()?;
        let output_loc = self.output_area().loc;
        let map = layer_map_for_output(output);
        for layer in layers {
            let local = pos - output_loc.to_f64();
            if let Some(surface) = map.layer_under(*layer, local) {
                let geo = map.layer_geometry(surface)?;
                if let Some((s, offset)) =
                    surface.surface_under(local - geo.loc.to_f64(), WindowSurfaceType::ALL)
                {
                    let interactivity = surface.cached_state().keyboard_interactivity;
                    return Some((s, (offset + geo.loc + output_loc).to_f64(), interactivity));
                }
            }
        }
        None
    }

    fn window_surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(Window, WlSurface, Point<f64, Logical>)> {
        self.space
            .element_under(pos)
            .and_then(|(window, location)| {
                window
                    .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                    .map(|(surface, offset)| {
                        (window.clone(), surface, (offset + location).to_f64())
                    })
            })
    }

    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.lock.is_locked() {
            let surface = self.lock.surface()?.wl_surface().clone();
            return Some((surface, self.output_area().loc.to_f64()));
        }
        if let Some((s, loc, _)) = self.layer_surface_under(self.top_layers(), pos) {
            return Some((s, loc));
        }
        if let Some((_, s, loc)) = self.window_surface_under(pos) {
            return Some((s, loc));
        }
        self.layer_surface_under(&[Layer::Bottom, Layer::Background], pos)
            .map(|(s, loc, _)| (s, loc))
    }

    fn element_under(&self, pos: Point<f64, Logical>) -> Under {
        if let Some((s, _, i)) = self.layer_surface_under(self.top_layers(), pos) {
            return Under::Layer(s, i);
        }
        if let Some((window, _, _)) = self.window_surface_under(pos) {
            return Under::Window(window);
        }
        if let Some((s, _, i)) = self.layer_surface_under(&[Layer::Bottom, Layer::Background], pos)
        {
            return Under::Layer(s, i);
        }
        Under::Other
    }

    /// Where pointer focus goes at `pos`: nowhere while over a window's resize edge,
    /// so the compositor's resize cursor shows instead of the client's.
    fn pointer_focus_at(
        &mut self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        // Grabs decide focus themselves and manage the override while they run.
        if !self.pointer.is_grabbed() {
            let edges = self.resize_edge_under(pos).map(|(_, edges)| edges);
            if edges != self.cursor_override {
                self.cursor_override = edges;
                self.queue_redraw();
            }
        }
        match self.cursor_override {
            Some(_) => None,
            None => self.surface_under(pos),
        }
    }

    /// The window whose border (± `RESIZE_HANDLE_SIZE`) is under `pos`, and which of its edges.
    fn resize_edge_under(&self, pos: Point<f64, Logical>) -> Option<(Window, Edges)> {
        if self.lock.is_locked()
            || self.switcher.is_some()
            || self.layer_surface_under(self.top_layers(), pos).is_some()
        {
            return None;
        }
        let hit = self.space.element_under(pos).map(|(w, _)| w.clone());
        let inner = f64::from(config::RESIZE_HANDLE_SIZE);
        let outer = f64::from(config::BORDER_WIDTH + config::RESIZE_HANDLE_SIZE);

        // Topmost first: a window's content hides the edges of windows below it.
        for window in self.space.elements().rev() {
            if window.is_decorated()
                && !window.is_maximized()
                && let Some(geo) = self.space.element_geometry(window)
            {
                let geo = geo.to_f64();
                let (x, y) = (pos.x - geo.loc.x, pos.y - geo.loc.y);
                let (w, h) = (geo.size.w, geo.size.h);
                if x >= -outer && y >= -outer && x < w + outer && y < h + outer {
                    let mut edges = Edges::NONE;
                    if x < inner {
                        edges = edges.union(Edges::LEFT);
                    } else if x >= w - inner {
                        edges = edges.union(Edges::RIGHT);
                    }
                    if y < inner {
                        edges = edges.union(Edges::TOP);
                    } else if y >= h - inner {
                        edges = edges.union(Edges::BOTTOM);
                    }
                    if !edges.is_empty() {
                        return Some((window.clone(), edges));
                    }
                }
            }
            if hit.as_ref() == Some(window) {
                return None;
            }
        }
        None
    }

    /// The button press a client's move/resize request belongs to, if it is still held.
    /// X11 requests carry no serial, so any held button counts for them.
    fn client_grab_start(&self, serial: Option<Serial>) -> Option<GrabStartData<Rayon>> {
        let pointer = self.pointer.clone();
        if serial.is_some_and(|serial| !pointer.has_grab(serial)) {
            return None;
        }
        pointer.grab_start_data()
    }

    /// A client asked to be moved (e.g. dragging a client-drawn title bar).
    pub fn client_move_request(&mut self, window: Window, serial: Option<Serial>) {
        let Some(start) = self.client_grab_start(serial) else {
            return;
        };
        if !window.is_decorated() {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        self.start_move_grab(window, serial, start.button);
    }

    /// A client asked to be resized (e.g. dragging a client-drawn border).
    pub fn client_resize_request(&mut self, window: Window, serial: Option<Serial>, edges: Edges) {
        let Some(start) = self.client_grab_start(serial) else {
            return;
        };
        if !window.is_decorated() || window.is_maximized() || edges.is_empty() {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        self.start_resize_grab(window, edges, serial, start.button);
    }

    /// `Alt` + left-drag: moves the window under the pointer.
    fn start_move_grab(&mut self, window: Window, serial: Serial, button: u32) {
        let pointer = self.pointer.clone();
        let pos = pointer.current_location();

        let mut initial_location = self.space.element_location(&window).unwrap_or_default();
        // Dragging a window cancels its snapped state; dragging a maximized window
        // restores its size under the pointer.
        if let Some(saved) = window.with_state(|s| {
            s.snap = None;
            s.saved_geometry.take()
        }) {
            let pos = pos.to_i32_floor::<i32>();
            initial_location = Point::from((pos.x - saved.size.w / 2, pos.y - 10));
            window.request_geometry(Rectangle::new(initial_location, saved.size), false);
            self.move_window(&window, initial_location);
        }

        if !config::MOVE_SHOW_CONTENT {
            let rect = Rectangle::new(initial_location, window.geometry().size);
            self.show_outline(&window, rect, false, false);
        }
        let grab = MoveGrab {
            start_data: GrabStartData {
                focus: None,
                button,
                location: pos,
            },
            window,
            initial_location,
        };
        self.dispatch_pointer(|rayon| pointer.set_grab(rayon, grab, serial, Focus::Clear));
    }

    /// Left-drag on a window border: resizes the window from `edges`.
    fn start_resize_grab(&mut self, window: Window, edges: Edges, serial: Serial, button: u32) {
        let Some(initial) = self.space.element_geometry(&window) else {
            return;
        };
        let anchor = ResizeAnchor {
            edges,
            initial,
            finished: false,
        };
        window.with_state(|s| {
            s.snap = None;
            s.resize_anchor = Some(anchor);
        });
        window.set_resizing(true);
        self.cursor_override = Some(edges);
        if !config::MOVE_SHOW_CONTENT {
            self.show_outline(&window, initial, false, false);
        }

        let pointer = self.pointer.clone();
        let grab = ResizeGrab {
            start_data: GrabStartData {
                focus: None,
                button,
                location: pointer.current_location(),
            },
            window,
            anchor,
        };
        self.dispatch_pointer(|rayon| pointer.set_grab(rayon, grab, serial, Focus::Clear));
    }

    /// Keeps a window's anchored edges in place as it commits new sizes during a resize.
    pub fn apply_resize_anchor(&mut self, window: &Window) {
        let Some(anchor) = window.with_state(|s| s.resize_anchor) else {
            return;
        };
        if anchor.finished {
            window.with_state(|s| s.resize_anchor = None);
        }
        let loc = anchor.location(window.geometry().size);
        if self
            .space
            .element_location(window)
            .is_some_and(|current| current != loc)
        {
            self.move_window(window, loc);
        }
    }
}
