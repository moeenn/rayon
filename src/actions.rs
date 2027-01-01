use std::time::Duration;

use smithay::{
    desktop::Window,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    config::{self, MOVE_STEP, RESIZE_STEP},
    state::{Rayon, Switcher, WorkspaceIndicator},
    window::WindowExt,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub const fn delta(self) -> (i32, i32) {
        match self {
            Self::Left => (-1, 0),
            Self::Right => (1, 0),
            Self::Up => (0, -1),
            Self::Down => (0, 1),
        }
    }
}

/// Geometry for a window snapped left or right within `usable_area`, with
/// `WINDOW_GAP` around its outer edges, top and bottom. When an opposite
/// snapped window is present (`paired`), the two windows share one gap at
/// the centre line rather than each leaving their own.
fn snapped_geometry(
    usable_area: Rectangle<i32, smithay::utils::Logical>,
    dir: Direction,
    paired: bool,
) -> Option<Rectangle<i32, smithay::utils::Logical>> {
    let gap = config::WINDOW_GAP.max(0);
    let half = usable_area.size.w / 2;
    let center = usable_area.loc.x + half;
    let y = usable_area.loc.y + gap;
    let height = usable_area.size.h - 2 * gap;
    let (x, width) = match dir {
        Direction::Left => {
            let x = usable_area.loc.x + gap;
            let right = if paired {
                center - gap / 2
            } else {
                center - gap
            };
            (x, right - x)
        }
        Direction::Right => {
            let x = if paired {
                center + (gap - gap / 2)
            } else {
                center + gap
            };
            let right = usable_area.loc.x + usable_area.size.w - gap;
            (x, right - x)
        }
        Direction::Up | Direction::Down => return None,
    };
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rectangle::new(
        Point::from((x, y)),
        Size::from((width, height)),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Swallows a key without doing anything (used for releases of bound keys).
    None,
    SwitcherNext,
    Close,
    ToggleMaximize,
    Minimize,
    Move(Direction),
    /// Tiles the window to the left or right half of the usable area.
    Snap(Direction),
    /// Grows or shrinks the window from its bottom-right corner.
    Resize(Direction),
    SwitchWorkspace(Direction),
    MoveToWorkspace(Direction),
    Spawn(&'static str),
    Exit,
    /// Switches to another virtual terminal (real session only).
    SwitchVt(i32),
}

impl Action {
    /// Whether holding the keybinding keeps repeating the action.
    pub const fn repeats(self) -> bool {
        matches!(self, Self::Move(_) | Self::Resize(_))
    }
}

impl Rayon {
    /// Repeats `action` at the keyboard repeat rate until `stop_key_repeat` is called.
    pub fn start_key_repeat(&mut self, action: Action) {
        self.stop_key_repeat();
        let delay = Duration::from_millis(config::REPEAT_DELAY as u64);
        let interval =
            Duration::from_millis(1000 / u64::from(config::REPEAT_RATE.max(1).unsigned_abs()));
        let token =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), move |_, (), state| {
                    state.run_action(action);
                    TimeoutAction::ToDuration(interval)
                });
        match token {
            Ok(token) => self.key_repeat = Some(token),
            Err(err) => tracing::warn!("failed to start key repeat: {}", err.error),
        }
    }

    pub fn stop_key_repeat(&mut self) {
        if let Some(token) = self.key_repeat.take() {
            self.loop_handle.remove(token);
        }
    }

    fn show_workspace_indicator(&mut self) {
        if let Some(indicator) = self.workspace_indicator.take() {
            self.loop_handle.remove(indicator.timer);
        }
        let timeout =
            Timer::from_duration(Duration::from_millis(config::WORKSPACE_INDICATOR_TIMEOUT));
        let token = self.loop_handle.insert_source(timeout, |_, (), state| {
            if let Some(indicator) = &mut state.workspace_indicator {
                indicator.expired = true;
            }
            state.update_workspace_indicator();
            TimeoutAction::Drop
        });
        match token {
            Ok(timer) => {
                self.workspace_indicator = Some(WorkspaceIndicator {
                    timer,
                    expired: false,
                });
            }
            Err(err) => tracing::warn!("failed to show workspace indicator: {}", err.error),
        }
        self.queue_redraw();
    }

    /// Hides the workspace indicator once its timeout has passed and Alt (held by
    /// both workspace keybindings) is released.
    pub fn update_workspace_indicator(&mut self) {
        let Some(indicator) = &self.workspace_indicator else {
            return;
        };
        let held = self.keyboard.modifier_state().alt;
        if indicator.expired && !held {
            // The timer has already fired and dropped itself.
            self.workspace_indicator = None;
            self.queue_redraw();
        }
    }

    pub fn run_action(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::SwitcherNext => self.switcher_next(),
            Action::Close => {
                if let Some(w) = self.focused_window() {
                    w.close();
                }
            }
            Action::ToggleMaximize => {
                if let Some(w) = self.focused_window() {
                    self.toggle_maximize_with(&w, true);
                }
            }
            Action::Minimize => {
                if let Some(w) = self.focused_window() {
                    self.minimize(&w);
                }
            }
            Action::Move(dir) => self.move_focused(dir),
            Action::Snap(dir) => self.snap_focused(dir),
            Action::Resize(dir) => self.resize_focused(dir),
            Action::SwitchWorkspace(dir) => {
                let target = self.workspaces.neighbour(dir);
                self.switch_workspace(target);
            }
            Action::MoveToWorkspace(dir) => self.move_focused_to_workspace(dir),
            Action::Spawn(cmd) => self.spawn(cmd),
            Action::Exit => self.loop_signal.stop(),
            Action::SwitchVt(vt) => self.backend.change_vt(vt),
        }
    }

    pub fn minimize(&mut self, window: &Window) {
        if self.space.element_location(window).is_none() {
            return;
        }
        let was_focused = self.focused_window().as_ref() == Some(window);
        // Mark it first so the taskbar never sees it as merely unmapped.
        window.with_state(|s| s.minimized = true);
        self.hide_window(window);
        if was_focused {
            self.focus_next_available();
        }
        self.sync_foreign_toplevels();
        self.refresh_pointer_focus(self.pointer_time());
    }

    pub fn set_fullscreen(&mut self, window: &Window, fullscreen: bool) {
        if fullscreen == window.is_fullscreen() {
            return;
        }
        if fullscreen {
            let Some(current) = self.space.element_geometry(window) else {
                return;
            };
            window.with_state(|s| s.fullscreen_saved = Some(current));
            let area = self.output_area();
            window.request_fullscreen(area, true);
            self.move_window(window, area.loc);
            self.focus_window(window);
        } else if let Some(saved) = window.with_state(|s| s.fullscreen_saved.take()) {
            window.request_fullscreen(saved, false);
            if window.is_maximized() {
                window.request_geometry(self.usable_area(), true);
                self.move_window(window, self.usable_area().loc);
            } else {
                self.move_window(window, saved.loc);
            }
        }
        self.sync_foreign_toplevels();
    }

    pub fn toggle_maximize(&mut self, window: &Window) {
        self.toggle_maximize_with(window, false);
    }

    /// `by_key`: triggered by a keybinding, so the change may be outlined first.
    fn toggle_maximize_with(&mut self, window: &Window, by_key: bool) {
        if window.is_fullscreen() {
            return;
        }
        if let Some(saved) = window.with_state(|s| s.saved_geometry.take()) {
            self.set_geometry(window, saved, false, by_key);
        } else {
            let Some(current) = self
                .outline_rect(window)
                .or_else(|| self.space.element_geometry(window))
            else {
                return;
            };
            window.with_state(|s| s.saved_geometry = Some(current));
            self.set_geometry(window, self.usable_area(), true, by_key);
        }
        self.sync_foreign_toplevels();
    }

    /// Drops the maximized state without changing the window's current geometry.
    fn clear_maximized(&mut self, window: &Window) -> Rectangle<i32, smithay::utils::Logical> {
        let geo = self.space.element_geometry(window).unwrap_or_default();
        let was_maximized = window.with_state(|s| {
            s.snap = None;
            s.saved_geometry.take().is_some()
        });
        if was_maximized {
            window.request_geometry(geo, false);
        }
        self.sync_foreign_toplevels();
        geo
    }

    fn move_focused(&mut self, dir: Direction) {
        let Some(w) = self.focused_window().filter(|w| !w.is_fullscreen()) else {
            return;
        };
        let geo = self.clear_maximized(&w);
        let geo = self.outline_rect(&w).unwrap_or(geo);
        let (dx, dy) = dir.delta();
        let loc = geo.loc + Point::from((dx * MOVE_STEP, dy * MOVE_STEP));
        if config::MOVE_SHOW_CONTENT {
            self.move_window(&w, loc);
        } else {
            self.show_outline(&w, Rectangle::new(loc, geo.size), false, true);
        }
    }

    fn snap_focused(&mut self, dir: Direction) {
        let Some(w) = self.focused_window().filter(|w| !w.is_fullscreen()) else {
            return;
        };
        let opposite = match dir {
            Direction::Left => Direction::Right,
            Direction::Right => Direction::Left,
            Direction::Up | Direction::Down => return,
        };
        let usable = self.usable_area();
        // A window snapped to the other side shares the gap at the centre line.
        let partner = self
            .space
            .elements()
            .find(|other| {
                *other != &w
                    && other.with_state(|s| s.snap == Some(opposite) && !s.minimized)
                    && !other.is_maximized()
                    && !other.is_fullscreen()
            })
            .cloned();
        let paired = partner.is_some();
        let Some(area) = snapped_geometry(usable, dir, paired) else {
            return;
        };
        if let Some(partner) = partner
            && let Some(partner_area) = snapped_geometry(usable, opposite, true)
        {
            partner.with_state(|s| s.saved_geometry = None);
            self.set_geometry(&partner, partner_area, false, true);
        }
        // Snapping replaces the maximized state; the new configure unsets it.
        w.with_state(|s| {
            s.saved_geometry = None;
            s.snap = Some(dir);
        });
        self.set_geometry(&w, area, false, true);
        self.sync_foreign_toplevels();
    }

    fn resize_focused(&mut self, dir: Direction) {
        let Some(w) = self.focused_window().filter(|w| !w.is_fullscreen()) else {
            return;
        };
        let geo = self.clear_maximized(&w);
        let mut geo = self.outline_rect(&w).unwrap_or(geo);
        let (dx, dy) = dir.delta();
        let min = w.min_size();
        geo.size.w = (geo.size.w + dx * RESIZE_STEP).max(min.w);
        geo.size.h = (geo.size.h + dy * RESIZE_STEP).max(min.h);
        if config::MOVE_SHOW_CONTENT {
            w.request_geometry(geo, false);
        } else {
            self.show_outline(&w, geo, true, true);
        }
    }

    /// Moves and resizes `window`. Changes made by a keybinding (`by_key`) are only
    /// outlined until the keys are released when `MOVE_SHOW_CONTENT` is off.
    fn set_geometry(
        &mut self,
        window: &Window,
        geo: Rectangle<i32, Logical>,
        maximized: bool,
        by_key: bool,
    ) {
        if config::MOVE_SHOW_CONTENT || !by_key {
            window.request_geometry(geo, maximized);
            self.move_window(window, geo.loc);
        } else {
            self.show_outline(window, geo, true, true);
        }
    }

    pub fn switch_workspace(&mut self, target: usize) {
        if target == self.workspaces.active_index() {
            return;
        }
        self.switcher = None;
        let visible: Vec<_> = self.space.elements().cloned().collect();
        for w in &visible {
            self.hide_window(w);
        }
        self.workspaces.set_active(target);
        // Map least recently used first so the stacking order follows MRU order.
        let windows: Vec<_> = self
            .workspaces
            .current()
            .windows
            .iter()
            .rev()
            .cloned()
            .collect();
        for w in windows.iter().filter(|w| !w.with_state(|s| s.minimized)) {
            self.show_window(w);
        }
        self.focus_next_available();
        self.show_workspace_indicator();
    }

    fn move_focused_to_workspace(&mut self, dir: Direction) {
        let Some(w) = self.focused_window() else {
            return;
        };
        let target = self.workspaces.neighbour(dir);
        if target == self.workspaces.active_index() {
            return;
        }
        self.hide_window(&w);
        self.workspaces.current_mut().remove(&w);
        self.workspaces.get_mut(target).windows.insert(0, w);
        self.switch_workspace(target);
    }

    fn switcher_next(&mut self) {
        if let Some(switcher) = &mut self.switcher {
            switcher.selected = (switcher.selected + 1) % switcher.windows.len();
        } else {
            let windows = self.workspaces.current().windows.clone();
            if windows.is_empty() {
                return;
            }
            let selected = usize::from(windows.len() > 1);
            self.switcher = Some(Switcher { windows, selected });
        }
    }

    /// Called when Alt is released: focuses the selected window.
    pub fn switcher_finish(&mut self) {
        let Some(switcher) = self.switcher.take() else {
            return;
        };
        let Some(w) = switcher.windows.get(switcher.selected).cloned() else {
            return;
        };
        // The window may have left this workspace while the switcher was open.
        if !self.workspaces.current().windows.contains(&w) {
            return;
        }
        if w.with_state(|s| s.minimized) {
            self.show_window(&w);
        }
        self.focus_window(&w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_geometry_leaves_gap_on_all_sides() {
        let area = Rectangle::new((0, 0).into(), (1000, 800).into());
        let gap = config::WINDOW_GAP;
        let left = snapped_geometry(area, Direction::Left, false).unwrap();
        assert_eq!(left.loc, Point::from((gap, gap)));
        assert_eq!(left.size, Size::from((500 - 2 * gap, 800 - 2 * gap)));
        // Right edge leaves the same gap before the centre line.
        assert_eq!(500 - (left.loc.x + left.size.w), gap);

        let right = snapped_geometry(area, Direction::Right, false).unwrap();
        assert_eq!(right.loc, Point::from((500 + gap, gap)));
        assert_eq!(right.size, Size::from((500 - 2 * gap, 800 - 2 * gap)));
        assert_eq!(1000 - (right.loc.x + right.size.w), gap);
    }

    #[test]
    fn paired_snap_windows_share_one_gap() {
        let area = Rectangle::new((10, 20).into(), (1000, 800).into());
        let gap = config::WINDOW_GAP;
        let left = snapped_geometry(area, Direction::Left, true).unwrap();
        let right = snapped_geometry(area, Direction::Right, true).unwrap();
        assert_eq!(left.loc.x - area.loc.x, gap);
        assert_eq!(area.loc.x + area.size.w - (right.loc.x + right.size.w), gap);
        assert_eq!(right.loc.x - (left.loc.x + left.size.w), gap);
        assert_eq!(left.loc.y - area.loc.y, gap);
        assert_eq!(area.loc.y + area.size.h - (left.loc.y + left.size.h), gap);
        assert_eq!(left.size.h, right.size.h);
    }
}
