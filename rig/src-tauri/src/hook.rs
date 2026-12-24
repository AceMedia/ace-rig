//! The part of Ace Rig that works inside Explorer, seen from Ace Rig's side.
//!
//! Windows 11 refuses to resize its taskbar from outside, so a small library is loaded into
//! Explorer to do it. This module loads it, watches it and takes it out again. It is off
//! unless the user turns it on, and it must fail safe: see `HookStatus::Tripped`.

use serde::{Deserialize, Serialize};

/// Where the icons sit along the taskbar. On a side taskbar, Start is the top.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Start,
    #[default]
    Center,
    End,
}

/// The taskbar's shape. `Dock` floats clear of the edge, only as long as its icons need.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Bar,
    Dock,
}

/// How the taskbar looks. Sizes are pixels at 100% scaling.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Look {
    pub shape: Shape,
    /// Dock only: the space between the dock and the screen edge.
    pub gap: u32,
    /// Dock only: how round the corners are.
    pub radius: u32,
    /// How large an icon grows under the pointer, in percent. 100 turns it off.
    pub magnify: u32,
    /// The background's strength, in percent. None keeps Windows' own background.
    pub opacity: Option<u32>,
}

impl Default for Look {
    fn default() -> Self {
        Look { shape: Shape::Bar, gap: 8, radius: 16, magnify: 100, opacity: None }
    }
}

/// What the library is asked to do. The defaults leave the taskbar as Windows draws it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct HookConfig {
    /// Thickness in pixels at 100% scaling: width on a side taskbar. 0 keeps Windows' own.
    pub thickness: u32,
    pub align: Align,
    pub look: Look,
    /// The taskbar's inner edge can be dragged to resize it.
    pub drag_resize: bool,
    /// A right-click on an empty part of the taskbar opens Ace Rig's menu.
    pub context_menu: bool,
}

impl Default for HookConfig {
    fn default() -> Self {
        HookConfig { thickness: 0, align: Align::Center, look: Look::default(), drag_resize: true, context_menu: true }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum HookStatus {
    Off,
    On,
    /// The crash guard turned it off. It stays off until the user turns it on again.
    Tripped { reason: String },
    Unsupported { reason: String },
}

/// Sent back from inside Explorer.
#[derive(Clone, Debug, PartialEq)]
pub enum HookEvent {
    /// The user finished dragging the edge: the new thickness at 100% scaling.
    Resized(u32),
    /// Right-click on an empty part of the taskbar, in screen pixels.
    ContextMenu { x: i32, y: i32 },
    /// The status changed without being asked to, for example the crash guard tripped.
    Status(HookStatus),
}

pub fn status() -> HookStatus {
    HookStatus::Unsupported { reason: "The Explorer part is not built yet.".into() }
}

/// Sets the one listener for events. Called once, at start.
pub fn listen(_on_event: impl Fn(HookEvent) + Send + Sync + 'static) {}

/// Loads the library and applies `config`; applies `config` again if it is already loaded.
pub fn enable(_config: &HookConfig) -> Result<(), String> {
    Err("The Explorer part is not built yet.".into())
}

/// Puts the taskbar back as Windows draws it and takes the library out of Explorer.
pub fn disable() -> Result<(), String> {
    Ok(())
}
