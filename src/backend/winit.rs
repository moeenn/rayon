//! Nested backend: runs Rayon inside a window of an existing session, for development.

use smithay::{
    backend::{
        renderer::{ImportDma, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::EventLoop,
    utils::Transform,
};

use super::Backend;
use crate::{config, render::shaders::Shaders, state::Rayon};

const REFRESH_RATE: i32 = 60_000;

pub struct WinitData {
    pub backend: WinitGraphicsBackend<GlesRenderer>,
    output: Output,
    damage_tracker: OutputDamageTracker,
}

pub fn run(
    event_loop: &mut EventLoop<Rayon>,
    state: &mut Rayon,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;

    let mode = Mode {
        size: backend.window_size(),
        refresh: REFRESH_RATE,
    };
    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Rayon".into(),
            model: "Winit".into(),
        },
    );
    let _global = output.create_global::<Rayon>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));

    state.shaders = Some(Shaders::compile(backend.renderer())?);
    let formats = backend.renderer().dmabuf_formats();
    state
        .dmabuf_state
        .create_global::<Rayon>(&state.display_handle, formats);

    state.backend = Backend::Winit(WinitData {
        damage_tracker: OutputDamageTracker::from_output(&output),
        backend,
        output,
    });

    event_loop
        .handle()
        .insert_source(winit, move |event, (), state| match event {
            WinitEvent::Resized { size, .. } => {
                if let Backend::Winit(data) = &state.backend {
                    let mode = Mode {
                        size,
                        refresh: REFRESH_RATE,
                    };
                    data.output
                        .change_current_state(Some(mode), None, None, None);
                }
            }
            WinitEvent::Input(event) => state.process_input_event(event),
            WinitEvent::Redraw => render(state),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            WinitEvent::Focus(_) => {}
        })
        .map_err(|err| err.error)?;

    Ok(())
}

fn render(state: &mut Rayon) {
    let Backend::Winit(mut data) = std::mem::replace(&mut state.backend, Backend::None) else {
        return;
    };

    let age = data.backend.buffer_age().unwrap_or(0);
    let damage = match data.backend.bind() {
        Ok((renderer, mut framebuffer)) => {
            let elements = state.output_elements(renderer, &data.output, false);
            data.damage_tracker
                .render_output(
                    renderer,
                    &mut framebuffer,
                    age,
                    &elements,
                    config::rgba(config::BACKGROUND_COLOR, 1.0),
                )
                .map(|result| result.damage.cloned())
                .map_err(|err| tracing::warn!("rendering failed: {err:?}"))
                .ok()
                .flatten()
        }
        Err(err) => {
            tracing::warn!("failed to bind winit backend: {err}");
            None
        }
    };
    if let Some(damage) = damage
        && let Err(err) = data.backend.submit(Some(&damage))
    {
        tracing::warn!("failed to submit frame: {err}");
    }

    let output = data.output.clone();
    state.process_screencopies(data.backend.renderer(), &output);
    state.post_render(&output);
    data.backend.window().request_redraw();
    state.backend = Backend::Winit(data);
}
