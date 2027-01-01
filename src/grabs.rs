use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, CursorIcon, GestureHoldBeginEvent, GestureHoldEndEvent,
        GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
        GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    xwayland::xwm,
};

use crate::{config, state::Rayon, window::WindowExt};

/// The edges of a window being resized, using xdg-shell's bit values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edges(u32);

impl Edges {
    pub const NONE: Self = Self(0);
    pub const TOP: Self = Self(1);
    pub const BOTTOM: Self = Self(2);
    pub const LEFT: Self = Self(4);
    pub const RIGHT: Self = Self(8);
    pub const TOP_LEFT: Self = Self(1 | 4);
    pub const TOP_RIGHT: Self = Self(1 | 8);
    pub const BOTTOM_LEFT: Self = Self(2 | 4);
    pub const BOTTOM_RIGHT: Self = Self(2 | 8);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The cursor shown while hovering over or dragging these edges.
    pub fn cursor_icon(self) -> CursorIcon {
        match self {
            Self::TOP => CursorIcon::NResize,
            Self::BOTTOM => CursorIcon::SResize,
            Self::LEFT => CursorIcon::WResize,
            Self::RIGHT => CursorIcon::EResize,
            Self::TOP_LEFT => CursorIcon::NwResize,
            Self::TOP_RIGHT => CursorIcon::NeResize,
            Self::BOTTOM_LEFT => CursorIcon::SwResize,
            Self::BOTTOM_RIGHT => CursorIcon::SeResize,
            _ => CursorIcon::Default,
        }
    }
}

impl From<xdg_toplevel::ResizeEdge> for Edges {
    fn from(edge: xdg_toplevel::ResizeEdge) -> Self {
        Self(u32::from(edge) & 0xf)
    }
}

impl From<xwm::ResizeEdge> for Edges {
    fn from(edge: xwm::ResizeEdge) -> Self {
        match edge {
            xwm::ResizeEdge::Top => Self::TOP,
            xwm::ResizeEdge::Bottom => Self::BOTTOM,
            xwm::ResizeEdge::Left => Self::LEFT,
            xwm::ResizeEdge::Right => Self::RIGHT,
            xwm::ResizeEdge::TopLeft => Self::TOP_LEFT,
            xwm::ResizeEdge::TopRight => Self::TOP_RIGHT,
            xwm::ResizeEdge::BottomLeft => Self::BOTTOM_LEFT,
            xwm::ResizeEdge::BottomRight => Self::BOTTOM_RIGHT,
        }
    }
}

/// Keeps the edges opposite the ones being dragged in place while a window is resized.
#[derive(Debug, Clone, Copy)]
pub struct ResizeAnchor {
    pub edges: Edges,
    pub initial: Rectangle<i32, Logical>,
    /// The grab has ended; the anchor is dropped after the client's next commit.
    pub finished: bool,
}

impl ResizeAnchor {
    /// Where the window must sit at `size` for its anchored edges to stay put.
    pub fn location(&self, size: Size<i32, Logical>) -> Point<i32, Logical> {
        let mut loc = self.initial.loc;
        if self.edges.contains(Edges::LEFT) {
            loc.x += self.initial.size.w - size.w;
        }
        if self.edges.contains(Edges::TOP) {
            loc.y += self.initial.size.h - size.h;
        }
        loc
    }
}

/// Forwards the grab methods that need no special handling.
macro_rules! forward_pointer_grab {
    () => {
        fn relative_motion(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            focus: Option<(WlSurface, Point<f64, Logical>)>,
            event: &RelativeMotionEvent,
        ) {
            handle.relative_motion(data, focus, event);
        }

        fn button(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &ButtonEvent,
        ) {
            handle.button(data, event);
            if handle.current_pressed().is_empty() {
                handle.unset_grab(self, data, event.serial, event.time, true);
            }
        }

        fn axis(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            details: AxisFrame,
        ) {
            handle.axis(data, details);
        }

        fn frame(&mut self, data: &mut Rayon, handle: &mut PointerInnerHandle<'_, Rayon>) {
            handle.frame(data);
        }

        fn gesture_swipe_begin(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GestureSwipeBeginEvent,
        ) {
            handle.gesture_swipe_begin(data, event);
        }

        fn gesture_swipe_update(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GestureSwipeUpdateEvent,
        ) {
            handle.gesture_swipe_update(data, event);
        }

        fn gesture_swipe_end(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GestureSwipeEndEvent,
        ) {
            handle.gesture_swipe_end(data, event);
        }

        fn gesture_pinch_begin(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GesturePinchBeginEvent,
        ) {
            handle.gesture_pinch_begin(data, event);
        }

        fn gesture_pinch_update(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GesturePinchUpdateEvent,
        ) {
            handle.gesture_pinch_update(data, event);
        }

        fn gesture_pinch_end(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GesturePinchEndEvent,
        ) {
            handle.gesture_pinch_end(data, event);
        }

        fn gesture_hold_begin(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GestureHoldBeginEvent,
        ) {
            handle.gesture_hold_begin(data, event);
        }

        fn gesture_hold_end(
            &mut self,
            data: &mut Rayon,
            handle: &mut PointerInnerHandle<'_, Rayon>,
            event: &GestureHoldEndEvent,
        ) {
            handle.gesture_hold_end(data, event);
        }

        fn start_data(&self) -> &GrabStartData<Rayon> {
            &self.start_data
        }
    };
}

/// Moves a window with the pointer until all buttons are released.
pub struct MoveGrab {
    pub start_data: GrabStartData<Rayon>,
    pub window: Window,
    pub initial_location: Point<i32, Logical>,
}

impl PointerGrab<Rayon> for MoveGrab {
    fn motion(
        &mut self,
        data: &mut Rayon,
        handle: &mut PointerInnerHandle<'_, Rayon>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        // No client gets pointer focus while dragging.
        handle.motion(data, None, event);
        let delta = event.location - self.start_data.location;
        let location = (self.initial_location.to_f64() + delta).to_i32_round();
        if config::MOVE_SHOW_CONTENT {
            data.move_window(&self.window, location);
        } else {
            let rect = Rectangle::new(location, self.window.geometry().size);
            data.show_outline(&self.window, rect, false, false);
        }
    }

    forward_pointer_grab!();

    fn unset(&mut self, data: &mut Rayon) {
        data.finish_outline(&self.window);
    }
}

/// Resizes a window from the grabbed edges until all buttons are released.
pub struct ResizeGrab {
    pub start_data: GrabStartData<Rayon>,
    pub window: Window,
    pub anchor: ResizeAnchor,
}

impl PointerGrab<Rayon> for ResizeGrab {
    fn motion(
        &mut self,
        data: &mut Rayon,
        handle: &mut PointerInnerHandle<'_, Rayon>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = (event.location - self.start_data.location).to_i32_round::<i32>();
        let edges = self.anchor.edges;
        let mut size = self.anchor.initial.size;
        if edges.contains(Edges::LEFT) {
            size.w -= delta.x;
        } else if edges.contains(Edges::RIGHT) {
            size.w += delta.x;
        }
        if edges.contains(Edges::TOP) {
            size.h -= delta.y;
        } else if edges.contains(Edges::BOTTOM) {
            size.h += delta.y;
        }

        // A max of 0 means unbounded.
        let (min, max) = (self.window.min_size(), self.window.max_size());
        size.w = size.w.max(min.w);
        size.h = size.h.max(min.h);
        if max.w > 0 {
            size.w = size.w.min(max.w.max(min.w));
        }
        if max.h > 0 {
            size.h = size.h.min(max.h.max(min.h));
        }

        let loc = self.anchor.location(size);
        if !config::MOVE_SHOW_CONTENT {
            data.show_outline(&self.window, Rectangle::new(loc, size), true, false);
            return;
        }
        // X11 clients are positioned along with their size; Wayland ones are
        // moved as they commit the new size (see `Rayon::apply_resize_anchor`).
        if self.window.x11_surface().is_some() {
            data.move_window(&self.window, loc);
        }
        self.window
            .request_geometry(Rectangle::new(loc, size), false);
    }

    forward_pointer_grab!();

    fn unset(&mut self, data: &mut Rayon) {
        data.cursor_override = None;
        // Apply the outline's geometry the same way `motion` does with content shown.
        if let Some(outline) = data.take_outline(&self.window) {
            if self.window.x11_surface().is_some() {
                data.move_window(&self.window, outline.rect.loc);
            }
            self.window.request_geometry(outline.rect, false);
        }
        self.window.set_resizing(false);
        self.window.with_state(|s| {
            if let Some(anchor) = &mut s.resize_anchor {
                anchor.finished = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_edges_convert() {
        let edges = Edges::from(xdg_toplevel::ResizeEdge::TopLeft);
        assert_eq!(edges, Edges::TOP_LEFT);
        assert!(edges.contains(Edges::TOP) && edges.contains(Edges::LEFT));
        assert!(!edges.contains(Edges::RIGHT));
        assert!(Edges::from(xdg_toplevel::ResizeEdge::None).is_empty());
    }

    #[test]
    fn anchor_keeps_opposite_edges_fixed() {
        let initial = Rectangle::new((100, 100).into(), (400, 300).into());
        let anchor = |edges| ResizeAnchor {
            edges,
            initial,
            finished: false,
        };
        let size = Size::from((350, 250));
        assert_eq!(anchor(Edges::TOP_LEFT).location(size), (150, 150).into());
        assert_eq!(
            anchor(Edges::BOTTOM_RIGHT).location(size),
            (100, 100).into()
        );
        assert_eq!(anchor(Edges::TOP_RIGHT).location(size), (100, 150).into());
    }
}
