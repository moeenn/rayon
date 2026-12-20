## Rayon

A basic floating window manager for wayland.


### Usage

```sh
./install.sh            # builds, installs /usr/local/bin/rayon and the SDDM session file
cargo run -- --nested   # try it inside a window of your current session
```

All configuration lives in `src/config.rs`; edit it and rebuild.

The `--nested` backend sits behind the default `nested` Cargo feature. `install.sh` builds with `--no-default-features`, so the installed binary is smaller and only runs as a full session.


### Todo

