## Rayon

A minimal floating compositor for wayland.


### Usage

```sh
./install.sh            # builds, installs /usr/local/bin/rayon and the login-manager session file.
cargo run -- --nested   # try it inside a window of your current session.
```

#### Starting from a TTY (no login manager)

Log in on a text console and run `rayon`. It needs a seat: either a logind/elogind session
(the default with systemd, which also sets `XDG_RUNTIME_DIR`), or `seatd` running with your
user in its group. When started from a TTY, logs go to `~/.local/state/rayon/rayon.log`
(the previous session's log is kept as `rayon.log.old`). `Ctrl+Alt+F1..F12` switches VTs, and
quitting Rayon drops you back to the shell.

To start it automatically when logging in on tty1, add to `~/.config/fish/config.fish`:

```fish
if status is-login; and test -z "$WAYLAND_DISPLAY"; and test (tty) = /dev/tty1
    exec rayon
end
```

or for bash/zsh, to `~/.bash_profile` / `~/.zprofile`:

```sh
if [ -z "$WAYLAND_DISPLAY" ] && [ "$(tty)" = /dev/tty1 ]; then
    exec rayon
fi
```

With `exec`, quitting Rayon logs you out. Drop it to return to the shell instead.

### Todo

- [ ] when a window is fullscreen / maximized, disable its drop shadows. any dialogues opened by this window should still have drop shadows

- [ ] the `config.rs` file has a new constant `MOVE_SHOW_CONTENT`. 
  - when true, current behaviors will be unchanged
  - when false, windows contents will not be displayed during move or resize
  - this also applies when snapping windo left or right
  - draw a translucent rectangle over window being dragged (mouse), moved (using keyboard shortcuts), resized (mouse or keyboard)
  - the rectangle will use accent (`SWITCHER_SELECTED_BG`) color color. it will also have a non-rounded border