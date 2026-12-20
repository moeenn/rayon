## Rayon

A basic floating window manager for wayland.


### Usage

```sh
./install.sh            # builds, installs /usr/local/bin/rayon and the SDDM session file
cargo run -- --nested   # try it inside a window of your current session
```

All configuration lives in `src/config.rs`; edit it and rebuild.

The `--nested` backend sits behind the default `nested` Cargo feature. `install.sh` builds with `--no-default-features`, so the installed binary is smaller and only runs as a full session.


### Protocols

Besides the core shell protocols, Rayon supports:

- **xdg-activation**: a launcher or notification can bring a window forward. Rayon switches to its workspace and restores it if minimized. Only tokens created from user input in the last 10 seconds are honoured.
- **cursor-shape**: clients pick cursors by name, and Rayon draws them from `XCURSOR_THEME` (all shapes are loaded at startup).
- **xdg-toplevel-icon**: window icons appear in the Alt-Tab switcher. Icon names are looked up as PNGs in the `hicolor` theme and `pixmaps`; SVG-only icons are not shown.
