//! All user-facing configuration lives here. Edit and rebuild to change behaviour.

use smithay::input::keyboard::keysyms as k;

use crate::actions::{Action, Direction};

pub const BORDER_RADIUS: f32 = 8.0;
pub const BORDER_WIDTH: i32 = 0;
pub const WINDOW_GAP: i32 = 12;
pub const ACTIVE_BORDER_COLOR: u32 = 0x0028_5577;
pub const INACTIVE_BORDER_COLOR: u32 = 0x0032_3232;
pub const BACKGROUND_COLOR: u32 = 0x001a_1a1a;

// Shadows follow labwc's default theme: size is the blur extent in pixels,
// colors are 0xRRGGBBAA.
pub const ACTIVE_SHADOW_SIZE: i32 = 60;
pub const ACTIVE_SHADOW_COLOR: u32 = 0x0000_0060;
pub const INACTIVE_SHADOW_SIZE: i32 = 40;
pub const INACTIVE_SHADOW_COLOR: u32 = 0x0000_0040;

/// Key repeat: delay before repeating starts (ms) and repeats per second.
pub const REPEAT_DELAY: i32 = 250;
pub const REPEAT_RATE: i32 = 40;

pub const WORKSPACE_COLUMNS: usize = 3;
pub const WORKSPACE_ROWS: usize = 2;

/// Scrolling moves content with the fingers, like on a touchscreen.
pub const NATURAL_SCROLLING: bool = true;

pub const MOVE_STEP: i32 = 20;
pub const RESIZE_STEP: i32 = 20;
/// Windows are never resized below this, regardless of what the client allows.
pub const MIN_WINDOW_SIZE: i32 = 50;
/// How far (in pixels) on either side of a window's border the pointer can grab it to resize.
pub const RESIZE_HANDLE_SIZE: i32 = 5;

pub const SWITCHER_FONT: &str = "JetBrains Mono";
pub const SWITCHER_FONT_SIZE: f32 = 10.0;
pub const SWITCHER_WIDTH: i32 = 600;
pub const SWITCHER_BG: u32 = 0x0032_3232;
pub const SWITCHER_FG: u32 = 0x00ff_ffff;
pub const SWITCHER_SELECTED_BG: u32 = 0x0028_5577;
pub const SWITCHER_SELECTED_FG: u32 = 0x00ff_ffff;
pub const SWITCHER_PADDING: i32 = 8;
pub const SWITCHER_ROW_HEIGHT: i32 = 28;
/// Horizontal space between a row's edge, its window icon and its title.
pub const SWITCHER_TEXT_INSET: i32 = 10;
/// Edge length of window icons in the switcher; clients are asked for icons this size.
pub const SWITCHER_ICON_SIZE: i32 = 20;

// The workspace indicator shown while switching workspaces uses the switcher's colors.
pub const WORKSPACE_INDICATOR_CELL_WIDTH: i32 = 48;
pub const WORKSPACE_INDICATOR_CELL_HEIGHT: i32 = 30;
pub const WORKSPACE_INDICATOR_GAP: i32 = 6;
/// Minimum time (ms) the indicator stays up; it also stays while the keys are held.
pub const WORKSPACE_INDICATOR_TIMEOUT: u64 = 200;

/// Move and resize windows live (with the pointer or keybindings, including snapping and
/// maximizing). When false, the window stays put under an outline in `SWITCHER_SELECTED_BG`
/// and only takes on the new geometry once the move ends.
pub const MOVE_SHOW_CONTENT: bool = false;
pub const MOVE_OUTLINE_BORDER_WIDTH: i32 = 2;
pub const MOVE_OUTLINE_FILL_ALPHA: f32 = 0.3;

pub const STARTUP_COMMANDS: &[&str] = &[
    "swaybg -i ~/Pictures/wall -m fill >/dev/null 2>&1",
    "gammastep -O 5000",
    "mako >/dev/null 2>&1",
    "thunar --daemon",
    "foot --server",
    "waybar",
];

// Modifier bit flags used in the keybinding table.
pub const LOGO: u8 = 1 << 0;
pub const CTRL: u8 = 1 << 1;
pub const ALT: u8 = 1 << 2;
pub const SHIFT: u8 = 1 << 3;

pub struct Keybinding {
    pub mods: u8,
    pub keysym: u32,
    pub action: Action,
}

const fn bind(mods: u8, keysym: u32, action: Action) -> Keybinding {
    Keybinding {
        mods,
        keysym,
        action,
    }
}

use Direction::{Down, Left, Right, Up};

pub const KEYBINDINGS: &[Keybinding] = &[
    // window management
    bind(ALT, k::KEY_Tab, Action::SwitcherNext),
    bind(ALT, k::KEY_F4, Action::Close),
    bind(LOGO | CTRL, k::KEY_Up, Action::ToggleMaximize),
    bind(LOGO | CTRL, k::KEY_Left, Action::Snap(Left)),
    bind(LOGO | CTRL, k::KEY_Right, Action::Snap(Right)),
    bind(LOGO, k::KEY_m, Action::Minimize),
    bind(LOGO, k::KEY_Left, Action::Move(Left)),
    bind(LOGO, k::KEY_Right, Action::Move(Right)),
    bind(LOGO, k::KEY_Up, Action::Move(Up)),
    bind(LOGO, k::KEY_Down, Action::Move(Down)),
    bind(LOGO | SHIFT, k::KEY_Left, Action::Resize(Left)),
    bind(LOGO | SHIFT, k::KEY_Right, Action::Resize(Right)),
    bind(LOGO | SHIFT, k::KEY_Up, Action::Resize(Up)),
    bind(LOGO | SHIFT, k::KEY_Down, Action::Resize(Down)),
    bind(ALT | SHIFT, k::KEY_q, Action::Exit),
    // workspaces
    bind(CTRL | ALT, k::KEY_Left, Action::SwitchWorkspace(Left)),
    bind(CTRL | ALT, k::KEY_Right, Action::SwitchWorkspace(Right)),
    bind(CTRL | ALT, k::KEY_Up, Action::SwitchWorkspace(Up)),
    bind(CTRL | ALT, k::KEY_Down, Action::SwitchWorkspace(Down)),
    bind(SHIFT | ALT, k::KEY_Left, Action::MoveToWorkspace(Left)),
    bind(SHIFT | ALT, k::KEY_Right, Action::MoveToWorkspace(Right)),
    bind(SHIFT | ALT, k::KEY_Up, Action::MoveToWorkspace(Up)),
    bind(SHIFT | ALT, k::KEY_Down, Action::MoveToWorkspace(Down)),
    // launchers
    bind(LOGO, k::KEY_t, Action::Spawn("footclient")),
    bind(ALT, k::KEY_p, Action::Spawn("fuzzel")),
    bind(LOGO, k::KEY_e, Action::Spawn("thunar")),
    bind(LOGO, k::KEY_l, Action::Spawn("lock-screen")),
    bind(0, k::KEY_Print, Action::Spawn("screenshot region")),
    bind(SHIFT, k::KEY_Print, Action::Spawn("screenshot copy")),
    bind(
        0,
        k::KEY_XF86AudioLowerVolume,
        Action::Spawn("pactl set-sink-volume @DEFAULT_SINK@ -5%"),
    ),
    bind(
        0,
        k::KEY_XF86AudioRaiseVolume,
        Action::Spawn("pactl set-sink-volume @DEFAULT_SINK@ +5%"),
    ),
    bind(
        0,
        k::KEY_XF86AudioMute,
        Action::Spawn("pactl set-sink-mute @DEFAULT_SINK@ toggle"),
    ),
    bind(
        0,
        k::KEY_XF86MonBrightnessUp,
        Action::Spawn("brightnessctl set +10%"),
    ),
    bind(
        0,
        k::KEY_XF86MonBrightnessDown,
        Action::Spawn("brightnessctl set 10%-"),
    ),
];

/// Converts a `0xRRGGBB` color into normalized RGBA.
pub fn rgba(color: u32, alpha: f32) -> [f32; 4] {
    let [_, r, g, b] = color.to_be_bytes();
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        alpha,
    ]
}

/// Converts a `0xRRGGBBAA` color into normalized RGBA.
pub fn rgba8(color: u32) -> [f32; 4] {
    let [.., a] = color.to_be_bytes();
    rgba(color >> 8, f32::from(a) / 255.0)
}
