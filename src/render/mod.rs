//! Builds the list of render elements for a frame, front to back.

pub mod cursor;
pub mod rounded;
pub mod shaders;
pub mod text;

use std::{cell::RefCell, sync::Arc};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                AsRenderElements, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                render_elements,
                solid::SolidColorRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::{GlesRenderer, Uniform, element::PixelShaderElement},
        },
    },
    desktop::{PopupManager, Window, layer_map_for_output, utils::bbox_from_surface_tree},
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Scale, Transform},
    wayland::{compositor::with_states, seat::WaylandFocus, shell::wlr_layer::Layer},
    xwayland::xwm::WmWindowType,
};

use self::{cursor::CursorImage, rounded::RoundedSurfaceElement, shaders::Shaders};
use crate::{
    config::{self, rgba, rgba8},
    icon::Icon,
    state::Rayon,
    window::WindowExt,
};

render_elements! {
    pub RayonElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Rounded=RoundedSurfaceElement,
    Pixel=PixelShaderElement,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
}

/// What the compositor draws around a window or menu.
#[expect(clippy::struct_excessive_bools, reason = "independent drawing toggles")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecorationStyle {
    pub active: bool,
    pub border: bool,
    /// Rounded corners on the content and border.
    pub rounded: bool,
    pub shadow: bool,
}

impl DecorationStyle {
    /// Shadow only, as used under menus.
    pub const MENU: Self = Self {
        active: false,
        border: false,
        rounded: false,
        shadow: true,
    };

    fn radius(self) -> f32 {
        if self.rounded {
            config::BORDER_RADIUS
        } else {
            0.0
        }
    }

    fn border_width(self) -> i32 {
        if self.border { config::BORDER_WIDTH } else { 0 }
    }
}

/// Border and shadow elements cached per window (or menu) so their ids stay stable
/// and the damage tracker only redraws them when they actually change.
pub struct Decorations {
    rect: Rectangle<i32, Logical>,
    style: DecorationStyle,
    border: Option<PixelShaderElement>,
    shadow: Option<PixelShaderElement>,
}

fn shadow_params(active: bool) -> (i32, u32) {
    if active {
        (config::ACTIVE_SHADOW_SIZE, config::ACTIVE_SHADOW_COLOR)
    } else {
        (config::INACTIVE_SHADOW_SIZE, config::INACTIVE_SHADOW_COLOR)
    }
}

/// A drop shadow for `frame` (the outer edge of whatever casts it).
fn shadow_element(
    shaders: &Shaders,
    frame: Rectangle<i32, Logical>,
    radius: f32,
    size: i32,
    color: u32,
) -> PixelShaderElement {
    PixelShaderElement::new(
        shaders.shadow.clone(),
        shadow_area(frame, size),
        None,
        1.0,
        vec![
            Uniform::new("color", rgba8(color)),
            Uniform::new(
                "rect",
                [px(size), px(size), px(frame.size.w), px(frame.size.h)],
            ),
            Uniform::new("radius", radius),
            Uniform::new("sigma", (px(size) / 3.0).max(0.5)),
        ],
        Kind::Unspecified,
    )
}

fn shadow_area(frame: Rectangle<i32, Logical>, size: i32) -> Rectangle<i32, Logical> {
    Rectangle::new(
        frame.loc - Point::from((size, size)),
        frame.size + (2 * size, 2 * size).into(),
    )
}

pub fn rounded_rect(
    shaders: &Shaders,
    area: Rectangle<i32, Logical>,
    color: [f32; 4],
    radius: f32,
    border: f32,
) -> PixelShaderElement {
    PixelShaderElement::new(
        shaders.rounded_rect.clone(),
        area,
        None,
        1.0,
        vec![
            Uniform::new("color", color),
            Uniform::new("radius", radius),
            Uniform::new("border", border),
        ],
        Kind::Unspecified,
    )
}

impl Decorations {
    pub fn new(shaders: &Shaders, rect: Rectangle<i32, Logical>, style: DecorationStyle) -> Self {
        let bw = style.border_width();
        let frame = Self::frame(rect, bw);
        let outer_radius = style.radius() + if style.rounded { px(bw) } else { 0.0 };
        let border_color = if style.active {
            config::ACTIVE_BORDER_COLOR
        } else {
            config::INACTIVE_BORDER_COLOR
        };
        let (size, shadow_color) = shadow_params(style.active);
        Self {
            rect,
            style,
            border: style.border.then(|| {
                rounded_rect(
                    shaders,
                    frame,
                    rgba(border_color, 1.0),
                    outer_radius,
                    px(bw),
                )
            }),
            shadow: style
                .shadow
                .then(|| shadow_element(shaders, frame, outer_radius, size, shadow_color)),
        }
    }

    fn frame(rect: Rectangle<i32, Logical>, bw: i32) -> Rectangle<i32, Logical> {
        Rectangle::new(
            rect.loc - Point::from((bw, bw)),
            rect.size + (2 * bw, 2 * bw).into(),
        )
    }

    /// Brings the cached elements in line with `rect` and `style`.
    pub fn update(
        &mut self,
        shaders: &Shaders,
        rect: Rectangle<i32, Logical>,
        style: DecorationStyle,
    ) {
        if self.rect == rect && self.style == style {
            return;
        }
        if self.style != style || self.rect.size != rect.size {
            *self = Self::new(shaders, rect, style);
            return;
        }
        // Only moved: shift the existing elements, keeping their ids.
        let frame = Self::frame(rect, style.border_width());
        if let Some(border) = &mut self.border {
            border.resize(frame, None);
        }
        if let Some(shadow) = &mut self.shadow {
            shadow.resize(shadow_area(frame, shadow_params(style.active).0), None);
        }
        self.rect = rect;
    }

    fn push(&self, out: &mut Vec<RayonElement>) {
        out.extend(self.border.iter().cloned().map(RayonElement::from));
        out.extend(self.shadow.iter().cloned().map(RayonElement::from));
    }
}

/// How a window is decorated, or `None` to draw it untouched.
fn decoration_style(window: &Window, active: bool) -> Option<DecorationStyle> {
    if window.is_fullscreen() {
        return None;
    }
    if let Some(x) = window.x11_surface().filter(|x| x.is_override_redirect()) {
        let menu = matches!(
            x.window_type(),
            Some(WmWindowType::DropdownMenu | WmWindowType::PopupMenu | WmWindowType::Menu)
        );
        return menu.then_some(DecorationStyle::MENU);
    }
    // Client-side decorations are rounded too; the rounding clips away anything drawn
    // outside the window geometry, so they get our shadow in place of their own.
    Some(DecorationStyle {
        active,
        border: true,
        rounded: true,
        // Like labwc, maximized windows cast no shadow.
        shadow: !window.is_maximized(),
    })
}

/// Cached rasterized switcher rows, keyed by their titles, icon ids and selected row.
pub struct SwitcherCache {
    key: (Vec<(String, u64)>, usize),
    buffer: MemoryRenderBuffer,
}

impl Rayon {
    pub fn output_elements(
        &self,
        renderer: &mut GlesRenderer,
        output: &Output,
        draw_cursor: bool,
    ) -> Vec<RayonElement> {
        let scale = Scale::from(output.current_scale().fractional_scale());
        let output_geo = self.space.output_geometry(output).unwrap_or_default();
        let mut elements = Vec::new();

        if draw_cursor {
            elements.extend(self.cursor_elements(renderer, output_geo, scale));
        }

        if self.lock.is_locked() {
            if let Some(surface) = self.lock.surface() {
                elements.extend(
                    render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                        renderer,
                        surface.wl_surface(),
                        (0, 0),
                        scale,
                        1.0,
                        Kind::Unspecified,
                    )
                    .into_iter()
                    .map(RayonElement::from),
                );
            }
            let mut background = self.lock_background.borrow_mut();
            background.update(output_geo.size, rgba(0, 1.0));
            elements.push(
                SolidColorRenderElement::from_buffer(
                    &background,
                    (0, 0),
                    scale,
                    1.0,
                    Kind::Unspecified,
                )
                .into(),
            );
            return elements;
        }

        if self.workspace_indicator.is_some() {
            elements.extend(self.workspace_indicator_elements(output_geo));
        }
        if self.switcher.is_some() {
            elements.extend(self.switcher_elements(renderer, output_geo, scale));
        }

        let fullscreen_on_top = self.focused_window().is_some_and(|w| w.is_fullscreen());
        Self::layer_elements(renderer, output, Layer::Overlay, scale, &mut elements);
        if !fullscreen_on_top {
            Self::layer_elements(renderer, output, Layer::Top, scale, &mut elements);
        }

        for outline in &self.outlines {
            outline.push(&mut elements);
        }

        let focused = self.focused_window();
        let windows: Vec<_> = self.space.elements().rev().cloned().collect();
        for window in &windows {
            let active = focused.as_ref() == Some(window);
            self.window_elements(renderer, window, output_geo, scale, active, &mut elements);
        }

        Self::layer_elements(renderer, output, Layer::Bottom, scale, &mut elements);
        Self::layer_elements(renderer, output, Layer::Background, scale, &mut elements);
        elements
    }

    fn layer_elements(
        renderer: &mut GlesRenderer,
        output: &Output,
        layer: Layer,
        scale: Scale<f64>,
        out: &mut Vec<RayonElement>,
    ) {
        let map = layer_map_for_output(output);
        let surfaces: Vec<_> = map.layers_on(layer).collect();
        for surface in surfaces.into_iter().rev() {
            let Some(geo) = map.layer_geometry(surface) else {
                continue;
            };
            out.extend(
                AsRenderElements::<GlesRenderer>::render_elements::<
                    WaylandSurfaceRenderElement<GlesRenderer>,
                >(
                    surface,
                    renderer,
                    geo.loc.to_physical_precise_round(scale),
                    scale,
                    1.0,
                )
                .into_iter()
                .map(RayonElement::from),
            );
        }
    }

    fn window_elements(
        &self,
        renderer: &mut GlesRenderer,
        window: &Window,
        output_geo: Rectangle<i32, Logical>,
        scale: Scale<f64>,
        active: bool,
        out: &mut Vec<RayonElement>,
    ) {
        let Some(loc) = self.space.element_location(window) else {
            return;
        };
        let Some(surface) = window.wl_surface() else {
            return;
        };
        let geo = window.geometry();
        let render_loc = (loc - geo.loc - output_geo.loc).to_physical_precise_round(scale);

        if window.toplevel().is_some() {
            for (popup, popup_offset) in PopupManager::popups_for_surface(&surface) {
                let popup_geo = popup.geometry();
                let offset =
                    (geo.loc + popup_offset - popup_geo.loc).to_physical_precise_round(scale);
                out.extend(
                    render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                        renderer,
                        popup.wl_surface(),
                        render_loc + offset,
                        scale,
                        1.0,
                        Kind::Unspecified,
                    )
                    .into_iter()
                    .map(RayonElement::from),
                );
                // Menus that draw their own shadow have margins around their geometry.
                let bbox = bbox_from_surface_tree(popup.wl_surface(), (0, 0));
                if let Some(shaders) = &self.shaders
                    && bbox == popup_geo
                {
                    let rect = Rectangle::new(loc - output_geo.loc + popup_offset, popup_geo.size);
                    with_states(popup.wl_surface(), |states| {
                        let mut decorations = states
                            .data_map
                            .get_or_insert(|| {
                                RefCell::new(Decorations::new(shaders, rect, DecorationStyle::MENU))
                            })
                            .borrow_mut();
                        decorations.update(shaders, rect, DecorationStyle::MENU);
                        decorations.push(out);
                    });
                }
            }
        }

        let surfaces =
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                &surface,
                render_loc,
                scale,
                1.0,
                Kind::Unspecified,
            );

        let style = self
            .shaders
            .as_ref()
            .and_then(|_| decoration_style(window, active));
        let (Some(shaders), Some(style)) = (&self.shaders, style) else {
            out.extend(surfaces.into_iter().map(RayonElement::from));
            return;
        };

        let rect = Rectangle::new(loc - output_geo.loc, geo.size);
        if style.rounded {
            let geo_physical = rect.to_f64().to_physical(scale);
            #[expect(clippy::cast_possible_truncation, reason = "output scales fit in f32")]
            let radius = config::BORDER_RADIUS * scale.x as f32;
            out.extend(surfaces.into_iter().map(|s| {
                RayonElement::Rounded(RoundedSurfaceElement::new(
                    s,
                    shaders.rounded_texture.clone(),
                    geo_physical,
                    radius,
                ))
            }));
        } else {
            out.extend(surfaces.into_iter().map(RayonElement::from));
        }

        let mut decorations = window
            .user_data()
            .get_or_insert(|| RefCell::new(Decorations::new(shaders, rect, style)))
            .borrow_mut();
        decorations.update(shaders, rect, style);
        decorations.push(out);
    }

    fn cursor_elements(
        &self,
        renderer: &mut GlesRenderer,
        output_geo: Rectangle<i32, Logical>,
        scale: Scale<f64>,
    ) -> Vec<RayonElement> {
        let pos = self.pointer.current_location() - output_geo.loc.to_f64();
        if let Some(edges) = self.cursor_override {
            let cursor = self.cursors.get(edges.cursor_icon());
            return image_cursor_elements(renderer, cursor, pos, scale);
        }
        match &self.cursor_status {
            CursorImageStatus::Hidden => Vec::new(),
            CursorImageStatus::Surface(surface) if surface.alive() => {
                let hotspot = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .and_then(|data| data.lock().ok().map(|data| data.hotspot))
                })
                .unwrap_or_default();
                let loc = (pos - hotspot.to_f64()).to_physical(scale).to_i32_round();
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                    renderer,
                    surface,
                    loc,
                    scale,
                    1.0,
                    Kind::Cursor,
                )
                .into_iter()
                .map(RayonElement::from)
                .collect()
            }
            CursorImageStatus::Named(icon) => {
                image_cursor_elements(renderer, self.cursors.get(*icon), pos, scale)
            }
            // The client's cursor surface has been destroyed.
            CursorImageStatus::Surface(_) => {
                image_cursor_elements(renderer, self.cursors.default(), pos, scale)
            }
        }
    }

    /// The workspace grid, with the active workspace highlighted.
    fn workspace_indicator_elements(
        &self,
        output_geo: Rectangle<i32, Logical>,
    ) -> Vec<RayonElement> {
        let Some(shaders) = &self.shaders else {
            return Vec::new();
        };
        let columns = count_i32(self.workspaces.columns());
        let rows = count_i32(self.workspaces.rows());
        let pad = config::SWITCHER_PADDING;
        let gap = config::WORKSPACE_INDICATOR_GAP;
        let cell_w = config::WORKSPACE_INDICATOR_CELL_WIDTH;
        let cell_h = config::WORKSPACE_INDICATOR_CELL_HEIGHT;
        let width = columns * cell_w + (columns - 1) * gap + 2 * pad;
        let height = rows * cell_h + (rows - 1) * gap + 2 * pad;
        let area = Rectangle::new(
            (
                (output_geo.size.w - width) / 2,
                (output_geo.size.h - height) / 2,
            )
                .into(),
            (width, height).into(),
        );

        let mut elements = Vec::new();
        for index in 0..columns * rows {
            let (col, row) = (index % columns, index / columns);
            let cell = Rectangle::new(
                area.loc + Point::from((pad + col * (cell_w + gap), pad + row * (cell_h + gap))),
                (cell_w, cell_h).into(),
            );
            let color = if index == count_i32(self.workspaces.active_index()) {
                rgba(config::SWITCHER_SELECTED_BG, 1.0)
            } else {
                rgba(config::SWITCHER_FG, 0.1)
            };
            elements.push(rounded_rect(shaders, cell, color, 4.0, 0.0).into());
        }
        elements.push(
            rounded_rect(
                shaders,
                area,
                rgba(config::SWITCHER_BG, 1.0),
                config::BORDER_RADIUS,
                0.0,
            )
            .into(),
        );
        let (size, color) = shadow_params(false);
        elements.push(shadow_element(shaders, area, config::BORDER_RADIUS, size, color).into());
        elements
    }

    fn switcher_elements(
        &self,
        renderer: &mut GlesRenderer,
        output_geo: Rectangle<i32, Logical>,
        scale: Scale<f64>,
    ) -> Vec<RayonElement> {
        let (Some(switcher), Some(shaders)) = (&self.switcher, &self.shaders) else {
            return Vec::new();
        };

        let rows: Vec<(String, Option<Arc<Icon>>)> = switcher
            .windows
            .iter()
            .map(|w| (w.title(), w.icon()))
            .collect();
        let pad = config::SWITCHER_PADDING;
        let row_h = config::SWITCHER_ROW_HEIGHT;
        let max_rows = usize::try_from((output_geo.size.h - 2 * pad) / row_h)
            .unwrap_or(0)
            .max(1);
        // Scroll so the selection is always visible.
        let first = switcher.selected.saturating_sub(max_rows - 1);
        let visible = rows.len().min(max_rows);
        let width = config::SWITCHER_WIDTH.min(output_geo.size.w);
        let height = count_i32(visible) * row_h + 2 * pad;
        let area = Rectangle::new(
            (
                (output_geo.size.w - width) / 2,
                (output_geo.size.h - height) / 2,
            )
                .into(),
            (width, height).into(),
        );

        let rows = &rows[first..first + visible];
        let key = (
            rows.iter()
                .map(|(title, icon)| (title.clone(), icon.as_ref().map_or(0, |i| i.id)))
                .collect(),
            switcher.selected - first,
        );
        let mut cache = self.switcher_cache.borrow_mut();
        let cache = match &mut *cache {
            Some(c) if c.key == key => c,
            slot => {
                let buffer = self.render_switcher_rows(rows, key.1, width, height);
                slot.insert(SwitcherCache { key, buffer })
            }
        };

        let mut elements = Vec::new();
        if let Ok(text) = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            area.loc.to_f64().to_physical(scale),
            &cache.buffer,
            None,
            None,
            None,
            Kind::Unspecified,
        ) {
            elements.push(text.into());
        }

        let selected = count_i32(cache.key.1);
        let selection = Rectangle::new(
            area.loc + Point::from((pad, pad + selected * row_h)),
            (width - 2 * pad, row_h).into(),
        );
        elements.push(
            rounded_rect(
                shaders,
                selection,
                rgba(config::SWITCHER_SELECTED_BG, 1.0),
                4.0,
                0.0,
            )
            .into(),
        );
        elements.push(
            rounded_rect(
                shaders,
                area,
                rgba(config::SWITCHER_BG, 1.0),
                config::BORDER_RADIUS,
                0.0,
            )
            .into(),
        );
        let (size, color) = shadow_params(false);
        elements.push(shadow_element(shaders, area, config::BORDER_RADIUS, size, color).into());
        elements
    }

    fn render_switcher_rows(
        &self,
        rows: &[(String, Option<Arc<Icon>>)],
        selected: usize,
        width: i32,
        height: i32,
    ) -> MemoryRenderBuffer {
        let stride = usize::try_from(width).unwrap_or(0) * 4;
        let mut pixels = vec![0u8; stride * usize::try_from(height).unwrap_or(0)];
        let pad = config::SWITCHER_PADDING;
        let row_h = config::SWITCHER_ROW_HEIGHT;
        // Font sizes are in points; convert at 96 DPI.
        let size_px = config::SWITCHER_FONT_SIZE * 96.0 / 72.0;
        let line_h = (size_px * 1.4).ceil();
        let icon_size = config::SWITCHER_ICON_SIZE;
        let icon_x = pad + config::SWITCHER_TEXT_INSET;
        let text_x = icon_x + icon_size + config::SWITCHER_TEXT_INSET;

        let mut text = self.text.borrow_mut();
        for (i, (title, icon)) in rows.iter().enumerate() {
            if let Some(icon) = icon {
                let y = pad + count_i32(i) * row_h + (row_h - icon_size) / 2;
                blit_icon(&mut pixels, stride, icon_x, y, icon);
            }
            let color = if i == selected {
                config::SWITCHER_SELECTED_FG
            } else {
                config::SWITCHER_FG
            };
            #[expect(
                clippy::cast_possible_truncation,
                reason = "line_h is a small whole number"
            )]
            let y = pad + count_i32(i) * row_h + (row_h - line_h as i32) / 2;
            text.draw_line(
                &mut pixels,
                stride,
                text_x,
                y,
                width - text_x - pad - config::SWITCHER_TEXT_INSET,
                title,
                config::SWITCHER_FONT,
                size_px,
                line_h,
                color,
            );
        }

        MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Argb8888,
            (width, height),
            1,
            Transform::Normal,
            None,
        )
    }
}

/// Copies `icon` into a `stride`-wide ARGB8888 buffer with its top-left at `(x, y)`,
/// clipped to the buffer. The buffer is still transparent there, so no blending is needed.
fn blit_icon(pixels: &mut [u8], stride: usize, x: i32, y: i32, icon: &Icon) {
    let size = config::SWITCHER_ICON_SIZE as usize;
    let rows = pixels.len() / stride;
    let (x, y) = (
        usize::try_from(x).unwrap_or(0),
        usize::try_from(y).unwrap_or(0),
    );
    let width = size.min((stride / 4).saturating_sub(x));
    for row in 0..size.min(rows.saturating_sub(y)) {
        let dst = (y + row) * stride + x * 4;
        let src = row * size * 4;
        pixels[dst..dst + width * 4].copy_from_slice(&icon.pixels[src..src + width * 4]);
    }
}

/// A compositor-provided cursor image with its hotspot at `pos`.
fn image_cursor_elements(
    renderer: &mut GlesRenderer,
    cursor: &CursorImage,
    pos: Point<f64, Logical>,
    scale: Scale<f64>,
) -> Vec<RayonElement> {
    let loc = (pos - cursor.hotspot.to_f64()).to_physical(scale);
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        loc,
        &cursor.buffer,
        None,
        None,
        None,
        Kind::Cursor,
    )
    .map_or_default(|e| vec![e.into()])
}

/// Physical size helper used by the backends.
pub fn output_size(output: &Output) -> smithay::utils::Size<i32, Physical> {
    output.current_mode().map_or_default(|m| m.size)
}

/// Converts a pixel length to `f32` for shaders and text layout. Screen lengths stay far
/// below 2^24, past which `f32` cannot represent every integer.
#[expect(
    clippy::cast_precision_loss,
    reason = "pixel lengths are far below 2^24"
)]
pub const fn px(v: i32) -> f32 {
    v as f32
}

/// Converts a row or workspace count for pixel math.
fn count_i32(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}
