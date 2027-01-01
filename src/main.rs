mod actions;
mod backend;
mod config;
mod focus;
mod grabs;
mod handlers;
mod icon;
mod input;
mod outline;
mod render;
mod spawn;
mod state;
mod window;
mod workspace;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
use tracing_subscriber::{filter::Targets, prelude::*};

use crate::state::Rayon;

const USAGE: &str = "usage: rayon [--nested]

  --nested   run inside a window of an existing Wayland/X11 session (for development)

Without arguments Rayon starts a full session on the current TTY.";

fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    if !nested && std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        return Err(
            "XDG_RUNTIME_DIR is not set: log in through logind/elogind (pam_systemd) \
                    or export it before starting rayon"
                .into(),
        );
    }
    let redirected = !nested && redirect_output_from_tty();

    let filter: Targets = std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| Targets::new().with_default(tracing::Level::INFO));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_ansi(!redirected))
        .with(filter)
        .init();

    let mut event_loop: EventLoop<'static, Rayon> = EventLoop::try_new()?;
    let display: Display<Rayon> = Display::new()?;
    let mut state = Rayon::new(&mut event_loop, display);

    if nested {
        #[cfg(feature = "nested")]
        backend::winit::run(&mut event_loop, &mut state)?;
        #[cfg(not(feature = "nested"))]
        return Err("built without the `nested` feature".into());
    }
    backend::udev::run(&mut event_loop, &mut state)?;
    state.pending_startup_commands = true;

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

/// Started straight from a TTY, our logs and every child's output would be drawn over the
/// console and lost on exit. Send stdout/stderr (inherited by children) to a log file instead,
/// like a login manager does. Returns whether output was redirected.
fn redirect_output_from_tty() -> bool {
    use std::os::fd::AsRawFd;

    // SAFETY: isatty only inspects the descriptor.
    if unsafe { libc::isatty(libc::STDOUT_FILENO) } != 1 {
        return false;
    }
    let Some(dir) = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/state")))
        .map(|d| d.join("rayon"))
    else {
        return false;
    };
    let path = dir.join("rayon.log");
    let file = std::fs::create_dir_all(&dir).and_then(|()| {
        // Keep the previous session's log for debugging a crash after a restart.
        let _ = std::fs::rename(&path, dir.join("rayon.log.old"));
        std::fs::File::create(&path)
    });
    match file {
        Ok(file) => {
            eprintln!("rayon: logging to {}", path.display());
            // SAFETY: duplicating a valid open descriptor onto stdout/stderr.
            unsafe {
                libc::dup2(file.as_raw_fd(), libc::STDOUT_FILENO);
                libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
            }
            true
        }
        Err(err) => {
            eprintln!(
                "rayon: cannot open {}: {err}; logging to the TTY",
                path.display()
            );
            false
        }
    }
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
