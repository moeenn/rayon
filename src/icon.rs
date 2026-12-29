//! Window icons set through xdg-toplevel-icon, scaled once for the switcher.

use std::{
    cell::RefCell,
    fs::File,
    io::BufReader,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use smithay::{
    reexports::wayland_server::protocol::{wl_buffer::WlBuffer, wl_shm, wl_surface::WlSurface},
    wayland::{
        compositor::with_states, shm::with_buffer_contents,
        xdg_toplevel_icon::ToplevelIconCachedState,
    },
};

use crate::config::SWITCHER_ICON_SIZE;

/// `SWITCHER_ICON_SIZE` for indexing pixel buffers.
const ICON_SIZE: usize = SWITCHER_ICON_SIZE.unsigned_abs() as usize;

/// A `SWITCHER_ICON_SIZE` square of premultiplied ARGB8888 pixels.
pub struct Icon {
    /// Unique per decoded icon, so caches can tell icons apart without comparing pixels.
    pub id: u64,
    pub pixels: Vec<u8>,
}

/// Icon state kept in a toplevel surface's data map.
#[derive(Default)]
struct SurfaceIcon {
    /// The client set a new icon, which takes effect on its next commit.
    pending: bool,
    icon: Option<Arc<Icon>>,
}

pub fn mark_pending(surface: &WlSurface) {
    with_states(surface, |states| {
        states
            .data_map
            .get_or_insert(|| RefCell::new(SurfaceIcon::default()))
            .borrow_mut()
            .pending = true;
    });
}

/// Decodes a newly committed icon. Returns whether the surface's icon changed.
pub fn apply_pending(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        let Some(data) = states.data_map.get::<RefCell<SurfaceIcon>>() else {
            return false;
        };
        let mut data = data.borrow_mut();
        if !std::mem::take(&mut data.pending) {
            return false;
        }
        let mut cached = states.cached_state.get::<ToplevelIconCachedState>();
        let current = cached.current();
        data.icon = from_buffers(current.buffers())
            .or_else(|| current.icon_name().and_then(from_theme))
            .map(|pixels| {
                static NEXT_ID: AtomicU64 = AtomicU64::new(1);
                Arc::new(Icon {
                    id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    pixels,
                })
            });
        true
    })
}

pub fn surface_icon(surface: &WlSurface) -> Option<Arc<Icon>> {
    with_states(surface, |states| {
        states
            .data_map
            .get::<RefCell<SurfaceIcon>>()
            .and_then(|data| data.borrow().icon.clone())
    })
}

/// Uses the smallest buffer at least as large as the switcher icon, else the largest.
fn from_buffers(buffers: &[(WlBuffer, i32)]) -> Option<Vec<u8>> {
    let buffer = buffers
        .iter()
        .filter_map(|(buffer, _scale)| {
            let width = with_buffer_contents(buffer, |_, _, data| data.width).ok()?;
            Some((buffer, width))
        })
        .min_by_key(|&(_, w)| (w < SWITCHER_ICON_SIZE, (w - SWITCHER_ICON_SIZE).abs()))?
        .0;
    read_shm(buffer).map(|(pixels, w, h)| scale(&pixels, w, h))
}

/// Copies an ARGB8888 or XRGB8888 shm buffer out as tightly packed ARGB8888.
fn read_shm(buffer: &WlBuffer) -> Option<(Vec<u8>, usize, usize)> {
    with_buffer_contents(buffer, |ptr, len, data| {
        let opaque = match data.format {
            wl_shm::Format::Argb8888 => false,
            wl_shm::Format::Xrgb8888 => true,
            _ => return None,
        };
        let (w, h, stride, offset) = (
            usize::try_from(data.width).ok()?,
            usize::try_from(data.height).ok()?,
            usize::try_from(data.stride).ok()?,
            usize::try_from(data.offset).ok()?,
        );
        if w == 0 || h == 0 || stride < w * 4 || offset + stride * h > len {
            return None;
        }
        let mut pixels = vec![0u8; w * h * 4];
        for row in 0..h {
            // Safety: in bounds of the pool, checked above. The client may write to it
            // concurrently, which at worst garbles the icon.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    ptr.add(offset + row * stride),
                    pixels.as_mut_ptr().add(row * w * 4),
                    w * 4,
                );
            }
        }
        if opaque {
            pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|p| p[3] = 255);
        }
        Some((pixels, w, h))
    })
    .ok()
    .flatten()
}

/// Looks `name` up as a PNG in the hicolor theme or the legacy pixmaps directory.
fn from_theme(name: &str) -> Option<Vec<u8>> {
    // Sizes to try, best first: exact, then larger (scaled down cleanly), then smaller.
    const SIZES: [i32; 10] = [20, 24, 32, 48, 64, 96, 128, 256, 22, 16];

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".local/share")));
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let dirs: Vec<PathBuf> = data_home
        .into_iter()
        .chain(data_dirs.split(':').map(PathBuf::from))
        .collect();

    let file = format!("{name}.png");
    SIZES
        .iter()
        .flat_map(|s| {
            dirs.iter()
                .map(move |d| d.join(format!("icons/hicolor/{s}x{s}/apps")))
        })
        .chain(dirs.iter().map(|d| d.join("pixmaps")))
        .map(|dir| dir.join(&file))
        .find_map(|path| read_png(&path))
        .map(|(pixels, w, h)| scale(&pixels, w, h))
}

/// Decodes a PNG into premultiplied ARGB8888.
fn read_png(path: &std::path::Path) -> Option<(Vec<u8>, usize, usize)> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let rgba: Vec<[u8; 4]> = match info.color_type {
        png::ColorType::Rgba => buf.as_chunks::<4>().0.to_vec(),
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[v, a]| [v, v, v, a])
            .collect(),
        png::ColorType::Grayscale => buf.iter().map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    let pixels = rgba
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let premul = |v: u8| u8::try_from(u32::from(v) * u32::from(a) / 255).unwrap_or(u8::MAX);
            [premul(b), premul(g), premul(r), a]
        })
        .collect();
    Some((
        pixels,
        usize::try_from(info.width).ok()?,
        usize::try_from(info.height).ok()?,
    ))
}

/// Resamples ARGB8888 pixels to the switcher icon size, averaging each source box.
fn scale(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let size = ICON_SIZE;
    let mut out = vec![0u8; size * size * 4];
    for dy in 0..size {
        let y0 = dy * h / size;
        let y1 = ((dy + 1) * h / size).max(y0 + 1);
        for dx in 0..size {
            let x0 = dx * w / size;
            let x1 = ((dx + 1) * w / size).max(x0 + 1);
            let mut sum = [0usize; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    for c in 0..4 {
                        sum[c] += usize::from(src[i + c]);
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let o = (dy * size + dx) * 4;
            for c in 0..4 {
                out[o + c] = u8::try_from(sum[c] / n).unwrap_or(u8::MAX);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_averages_source_boxes() {
        // Left half opaque white, right half transparent, at twice the icon size.
        let w = ICON_SIZE * 2;
        let src: Vec<u8> = (0..w * w)
            .flat_map(|i| if i % w < w / 2 { [255; 4] } else { [0; 4] })
            .collect();
        let out = scale(&src, w, w);
        assert_eq!(out.len(), ICON_SIZE * ICON_SIZE * 4);
        assert_eq!(&out[..4], &[255; 4]);
        let last = out.len() - 4;
        assert_eq!(&out[last..], &[0; 4]);
    }

    #[test]
    fn scale_upsamples_small_icons() {
        let out = scale(&[10, 20, 30, 255], 1, 1);
        assert!(
            out.as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 20, 30, 255])
        );
    }
}
