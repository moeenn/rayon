## Rayon

A minimal floating compositor for wayland.


### Usage

```sh
./install.sh            # builds, installs /usr/local/bin/rayon and the login-manager session file.
cargo run -- --nested   # try it inside a window of your current session.
```

### Todo

- [x] implement support for `wlr-output-power-management-v1` to enable `wlopm --off '*'` for turning off displays
