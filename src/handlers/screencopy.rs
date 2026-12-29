//! `wlr-screencopy-unstable-v1`, used by grim for screenshots. Only shm buffers are supported.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    output::Output,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            protocol::{wl_buffer::WlBuffer, wl_shm},
        },
    },
    utils::{Buffer as BufferCoords, Clock, Monotonic, Physical, Rectangle, Size, Transform},
    wayland::shm::with_buffer_contents_mut,
};

use crate::{config, render::output_size, state::Rayon};

const VERSION: u32 = 3;

pub fn init(dh: &DisplayHandle) {
    dh.create_global::<Rayon, ZwlrScreencopyManagerV1, _>(VERSION, ());
}

pub struct FrameData {
    /// `None` for frames that failed immediately.
    output: Option<Output>,
    region: Rectangle<i32, Physical>,
    overlay_cursor: bool,
    copied: AtomicBool,
}

/// A frame the client has given a buffer for; filled in after the next render.
pub struct PendingCopy {
    frame: ZwlrScreencopyFrameV1,
    buffer: WlBuffer,
    output: Output,
    region: Rectangle<i32, Physical>,
    overlay_cursor: bool,
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for Rayon {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Rayon {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _manager: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let (frame, overlay_cursor, output, region) = match request {
            zwlr_screencopy_manager_v1::Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, overlay_cursor, output, None),
            zwlr_screencopy_manager_v1::Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => (
                frame,
                overlay_cursor,
                output,
                Some(Rectangle::<i32, smithay::utils::Logical>::new(
                    (x, y).into(),
                    (width, height).into(),
                )),
            ),
            _ => return,
        };

        let output = Output::from_resource(&output);
        let full = output
            .as_ref()
            .map(|o| Rectangle::from_size(output_size(o)));
        let region = match (&output, full, region) {
            (Some(o), Some(full), Some(region)) => {
                let scale = o.current_scale().fractional_scale();
                region
                    .to_f64()
                    .to_physical(scale)
                    .to_i32_round()
                    .intersection(full)
            }
            (_, full, None) => full,
            _ => None,
        };

        let (Some(output), Some(region)) = (output, region.filter(|r| !r.is_empty())) else {
            let frame = data_init.init(
                frame,
                FrameData {
                    output: None,
                    region: Rectangle::default(),
                    overlay_cursor: false,
                    copied: AtomicBool::new(true),
                },
            );
            frame.failed();
            return;
        };

        let frame = data_init.init(
            frame,
            FrameData {
                output: Some(output),
                region,
                overlay_cursor: overlay_cursor != 0,
                copied: AtomicBool::new(false),
            },
        );
        let (w, h) = (region.size.w.unsigned_abs(), region.size.h.unsigned_abs());
        frame.buffer(wl_shm::Format::Xrgb8888, w, h, w * 4);
        if frame.version() >= 3 {
            frame.buffer_done();
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &FrameData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let (zwlr_screencopy_frame_v1::Request::Copy { buffer }
        | zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer }) = request
        else {
            return;
        };
        if data.copied.swap(true, Ordering::SeqCst) {
            frame.post_error(
                zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                "frame already used",
            );
            return;
        }
        let Some(output) = data.output.clone() else {
            return;
        };
        state.pending_screencopies.push(PendingCopy {
            frame: frame.clone(),
            buffer,
            output,
            region: data.region,
            overlay_cursor: data.overlay_cursor,
        });
        state.queue_redraw();
    }
}

impl Rayon {
    /// Fulfils pending screencopy requests for `output` by re-rendering it offscreen.
    pub fn process_screencopies(&mut self, renderer: &mut GlesRenderer, output: &Output) {
        if self.pending_screencopies.is_empty() {
            return;
        }
        let pending: Vec<_> = self
            .pending_screencopies
            .extract_if(.., |p| &p.output == output)
            .collect();

        for copy in pending {
            if !copy.frame.is_alive() {
                continue;
            }
            match self.render_screencopy(renderer, &copy) {
                Ok(()) => {
                    copy.frame.flags(zwlr_screencopy_frame_v1::Flags::empty());
                    let now: std::time::Duration = Clock::<Monotonic>::new().now().into();
                    let secs = now.as_secs();
                    // The protocol splits seconds into high and low words.
                    #[expect(clippy::cast_possible_truncation)]
                    let (hi, lo) = ((secs >> 32) as u32, secs as u32);
                    copy.frame.ready(hi, lo, now.subsec_nanos());
                }
                Err(err) => {
                    tracing::warn!("screencopy failed: {err}");
                    copy.frame.failed();
                }
            }
        }
    }

    fn render_screencopy(
        &self,
        renderer: &mut GlesRenderer,
        copy: &PendingCopy,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let size = output_size(&copy.output);
        let elements = self.output_elements(renderer, &copy.output, copy.overlay_cursor);

        let buffer_size: Size<i32, BufferCoords> = (size.w, size.h).into();
        let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
        let mut target = renderer.bind(&mut texture)?;
        let mut damage_tracker = OutputDamageTracker::new(size, 1.0, Transform::Normal);
        damage_tracker.render_output(
            renderer,
            &mut target,
            0,
            &elements,
            config::rgba(config::BACKGROUND_COLOR, 1.0),
        )?;

        // Smithay's projection already accounts for GL's bottom-up origin, so rows are top-down.
        let region = copy.region;
        let src = Rectangle::<i32, BufferCoords>::new(
            (region.loc.x, region.loc.y).into(),
            (region.size.w, region.size.h).into(),
        );
        let mapping = renderer.copy_framebuffer(&target, src, Fourcc::Abgr8888)?;
        drop(target);
        let pixels = renderer.map_texture(&mapping)?;

        let (w, h) = (
            usize::try_from(region.size.w).unwrap_or(0),
            usize::try_from(region.size.h).unwrap_or(0),
        );
        with_buffer_contents_mut(&copy.buffer, |ptr, len, info| {
            let valid_format = matches!(
                info.format,
                wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888
            );
            let (Ok(stride), Ok(offset)) =
                (usize::try_from(info.stride), usize::try_from(info.offset))
            else {
                return Err("client buffer does not match the advertised format");
            };
            if !valid_format
                || usize::try_from(info.width) != Ok(w)
                || usize::try_from(info.height) != Ok(h)
                || stride < w * 4
                || offset + stride * h > len
            {
                return Err("client buffer does not match the advertised format");
            }
            // Safety: bounds were checked against the pool length above.
            let dst = unsafe { std::slice::from_raw_parts_mut(ptr.add(offset), stride * h) };
            for y in 0..h {
                let src_row = &pixels[y * w * 4..(y + 1) * w * 4];
                let dst_row = &mut dst[y * stride..y * stride + w * 4];
                for (s, d) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0)
                {
                    // RGBA bytes to little-endian XRGB8888 (B, G, R, X).
                    d.copy_from_slice(&[s[2], s[1], s[0], 0xff]);
                }
            }
            Ok(())
        })??;
        Ok(())
    }
}
