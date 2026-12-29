use smithay::desktop::Window;

use crate::actions::Direction;

/// A single workspace. Windows are kept in most-recently-used order:
/// index 0 is the window that was focused last.
#[derive(Debug, Default)]
pub struct Workspace {
    pub windows: Vec<Window>,
}

impl Workspace {
    /// Moves `window` to the front of the MRU list.
    pub fn touch(&mut self, window: &Window) {
        if let Some(idx) = self.windows.iter().position(|w| w == window) {
            let w = self.windows.remove(idx);
            self.windows.insert(0, w);
        }
    }

    pub fn remove(&mut self, window: &Window) -> bool {
        let before = self.windows.len();
        self.windows.retain(|w| w != window);
        self.windows.len() != before
    }
}

/// Workspaces arranged in a `columns × rows` grid, stored row-major.
#[derive(Debug)]
pub struct Workspaces {
    columns: usize,
    rows: usize,
    active: usize,
    list: Vec<Workspace>,
}

impl Workspaces {
    pub fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns,
            rows,
            active: 0,
            list: (0..columns * rows).map(|_| Workspace::default()).collect(),
        }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn set_active(&mut self, index: usize) {
        self.active = index;
    }

    pub fn current(&self) -> &Workspace {
        &self.list[self.active]
    }

    pub fn current_mut(&mut self) -> &mut Workspace {
        &mut self.list[self.active]
    }

    pub fn get_mut(&mut self, index: usize) -> &mut Workspace {
        &mut self.list[index]
    }

    /// Index of the workspace that holds `window`, if any.
    pub fn index_of(&self, window: &Window) -> Option<usize> {
        self.list
            .iter()
            .position(|ws| ws.windows.iter().any(|w| w == window))
    }

    /// The workspace next to the active one in `dir`, wrapping around at the grid edges.
    pub fn neighbour(&self, dir: Direction) -> usize {
        let (columns, rows) = (self.columns, self.rows);
        let (col, row) = (self.active % columns, self.active / columns);
        let (col, row) = match dir {
            Direction::Left => ((col + columns - 1) % columns, row),
            Direction::Right => ((col + 1) % columns, row),
            Direction::Up => (col, (row + rows - 1) % rows),
            Direction::Down => (col, (row + 1) % rows),
        };
        row * columns + col
    }

    pub fn all_windows(&self) -> impl Iterator<Item = &Window> {
        self.list.iter().flat_map(|ws| ws.windows.iter())
    }

    /// Removes `window` from whichever workspace holds it.
    pub fn remove(&mut self, window: &Window) {
        for ws in &mut self.list {
            if ws.remove(window) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_wraps_horizontally() {
        let mut ws = Workspaces::new(3, 2);
        ws.set_active(2);
        assert_eq!(ws.neighbour(Direction::Right), 0);
        ws.set_active(0);
        assert_eq!(ws.neighbour(Direction::Left), 2);
        ws.set_active(5);
        assert_eq!(ws.neighbour(Direction::Right), 3);
    }

    #[test]
    fn navigation_wraps_vertically() {
        let mut ws = Workspaces::new(3, 2);
        ws.set_active(1);
        assert_eq!(ws.neighbour(Direction::Up), 4);
        ws.set_active(4);
        assert_eq!(ws.neighbour(Direction::Down), 1);
        assert_eq!(ws.neighbour(Direction::Up), 1);
    }
}
