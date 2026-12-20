//! `zwlr_foreign_toplevel_management_v1` implementation.
//!
//! Waybar's `wlr/taskbar` module (and similar panels) use this wlroots protocol to
//! list and control open windows. Smithay ships the newer
//! `ext-foreign-toplevel-list-v1` only, so the legacy protocol is implemented here.

use smithay::{
    desktop::Window,
    output::Output,
    utils::Rectangle,
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, backend::ClientId,
    },
};
use wayland_protocols_wlr::foreign_toplevel::v1::server::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use crate::{state::Rayon, window::WindowExt};

const STATE_MAXIMIZED: u32 = 0;
const STATE_MINIMIZED: u32 = 1;
const STATE_ACTIVATED: u32 = 2;
const STATE_FULLSCREEN: u32 = 3;

#[derive(Debug, Default)]
pub struct ForeignToplevelState {
    managers: Vec<Manager>,
}

#[derive(Debug)]
struct Manager {
    resource: ZwlrForeignToplevelManagerV1,
    version: u32,
    toplevels: Vec<ManagerToplevel>,
}

#[derive(Debug)]
struct ManagerToplevel {
    window: Window,
    /// `None` once the client destroyed the handle for this toplevel.
    handle: Option<ZwlrForeignToplevelHandleV1>,
    title: String,
    app_id: String,
    states: Vec<u32>,
    /// Outputs we already sent `output_enter` for.
    outputs: Vec<Output>,
}

/// Current properties of a window as seen by a foreign toplevel client.
struct ToplevelInfo {
    window: Window,
    title: String,
    app_id: String,
    states: Vec<u32>,
    outputs: Vec<Output>,
}

impl ForeignToplevelState {
    pub fn new<D>(dh: &DisplayHandle) -> Self
    where
        D: GlobalDispatch<ZwlrForeignToplevelManagerV1, ()>
            + Dispatch<ZwlrForeignToplevelManagerV1, ()>
            + Dispatch<ZwlrForeignToplevelHandleV1, ()>
            + 'static,
    {
        // Version 2 adds set/unset_fullscreen; version 3 only adds the `parent`
        // event, which isn't needed here.
        dh.create_global::<D, ZwlrForeignToplevelManagerV1, ()>(2, ());
        Self::default()
    }

    fn window_for_handle(&self, resource: &ZwlrForeignToplevelHandleV1) -> Option<Window> {
        self.managers
            .iter()
            .flat_map(|m| m.toplevels.iter())
            .find(|t| t.handle.as_ref() == Some(resource))
            .map(|t| t.window.clone())
    }

    fn handle_destroyed(&mut self, resource: &ZwlrForeignToplevelHandleV1) {
        for manager in &mut self.managers {
            for toplevel in &mut manager.toplevels {
                if toplevel.handle.as_ref() == Some(resource) {
                    toplevel.handle = None;
                }
            }
        }
    }
}

fn encode_states(states: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(states.len() * 4);
    for state in states {
        bytes.extend_from_slice(&state.to_ne_bytes());
    }
    bytes
}

impl Rayon {
    /// Brings the state advertised to foreign toplevel clients up to date with the
    /// compositor's windows. Sends the initial `toplevel` event for newly opened
    /// windows and `closed` for windows that have gone away.
    pub fn sync_foreign_toplevels(&mut self) {
        let focused = self.focused_window();
        let windows: Vec<Window> = self.workspaces.all_windows().cloned().collect();
        let infos: Vec<ToplevelInfo> = windows
            .into_iter()
            .map(|window| {
                let mapped = self.space.element_location(&window).is_some();
                let minimized = window.with_state(|s| s.minimized);
                // Taskbars only list toplevels on their own output, so minimized windows
                // of the current workspace keep the outputs of where they were last shown.
                let listed = mapped
                    || (minimized && self.workspaces.current().windows.contains(&window));
                let outputs = if mapped {
                    self.space.outputs_for_element(&window)
                } else if listed {
                    let last = Rectangle::new(
                        window.with_state(|s| s.location),
                        window.geometry().size,
                    );
                    self.space
                        .outputs()
                        .filter(|o| {
                            self.space
                                .output_geometry(o)
                                .is_some_and(|geo| geo.overlaps(last))
                        })
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                let outputs = if outputs.is_empty() && listed {
                    self.space.outputs().cloned().collect()
                } else {
                    outputs
                };

                let mut states = Vec::new();
                if window.is_maximized() {
                    states.push(STATE_MAXIMIZED);
                }
                if minimized {
                    states.push(STATE_MINIMIZED);
                }
                if focused.as_ref() == Some(&window) {
                    states.push(STATE_ACTIVATED);
                }
                if window.is_fullscreen() {
                    states.push(STATE_FULLSCREEN);
                }

                ToplevelInfo {
                    title: window.title(),
                    app_id: window.app_id(),
                    states,
                    outputs,
                    window,
                }
            })
            .collect();

        let dh = self.display_handle.clone();
        let mut manager_idx = 0;
        while manager_idx < self.foreign_toplevel_state.managers.len() {
            let manager = &mut self.foreign_toplevel_state.managers[manager_idx];
            let Some(client) = manager.resource.client() else {
                self.foreign_toplevel_state.managers.remove(manager_idx);
                continue;
            };
            let version = manager.version;

            // The toplevel object stays alive after `closed` until the client
            // destroys it, so simply drop our bookkeeping.
            let mut idx = 0;
            while idx < manager.toplevels.len() {
                if infos
                    .iter()
                    .any(|info| info.window == manager.toplevels[idx].window)
                {
                    idx += 1;
                    continue;
                }
                let toplevel = manager.toplevels.remove(idx);
                if let Some(handle) = toplevel.handle {
                    handle.closed();
                }
            }

            for info in &infos {
                if let Some(toplevel) = manager
                    .toplevels
                    .iter_mut()
                    .find(|t| t.window == info.window)
                {
                    let Some(handle) = toplevel.handle.clone() else {
                        continue;
                    };
                    let mut changed = false;

                    if toplevel.title != info.title {
                        toplevel.title = info.title.clone();
                        handle.title(info.title.clone());
                        changed = true;
                    }
                    if toplevel.app_id != info.app_id {
                        toplevel.app_id = info.app_id.clone();
                        handle.app_id(info.app_id.clone());
                        changed = true;
                    }
                    if toplevel.states != info.states {
                        toplevel.states = info.states.clone();
                        handle.state(encode_states(&info.states));
                        changed = true;
                    }

                    let previous = std::mem::take(&mut toplevel.outputs);
                    for output in previous {
                        if info.outputs.contains(&output) {
                            toplevel.outputs.push(output);
                        } else if let Some(wl_output) = output.client_outputs(&client).next() {
                            handle.output_leave(&wl_output);
                            changed = true;
                        }
                    }
                    for output in &info.outputs {
                        if toplevel.outputs.contains(output) {
                            continue;
                        }
                        if let Some(wl_output) = output.client_outputs(&client).next() {
                            handle.output_enter(&wl_output);
                            toplevel.outputs.push(output.clone());
                            changed = true;
                        }
                    }

                    if changed {
                        handle.done();
                    }
                    continue;
                }

                let Ok(handle) = client.create_resource::<ZwlrForeignToplevelHandleV1, (), Rayon>(
                    &dh,
                    version,
                    (),
                ) else {
                    continue;
                };
                manager.resource.toplevel(&handle);
                handle.title(info.title.clone());
                handle.app_id(info.app_id.clone());
                handle.state(encode_states(&info.states));
                let mut entered = Vec::new();
                for output in &info.outputs {
                    if let Some(wl_output) = output.client_outputs(&client).next() {
                        handle.output_enter(&wl_output);
                        entered.push(output.clone());
                    }
                }
                handle.done();

                manager.toplevels.push(ManagerToplevel {
                    window: info.window.clone(),
                    handle: Some(handle),
                    title: info.title.clone(),
                    app_id: info.app_id.clone(),
                    states: info.states.clone(),
                    outputs: entered,
                });
            }

            manager_idx += 1;
        }
    }

    fn unminimize_window(&mut self, window: &Window) {
        if !window.with_state(|s| s.minimized) {
            return;
        }
        let on_current = self
            .workspaces
            .current()
            .windows
            .iter()
            .any(|w| w == window);
        if on_current {
            self.show_window(window);
            self.focus_window(window);
        } else {
            window.with_state(|s| s.minimized = false);
            self.sync_foreign_toplevels();
        }
    }

    fn activate_window(&mut self, window: &Window) {
        let on_current = self
            .workspaces
            .current()
            .windows
            .iter()
            .any(|w| w == window);
        if !on_current {
            let Some(index) = self.workspaces.index_of(window) else {
                return;
            };
            self.switch_workspace(index);
        }
        if window.with_state(|s| s.minimized) || self.space.element_location(window).is_none() {
            self.show_window(window);
        }
        self.focus_window(window);
    }
}

impl GlobalDispatch<ZwlrForeignToplevelManagerV1, ()> for Rayon {
    fn bind(
        state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        let version = manager.version();
        state.foreign_toplevel_state.managers.push(Manager {
            resource: manager,
            version,
            toplevels: Vec::new(),
        });
        state.sync_foreign_toplevels();
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_foreign_toplevel_manager_v1::Request::Stop => {
                state
                    .foreign_toplevel_state
                    .managers
                    .retain(|m| m.resource != *resource);
                resource.finished();
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &ZwlrForeignToplevelManagerV1,
        _data: &(),
    ) {
        state
            .foreign_toplevel_state
            .managers
            .retain(|m| m.resource != *resource);
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Rayon {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let window = state.foreign_toplevel_state.window_for_handle(resource);
        match request {
            zwlr_foreign_toplevel_handle_v1::Request::SetMaximized => {
                if let Some(window) = window
                    && !window.is_maximized()
                {
                    state.toggle_maximize(&window);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::UnsetMaximized => {
                if let Some(window) = window
                    && window.is_maximized()
                {
                    state.toggle_maximize(&window);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::SetMinimized => {
                if let Some(window) = window
                    && !window.with_state(|s| s.minimized)
                {
                    if state.space.element_location(&window).is_some() {
                        state.minimize(&window);
                    } else {
                        window.with_state(|s| s.minimized = true);
                        state.sync_foreign_toplevels();
                    }
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::UnsetMinimized => {
                if let Some(window) = window {
                    state.unminimize_window(&window);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::Activate { .. } => {
                if let Some(window) = window {
                    state.activate_window(&window);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::Close => {
                if let Some(window) = window {
                    window.close();
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::SetRectangle { .. } => {}
            zwlr_foreign_toplevel_handle_v1::Request::SetFullscreen { .. } => {
                if let Some(window) = window {
                    state.set_fullscreen(&window, true);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::UnsetFullscreen => {
                if let Some(window) = window {
                    state.set_fullscreen(&window, false);
                }
            }
            zwlr_foreign_toplevel_handle_v1::Request::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &ZwlrForeignToplevelHandleV1,
        _data: &(),
    ) {
        state.foreign_toplevel_state.handle_destroyed(resource);
    }
}
