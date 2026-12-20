mod actions;
mod backend;
mod config;
mod focus;
mod grabs;
mod handlers;
mod icon;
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
    use tracing_subscriber::{filter::Targets, prelude::*};
    let filter: Targets = std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| Targets::new().with_default(tracing::Level::INFO));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer())
        .with(filter)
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
        #[cfg(feature = "nested")]
        backend::winit::run(&mut event_loop, &mut state)?;
        #[cfg(not(feature = "nested"))]
        return Err("built without the `nested` feature".into());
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

    // Release DRM and the seat before the session's other processes go away.
    drop(state);
    drop(event_loop);
    if !nested {
        terminate_session_children();
    }
    Ok(())
}

/// Sends SIGTERM to Xwayland and everything we spawned. Left running, they keep the logind
/// session alive after logout and the login manager never gets the VT back.
fn terminate_session_children() {
    // SAFETY: plain libc calls. Children share our process group unless they left it themselves;
    // only signal the group when we lead it, so a parent like `cargo run` is never hit.
    unsafe {
        if libc::getpgrp() != libc::getpid() {
            return;
        }
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
        libc::kill(0, libc::SIGTERM);
    }
}
