use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap};

/// Rasterizes single lines of text into premultiplied ARGB8888 pixel buffers.
pub struct TextRenderer {
    font_system: FontSystem,
    cache: SwashCache,
}

impl TextRenderer {
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            cache: SwashCache::new(),
        }
    }

    /// Draws `text` into `pixels` (a `stride`-wide ARGB8888 buffer) with its top-left at `(x0, y0)`,
    /// clipped to `max_width`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        pixels: &mut [u8],
        stride: usize,
        x0: i32,
        y0: i32,
        max_width: i32,
        text: &str,
        family: &str,
        size_px: f32,
        line_height: f32,
        color: u32,
    ) {
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(size_px, line_height));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(Some(max_width as f32), Some(line_height));
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );

        let rows = pixels.len() / stride;
        let color = Color::rgb((color >> 16) as u8, (color >> 8) as u8, color as u8);
        buffer.draw(
            &mut self.font_system,
            &mut self.cache,
            color,
            |x, y, w, h, c| {
                let alpha = c.a() as u32;
                if alpha == 0 {
                    return;
                }
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        let (px, py) = (x + dx, y + dy);
                        if px < 0 || px >= max_width || py < 0 {
                            continue;
                        }
                        let (px, py) = ((x0 + px) as usize, (y0 + py) as usize);
                        if px * 4 >= stride || py >= rows {
                            continue;
                        }
                        let i = py * stride + px * 4;
                        // Source-over blend of a premultiplied pixel (B, G, R, A byte order).
                        let src =
                            [c.b() as u32, c.g() as u32, c.r() as u32].map(|v| v * alpha / 255);
                        let inv = 255 - alpha;
                        pixels[i] = (src[0] + pixels[i] as u32 * inv / 255) as u8;
                        pixels[i + 1] = (src[1] + pixels[i + 1] as u32 * inv / 255) as u8;
                        pixels[i + 2] = (src[2] + pixels[i + 2] as u32 * inv / 255) as u8;
                        pixels[i + 3] = (alpha + pixels[i + 3] as u32 * inv / 255) as u8;
                    }
                }
            },
        );
    }
}
