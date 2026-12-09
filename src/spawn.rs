use std::{
    ffi::OsStr,
    process::{Command, Stdio},
};

/// Runs `cmd` through `sh -c` so `~`, pipes and redirections work, connected to our sockets.
pub fn spawn(cmd: &str, wayland_display: &OsStr, x_display: Option<u32>) {
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(cmd)
        .env("WAYLAND_DISPLAY", wayland_display)
        .env("XDG_SESSION_TYPE", "wayland")
        .env("XDG_CURRENT_DESKTOP", "rayon")
        .stdin(Stdio::null());
    match x_display {
        Some(n) => command.env("DISPLAY", format!(":{n}")),
        None => command.env_remove("DISPLAY"),
    };

    match command.spawn() {
        // Reap the child when it exits so it does not linger as a zombie.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(err) => tracing::warn!("failed to spawn `{cmd}`: {err}"),
    }
}
