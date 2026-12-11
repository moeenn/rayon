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

- a floating window manager for wayland, built using `smithay`
- support for rounded window corners
- dont use rounded corners or shadows on windows which use client-side decorations
- render shadows under windows and menus. ensure there is no shadow clipping
- no title-bar on top of windows
- no configuration file is required. all configurations will be made in source code
- some fixed key-bindings
  - `Alt-Tab`: show window switcher menu and select next window   
    - limit to windows on current workspace only (including minimized)
    - Recorder windows list (most recent to least recent) on this action
    - Use rounded corners
  - `Alt-F4`: close current window
  - `Win+Ctrl+Up`: toggle window maximize
  - `Win+m`: minimize window (hide)
  - `Win+ArrowKeys`: move current window left/right/up/down
  - `Win+Shift+ArrowKeys`: resize current window in direction (from lower right corner)
  - `Alt+Shift+Q`: exit current session (logout)
- add workspaces functionality
  - workspaces will be arranged in grid
  - `Ctrl+Alt` + arrow-keys will be used to switch between workspaces
  - `Shift+Alt` + arrow-keys will be used to move the selected window between workspaces
  - navigation between workspaces will wrap around e.g. when last workspace in row is selected, and user presses `Ctrl+Alt+Right`, to the first workspace in row. Also similar behavior when navigating vertically
- create session file so window manager can be launched from login manager like SDDM
- create install script `install.sh` which builds the projects and install the executable and session files
- add support for xwayland
- no support is required for multiple monitors
- allow moving windows using `Alt` + drag
- default configurations
  - border radius is 8px
  - border size is 2px
  - selected window border color is `#285577`
  - inactive window border color is `#323232`
  - shadow appearance same as labwc default shadows
  - default repeatRate will be 40
  - default repeatDelay will be 250 ms
  - workspaces
    - default columns will be 3
    - default rows will be 2
  - move / resize
    - default window move distance will be 10px
    - default window resize distance will be 10px
  - window switcher menu
    - font `JetBrains Mono 10`
    - width will be 600px
    - background color `#323232`
    - foreground color `#ffffff`
    - selected background color `#285577`
    - selected foreground color `#ffffff`
  - startup commands array: These commands/scripts will be executed on startup
    - `swaybg -i ~/Pictures/wall -m fill >/dev/null 2>&1`
    - `gammastep -O 5000`
    - `mako >/dev/null 2>&1`
    - `thunar --daemon`
    - `foot --server`
  - default key-bindings
    - `Win+t`: execute `footclient`
    - `Alt+p`: execute `fuzzel`
    - `Win+e`: execute `thunar`
    - `Win+l`: execute `swaylock -c 000000`
    - `Print`: execute `screenshot region`
    - `Shift+Print`: execute `screenshot copy`
    - `XF86_AudioLowerVolume`: execute `pactl set-sink-volume @DEFAULT_SINK@ -5%`
    - `XF86_AudioRaiseVolume`: execute `pactl set-sink-volume @DEFAULT_SINK@ +5%`
    - `XF86_AudioMute`: execute `pactl set-sink-mute @DEFAULT_SINK@ toggle`
    - `XF86_MonBrightnessUp`: execute `brightnessctl set +10%`
    - `XF86_MonBrightnessDown`: execute `brightnessctl set 10%-`


## Revisions-1

- Invert scroll direction, use natural scrolling
- when user presses and holds `Ctrl+ArrowKey`, the window should keep moving until keys are released
- when user pressed and holds `Ctrl+Shift+ArrowKey`, the window should keep resizing until keys are released
- when user switches workspace, show a popup with grid indicating which workspace is selected
  - Auto-hide indicator after 200 ms or when user releases the keys (which ever is later)
  - use the same colors from window switcher
- set default window move / resize distance to 20px
- if window as a titlebar, allow dragging window by mouse left-click + drag
- allow resizing windows using mouse. when hovering over the window border (+ & - 5 pixels), show resize cursor

## Revisions-2

- when user scrolls using mouse / touchpad, allow vertical & horizontal scrolling on window under the cursor, without selecting window
