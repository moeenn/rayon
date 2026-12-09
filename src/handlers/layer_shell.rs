use smithay::{
    delegate_layer_shell,
    desktop::{LayerSurface, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        shell::wlr_layer::{
            KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData,
            WlrLayerShellHandler, WlrLayerShellState,
        },
    },
};

use crate::{focus::KeyboardFocusTarget, state::Rayon};

impl WlrLayerShellHandler for Rayon {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.output().cloned());
        let Some(output) = output else {
            surface.send_close();
            return;
        };
        let mut map = layer_map_for_output(&output);
        if let Err(err) = map.map_layer(&LayerSurface::new(surface, namespace)) {
            tracing::warn!("failed to map layer surface: {err}");
        }
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let Some(output) = self.output().cloned() else {
            return;
        };
        let mut map = layer_map_for_output(&output);
        let layer = map
            .layers()
            .find(|l| l.layer_surface() == &surface)
            .cloned();
        if let Some(layer) = layer {
            map.unmap_layer(&layer);
        }
        drop(map);

        let had_focus = matches!(
            self.keyboard.current_focus(),
            Some(KeyboardFocusTarget::Surface(s)) if &s == surface.wl_surface()
        );
        if had_focus {
            self.focus_next_available();
        }
        self.relayout_maximized();
    }
}

delegate_layer_shell!(Rayon);

impl Rayon {
    /// Handles commits to layer surfaces: arranges them and sends the initial configure.
    /// Returns `true` if `surface` belonged to a layer surface.
    pub fn handle_layer_commit(&mut self, surface: &WlSurface) -> bool {
        let Some(output) = self.output().cloned() else {
            return false;
        };
        let mut map = layer_map_for_output(&output);
        let Some(layer) = map
            .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .cloned()
        else {
            return false;
        };

        let initial_configure_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .and_then(|data| data.lock().ok())
                .is_some_and(|data| data.initial_configure_sent)
        });
        map.arrange();
        if !initial_configure_sent {
            layer.layer_surface().send_configure();
        }
        drop(map);

        // Launchers and similar overlays want the keyboard as soon as they appear.
        let wants_focus = matches!(layer.layer(), Layer::Top | Layer::Overlay)
            && layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive;
        if wants_focus && !self.lock.is_locked() {
            let focused = self.keyboard.current_focus();
            if focused != Some(KeyboardFocusTarget::Surface(surface.clone())) {
                self.set_keyboard_focus(Some(KeyboardFocusTarget::Surface(surface.clone())));
            }
        }

        self.relayout_maximized();
        true
    }

    /// Keeps maximized windows filling the usable area after exclusive zones change.
    fn relayout_maximized(&mut self) {
        let area = self.usable_area();
        if area == self.last_usable_area {
            return;
        }
        self.last_usable_area = area;
        let windows: Vec<_> = self.workspaces.all_windows().cloned().collect();
        for window in windows {
            use crate::window::WindowExt;
            if window.is_maximized() {
                window.request_geometry(area, true);
                if self.space.element_location(&window).is_some() {
                    self.move_window(&window, area.loc);
                } else {
                    window.with_state(|s| s.location = area.loc);
                }
            }
        }
    }
}
