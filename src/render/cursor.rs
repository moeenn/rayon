use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Point, Transform},
};
use xcursor::CursorTheme;

/// Every shape a client can ask for through cursor-shape-v1.
const SHAPES: [CursorIcon; 36] = [
    CursorIcon::Default,
    CursorIcon::ContextMenu,
    CursorIcon::Help,
    CursorIcon::Pointer,
    CursorIcon::Progress,
    CursorIcon::Wait,
    CursorIcon::Cell,
    CursorIcon::Crosshair,
    CursorIcon::Text,
    CursorIcon::VerticalText,
    CursorIcon::Alias,
    CursorIcon::Copy,
    CursorIcon::Move,
    CursorIcon::NoDrop,
    CursorIcon::NotAllowed,
    CursorIcon::Grab,
    CursorIcon::Grabbing,
    CursorIcon::EResize,
    CursorIcon::NResize,
    CursorIcon::NeResize,
    CursorIcon::NwResize,
    CursorIcon::SResize,
    CursorIcon::SeResize,
    CursorIcon::SwResize,
    CursorIcon::WResize,
    CursorIcon::EwResize,
    CursorIcon::NsResize,
    CursorIcon::NeswResize,
    CursorIcon::NwseResize,
    CursorIcon::ColResize,
    CursorIcon::RowResize,
    CursorIcon::AllScroll,
    CursorIcon::ZoomIn,
    CursorIcon::ZoomOut,
    CursorIcon::DndAsk,
    CursorIcon::AllResize,
];

/// A compositor-drawn pointer image.
#[derive(Clone)]
pub struct CursorImage {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

/// Every cursor shape in the user's theme, loaded up front so switching shapes never
/// touches the disk.
pub struct Cursors {
    images: Vec<(CursorIcon, CursorImage)>,
    default: CursorImage,
}

impl Cursors {
    pub fn load() -> Self {
        let theme_name = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(24u32);
        let theme = CursorTheme::load(&theme_name);

        let images: Vec<_> = SHAPES
            .iter()
            .filter_map(|&icon| Some((icon, CursorImage::from_theme(&theme, size, icon)?)))
            .collect();
        let default = if let Some((_, image)) =
            images.iter().find(|(icon, _)| *icon == CursorIcon::Default)
        {
            image.clone()
        } else {
            tracing::warn!("cursor theme not found, using fallback cursor");
            CursorImage::fallback()
        };
        Self { images, default }
    }

    /// The image for `icon`, or the default arrow if the theme lacks it.
    pub fn get(&self, icon: CursorIcon) -> &CursorImage {
        self.images
            .iter()
            .find(|(i, _)| *i == icon)
            .map_or(&self.default, |(_, image)| image)
    }

    pub fn default(&self) -> &CursorImage {
        &self.default
    }
}

impl CursorImage {
    /// Loads `icon` by its CSS name, falling back to the legacy X11 names.
    fn from_theme(theme: &CursorTheme, size: u32, icon: CursorIcon) -> Option<Self> {
        let path = std::iter::once(icon.name())
            .chain(icon.alt_names().iter().copied())
            .find_map(|name| theme.load_icon(name))?;
        let data = std::fs::read(path).ok()?;
        let images = xcursor::parser::parse_xcursor(&data)?;
        let image = images.iter().min_by_key(|img| img.size.abs_diff(size))?;

        let buffer = MemoryRenderBuffer::from_slice(
            &image.pixels_rgba,
            Fourcc::Abgr8888,
            (
                i32::try_from(image.width).ok()?,
                i32::try_from(image.height).ok()?,
            ),
            1,
            Transform::Normal,
            None,
        );
        Some(Self {
            buffer,
            hotspot: (
                i32::try_from(image.xhot).ok()?,
                i32::try_from(image.yhot).ok()?,
            )
                .into(),
        })
    }

    /// A simple white arrow with a black outline.
    fn fallback() -> Self {
        const SIDE: i32 = 16;
        const SIZE: usize = SIDE.unsigned_abs() as usize;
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
            (SIDE, SIDE),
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
