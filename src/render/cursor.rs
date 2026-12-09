use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::{Logical, Point, Transform},
};

use crate::grabs::Edges;

/// The default pointer image, used when no client has set a cursor surface.
#[derive(Clone)]
pub struct DefaultCursor {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

impl DefaultCursor {
    pub fn load() -> Self {
        Self::named(&["left_ptr", "default"]).unwrap_or_else(|| {
            tracing::warn!("cursor theme not found, using fallback cursor");
            Self::fallback()
        })
    }

    /// Loads the first of `names` found in the user's cursor theme.
    pub fn named(names: &[&str]) -> Option<Self> {
        let theme = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(24u32);
        Self::from_theme(&theme, size, names)
    }

    fn from_theme(theme: &str, size: u32, names: &[&str]) -> Option<Self> {
        let theme = xcursor::CursorTheme::load(theme);
        let path = names.iter().find_map(|name| theme.load_icon(name))?;
        let data = std::fs::read(path).ok()?;
        let images = xcursor::parser::parse_xcursor(&data)?;
        let image = images
            .iter()
            .min_by_key(|img| (img.size as i32 - size as i32).abs())?;

        let buffer = MemoryRenderBuffer::from_slice(
            &image.pixels_rgba,
            Fourcc::Abgr8888,
            (image.width as i32, image.height as i32),
            1,
            Transform::Normal,
            None,
        );
        Some(Self {
            buffer,
            hotspot: (image.xhot as i32, image.yhot as i32).into(),
        })
    }

    /// A simple white arrow with a black outline.
    fn fallback() -> Self {
        const SIZE: usize = 16;
        let mut pixels = vec![0u8; SIZE * SIZE * 4];
        for y in 0..SIZE {
            for x in 0..=y.min(SIZE - 1) {
                if x > y / 2 + 4 && y > 10 {
                    continue;
                }
                let edge = x == 0 || x == y || y == SIZE - 1;
                let v = if edge { 0 } else { 255 };
                let i = (y * SIZE + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let buffer = MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Abgr8888,
            (SIZE as i32, SIZE as i32),
            1,
            Transform::Normal,
            None,
        );
        Self {
            buffer,
            hotspot: (0, 0).into(),
        }
    }
}

/// Cursors shown while hovering over or dragging a window edge.
pub struct ResizeCursors(Vec<(Edges, DefaultCursor)>);

impl ResizeCursors {
    /// Edges missing from the theme use `fallback`.
    pub fn load(fallback: &DefaultCursor) -> Self {
        Self(
            Edges::ALL
                .iter()
                .map(|&edges| {
                    let cursor = DefaultCursor::named(edges.cursor_names())
                        .unwrap_or_else(|| fallback.clone());
                    (edges, cursor)
                })
                .collect(),
        )
    }

    pub fn get(&self, edges: Edges) -> Option<&DefaultCursor> {
        self.0.iter().find(|(e, _)| *e == edges).map(|(_, c)| c)
    }
}
