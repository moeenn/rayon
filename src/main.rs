mod actions;
mod backend;
mod config;
mod focus;
mod grabs;
mod handlers;
mod input;
mod render;
mod spawn;
mod state;
mod window;
mod workspace;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

use crate::state::Rayon;

const USAGE: &str = "usage: rayon [--nested]

  --nested   run inside a window of an existing Wayland/X11 session (for development)

Without arguments Rayon starts a full session on the current TTY.";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let mut nested = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--nested" => nested = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument `{other}`\n\n{USAGE}").into()),
        }
    }

    let mut event_loop: EventLoop<'static, Rayon> = EventLoop::try_new()?;
    let display: Display<Rayon> = Display::new()?;
    let mut state = Rayon::new(&mut event_loop, display);

    if nested {
        backend::winit::run(&mut event_loop, &mut state)?;
    } else {
        backend::udev::run(&mut event_loop, &mut state)?;
        state.pending_startup_commands = true;
    }

    tracing::info!(
        "listening on WAYLAND_DISPLAY={}",
        state.socket_name.to_string_lossy()
    );
    // Startup commands run once XWayland is ready, so they get a working DISPLAY.
    state.start_xwayland();

    event_loop.run(None, &mut state, |_| {})?;
    Ok(())
}
