//! With `MOVE_SHOW_CONTENT` off, windows being moved, resized or maximized stay where
//! they are and an outline drawn on top shows where they are headed; the window only
//! takes on that geometry once the move ends.

use smithay::{
    backend::renderer::gles::element::PixelShaderElement,
    desktop::Window,
    utils::{Logical, Rectangle},
};

use crate::{
    config::{self, rgba},
    render::{RayonElement, rounded_rect},
    state::Rayon,
    window::WindowExt,
};

pub struct Outline {
    pub window: Window,
    pub rect: Rectangle<i32, Logical>,
    /// The size changed (or the window was snapped), so the client must be configured.
    pub resize: bool,
    /// Started by a keybinding: ends once its keys are released.
    pub keyboard: bool,
    /// Fill and border, kept so their ids stay stable while the outline moves.
    elements: Option<[PixelShaderElement; 2]>,
}

impl Outline {
    pub fn push(&self, out: &mut Vec<RayonElement>) {
        out.extend(
            self.elements
                .iter()
                .flatten()
                .cloned()
                .map(RayonElement::from),
        );
    }
}

impl Rayon {
    /// Shows `window` heading to `rect` until the outline is finished.
    pub fn show_outline(
        &mut self,
        window: &Window,
        rect: Rectangle<i32, Logical>,
        resize: bool,
        keyboard: bool,
    ) {
        // Elements are drawn in output coordinates.
        let area = Rectangle::new(rect.loc - self.output_area().loc, rect.size);
        if let Some(outline) = self.outlines.iter_mut().find(|o| o.window == *window) {
            outline.rect = rect;
            outline.resize |= resize;
            for element in outline.elements.iter_mut().flatten() {
                element.resize(area, None);
            }
        } else {
            let elements = self.shaders.as_ref().map(|shaders| {
                [
                    rounded_rect(
                        shaders,
                        area,
                        rgba(config::SWITCHER_SELECTED_BG, 1.0),
                        0.0,
                        crate::render::px(config::MOVE_OUTLINE_BORDER_WIDTH),
                    ),
                    rounded_rect(
                        shaders,
                        area,
                        rgba(
                            config::SWITCHER_SELECTED_BG,
                            config::MOVE_OUTLINE_FILL_ALPHA,
                        ),
                        0.0,
                        0.0,
                    ),
                ]
            });
            self.outlines.push(Outline {
                window: window.clone(),
                rect,
                resize,
                keyboard,
                elements,
            });
        }
        self.queue_redraw();
    }

    /// The geometry `window` is headed to, if it has an outline.
    pub fn outline_rect(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        self.outlines
            .iter()
            .find(|o| o.window == *window)
            .map(|o| o.rect)
    }

    pub fn take_outline(&mut self, window: &Window) -> Option<Outline> {
        let idx = self.outlines.iter().position(|o| o.window == *window)?;
        self.queue_redraw();
        Some(self.outlines.remove(idx))
    }

    /// Gives the window the outline's geometry.
    pub fn finish_outline(&mut self, window: &Window) {
        let Some(outline) = self.take_outline(window) else {
            return;
        };
        // It may have been hidden (minimized, sent to another workspace) meanwhile.
        if self.space.element_location(window).is_none() {
            return;
        }
        if outline.resize {
            window.request_geometry(outline.rect, window.is_maximized());
        }
        self.move_window(window, outline.rect.loc);
    }

    /// Finishes keyboard outlines once no modifier or bound key is held any more.
    pub fn update_keyboard_outlines(&mut self, mods_held: bool) {
        if mods_held || !self.suppressed_keys.is_empty() {
            return;
        }
        let windows: Vec<_> = self
            .outlines
            .iter()
            .filter(|o| o.keyboard)
            .map(|o| o.window.clone())
            .collect();
        for window in &windows {
            self.finish_outline(window);
        }
    }
}
