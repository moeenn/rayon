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
        buffer.set_size(Some(super::px(max_width)), Some(line_height));
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );

        let rows = pixels.len() / stride;
        let [_, r, g, b] = color.to_be_bytes();
        let color = Color::rgb(r, g, b);
        buffer.draw(
            &mut self.font_system,
            &mut self.cache,
            color,
            |x, y, w, h, c| {
                let alpha = u32::from(c.a());
                if alpha == 0 {
                    return;
                }
                for dy in 0..h {
                    for dx in 0..w {
                        let (Some(px), Some(py)) =
                            (x.checked_add_unsigned(dx), y.checked_add_unsigned(dy))
                        else {
                            continue;
                        };
                        if px < 0 || px >= max_width || py < 0 {
                            continue;
                        }
                        let (Ok(px), Ok(py)) = (usize::try_from(x0 + px), usize::try_from(y0 + py))
                        else {
                            continue;
                        };
                        if px * 4 >= stride || py >= rows {
                            continue;
                        }
                        let i = py * stride + px * 4;
                        // Source-over blend of a premultiplied pixel (B, G, R, A byte order).
                        let src = [u32::from(c.b()), u32::from(c.g()), u32::from(c.r())]
                            .map(|v| v * alpha / 255);
                        let inv = 255 - alpha;
                        let blend = |src: u32, dst: u8| {
                            u8::try_from(src + u32::from(dst) * inv / 255).unwrap_or(u8::MAX)
                        };
                        pixels[i] = blend(src[0], pixels[i]);
                        pixels[i + 1] = blend(src[1], pixels[i + 1]);
                        pixels[i + 2] = blend(src[2], pixels[i + 2]);
                        pixels[i + 3] = blend(alpha, pixels[i + 3]);
                    }
                }
            },
        );
    }
}
