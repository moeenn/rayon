//! Real session backend: DRM/KMS output, libinput, libseat. Drives a single monitor.

use std::time::Duration;

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmEvent, DrmNode,
            compositor::{DrmCompositor, FrameFlags},
            exporter::gbm::GbmFramebufferExporter,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{ImportDma, gles::GlesRenderer},
        session::{
            Event as SessionEvent, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{all_gpus, primary_gpu},
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        drm::control::{self, Device as ControlDevice, ModeTypeFlags, connector, crtc},
        input::Libinput,
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
    wayland::dmabuf::DmabufFeedbackBuilder,
};

use super::Backend;
use crate::{config, render::shaders::Shaders, state::Rayon};

type GbmDrmCompositor =
    DrmCompositor<GbmAllocator<DrmDeviceFd>, GbmFramebufferExporter<DrmDeviceFd>, (), DrmDeviceFd>;

pub struct UdevData {
    session: LibSeatSession,
    pub renderer: GlesRenderer,
    drm: DrmDevice,
    drm_fd: DrmDeviceFd,
    libinput: Libinput,
    surface: OutputSurface,
    render_scheduled: bool,
}

struct OutputSurface {
    output: Output,
    compositor: GbmDrmCompositor,
    crtc: crtc::Handle,
    frame_pending: bool,
    refresh_interval: Duration,
}

impl UdevData {
    pub fn gamma_size(&self) -> Option<u32> {
        let size = self.drm_fd.get_crtc(self.surface.crtc).ok()?.gamma_length();
        (size > 0).then_some(size)
    }

    pub fn set_gamma(&mut self, r: &[u16], g: &[u16], b: &[u16]) -> bool {
        match self.drm_fd.set_gamma(self.surface.crtc, r, g, b) {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!("failed to set gamma: {err}");
                false
            }
        }
    }

    /// Turning off disables the CRTC; turning on happens on the next rendered frame, which
    /// commits the full state again.
    pub fn set_output_power(&mut self, on: bool) {
        if on || !self.session.is_active() {
            return;
        }
        if let Err(err) = self.surface.compositor.clear() {
            tracing::warn!("failed to turn off the monitor: {err}");
        }
        self.surface.frame_pending = false;
    }

    pub fn change_vt(&mut self, vt: i32) {
        if let Err(err) = self.session.change_vt(vt) {
            tracing::warn!("failed to switch to VT {vt}: {err}");
        }
    }
}

pub fn run(
    event_loop: &mut EventLoop<'static, Rayon>,
    state: &mut Rayon,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut session, session_notifier) = open_session()?;

    let gpu = primary_gpu(session.seat())?
        .or_else(|| all_gpus(session.seat()).ok()?.into_iter().next())
        .ok_or("no GPU found")?;
    tracing::info!("using GPU {}", gpu.display());
    let node = DrmNode::from_path(&gpu)?;

    let fd = session.open(
        &gpu,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
    )?;
    let drm_fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let (mut drm, drm_notifier) = DrmDevice::new(drm_fd.clone(), true)?;
    let gbm = GbmDevice::new(drm_fd.clone())?;

    // Safety: the GBM device outlives the EGL display, both are kept in `UdevData`.
    let egl_display = unsafe { EGLDisplay::new(gbm.clone())? };
    let context = EGLContext::new(&egl_display)?;
    let mut renderer = unsafe { GlesRenderer::new(context)? };
    state.shaders = Some(Shaders::compile(&mut renderer)?);

    let formats = renderer.dmabuf_formats();
    let feedback = DmabufFeedbackBuilder::new(node.dev_id(), formats).build()?;
    state
        .dmabuf_state
        .create_global_with_default_feedback::<Rayon>(&state.display_handle, &feedback);

    let (connector, drm_mode, crtc) = pick_monitor(&drm_fd)?;

    let output = create_output(state, &connector, drm_mode);
    let mode = Mode::from(drm_mode);

    let drm_surface = drm.create_surface(crtc, drm_mode, &[connector.handle()])?;
    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node));
    let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let compositor = DrmCompositor::new(
        &output,
        drm_surface,
        None,
        allocator,
        exporter,
        [Fourcc::Argb8888, Fourcc::Xrgb8888],
        render_formats,
        drm.cursor_size(),
        Some(gbm),
    )?;

    let refresh = u64::from(mode.refresh.max(1).unsigned_abs());
    let surface = OutputSurface {
        output,
        compositor,
        crtc,
        frame_pending: false,
        refresh_interval: Duration::from_micros(1_000_000_000 / refresh),
    };

    let mut libinput = Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()));
    libinput
        .udev_assign_seat(&session.seat())
        .map_err(|()| "failed to assign libinput seat")?;
    let input_backend = LibinputInputBackend::new(libinput.clone());

    let handle = event_loop.handle();
    handle
        .insert_source(input_backend, |mut event, (), state| {
            if let smithay::backend::input::InputEvent::DeviceAdded { device } = &mut event {
                configure_input_device(device);
            }
            state.process_input_event(event);
        })
        .map_err(|e| e.error)?;

    handle
        .insert_source(drm_notifier, |event, _, state| match event {
            DrmEvent::VBlank(_crtc) => on_vblank(state),
            DrmEvent::Error(err) => tracing::error!("DRM error: {err}"),
        })
        .map_err(|e| e.error)?;

    handle
        .insert_source(session_notifier, |event, (), state| {
            on_session_event(state, event);
        })
        .map_err(|e| e.error)?;

    state.backend = Backend::Udev(UdevData {
        session,
        renderer,
        drm,
        drm_fd,
        libinput,
        surface,
        render_scheduled: false,
    });
    schedule_render(state);
    Ok(())
}

/// Picks the first connected monitor, its preferred mode and a CRTC to drive it.
fn pick_monitor(
    drm_fd: &DrmDeviceFd,
) -> Result<(connector::Info, control::Mode, crtc::Handle), Box<dyn std::error::Error>> {
    let resources = drm_fd.resource_handles()?;
    let connector = resources
        .connectors()
        .iter()
        .filter_map(|handle| drm_fd.get_connector(*handle, true).ok())
        .find(|c| c.state() == connector::State::Connected)
        .ok_or("no connected monitor")?;
    let drm_mode = connector
        .modes()
        .iter()
        .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| connector.modes().first())
        .copied()
        .ok_or("monitor reports no modes")?;
    let crtc = connector
        .encoders()
        .iter()
        .filter_map(|e| drm_fd.get_encoder(*e).ok())
        .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()))
        .next()
        .ok_or("no CRTC for monitor")?;
    Ok((connector, drm_mode, crtc))
}

/// Advertises the monitor to clients and maps it at the origin of the space.
fn create_output(
    state: &mut Rayon,
    connector: &connector::Info,
    drm_mode: control::Mode,
) -> Output {
    let name = format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    );
    let (width_mm, height_mm) = connector.size().unwrap_or((0, 0));
    let output = Output::new(
        name.clone(),
        PhysicalProperties {
            size: (
                i32::try_from(width_mm).unwrap_or(0),
                i32::try_from(height_mm).unwrap_or(0),
            )
                .into(),
            subpixel: Subpixel::Unknown,
            make: "Unknown".into(),
            model: name,
        },
    );
    let mode = Mode::from(drm_mode);
    let _global = output.create_global::<Rayon>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(Scale::Integer(1)),
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));
    output
}

/// Releases devices when switching away from the VT and takes them back on return.
fn on_session_event(state: &mut Rayon, event: SessionEvent) {
    match event {
        SessionEvent::PauseSession => {
            if let Backend::Udev(data) = &mut state.backend {
                tracing::info!("session paused");
                data.libinput.suspend();
                data.drm.pause();
            }
        }
        SessionEvent::ActivateSession => {
            if let Backend::Udev(data) = &mut state.backend {
                tracing::info!("session resumed");
                if data.libinput.resume().is_err() {
                    tracing::error!("failed to resume libinput");
                }
                if let Err(err) = data.drm.activate(false) {
                    tracing::error!("failed to activate DRM device: {err}");
                }
                if let Err(err) = data.surface.compositor.reset_state() {
                    tracing::warn!("failed to reset DRM state: {err}");
                }
                data.surface.frame_pending = false;
                // The CRTC is lit again by `reset_state`; keep it dark if it was off.
                if !state.output_power_state.on {
                    data.set_output_power(false);
                }
            }
            // The CRTC's gamma table was reset; let the client set it again.
            state.gamma_control_lost();
            schedule_render(state);
        }
    }
}

/// Prefers logind over seatd: login managers like SDDM track the session through logind, and
/// only then does the VT get handed back to the greeter cleanly on logout.
fn open_session() -> Result<(LibSeatSession, LibSeatSessionNotifier), Box<dyn std::error::Error>> {
    if std::env::var_os("LIBSEAT_BACKEND").is_some() {
        return Ok(LibSeatSession::new()?);
    }
    // SAFETY: called during startup, before any other thread exists.
    unsafe { std::env::set_var("LIBSEAT_BACKEND", "logind") };
    let result = LibSeatSession::new();
    unsafe { std::env::remove_var("LIBSEAT_BACKEND") };
    match result {
        Ok(session) => Ok(session),
        Err(err) => {
            tracing::info!("logind seat unavailable ({err}), falling back to libseat's default");
            Ok(LibSeatSession::new()?)
        }
    }
}

fn configure_input_device(device: &mut smithay::reexports::input::Device) {
    // Touchpads: tap-to-click and natural scrolling are what most people expect.
    if device.config_tap_finger_count() > 0 {
        let _ = device.config_tap_set_enabled(true);
    }
    tracing::info!("input device added: {}", device.name());
}

/// Renders on the next loop iteration unless a frame is already on its way.
pub fn schedule_render(state: &mut Rayon) {
    let Backend::Udev(data) = &mut state.backend else {
        return;
    };
    if data.render_scheduled {
        return;
    }
    data.render_scheduled = true;
    state.loop_handle.insert_idle(render);
}

fn on_vblank(state: &mut Rayon) {
    let Backend::Udev(data) = &mut state.backend else {
        return;
    };
    if let Err(err) = data.surface.compositor.frame_submitted() {
        tracing::warn!("frame submission failed: {err}");
    }
    data.surface.frame_pending = false;
    schedule_render(state);
}

fn render(state: &mut Rayon) {
    let Backend::Udev(mut data) = std::mem::replace(&mut state.backend, Backend::None) else {
        return;
    };
    data.render_scheduled = false;

    if !data.session.is_active() || data.surface.frame_pending || !state.output_power_state.on {
        state.backend = Backend::Udev(data);
        return;
    }

    let output = data.surface.output.clone();
    let elements = state.output_elements(&mut data.renderer, &output, true);
    let queued = match data.surface.compositor.render_frame(
        &mut data.renderer,
        &elements,
        config::rgba(config::BACKGROUND_COLOR, 1.0),
        FrameFlags::DEFAULT,
    ) {
        Ok(result) if !result.is_empty => match data.surface.compositor.queue_frame(()) {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!("failed to queue frame: {err}");
                false
            }
        },
        Ok(_) => false,
        Err(err) => {
            tracing::warn!("rendering failed: {err:?}");
            false
        }
    };
    drop(elements);

    data.surface.frame_pending = queued;
    state.process_screencopies(&mut data.renderer, &output);
    state.post_render(&output);

    // Nothing changed: poll again after one refresh interval, since no vblank will come.
    if !queued {
        data.render_scheduled = true;
        let timer = Timer::from_duration(data.surface.refresh_interval);
        let inserted = state.loop_handle.insert_source(timer, |_, (), state| {
            if let Backend::Udev(data) = &mut state.backend {
                data.render_scheduled = false;
            }
            schedule_render(state);
            TimeoutAction::Drop
        });
        if inserted.is_err() {
            data.render_scheduled = false;
        }
    }

    state.backend = Backend::Udev(data);
}
