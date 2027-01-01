//! Messages between the watchdog and one worker. JSON lines over private pipes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Worker preparation: COM start-up and the data object. Never counted as handler time.
    Setup,
    /// `CoCreateInstance`, including loading the DLL.
    Activation,
    /// `IShellExtInit::Initialize`.
    Initialization,
    /// `IContextMenu::QueryContextMenu`.
    MenuConstruction,
    /// Releasing the handler after the measurement.
    Release,
}
impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Activation => "activation",
            Self::Initialization => "initialization",
            Self::MenuConstruction => "menu_construction",
            Self::Release => "release",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub nonce: String,
    pub clsid: String,
    /// True for the bundled test handler, which is activated from a manifest beside the worker.
    pub controlled: bool,
    pub file: String,
    /// A file extension, or one of the places in `discovery::place_class`.
    pub extension: String,
    pub flags: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Message {
    pub nonce: String,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    Begin { phase: Phase },
    End { phase: Phase, us: f64 },
    Failed { phase: Phase, hresult: i32 },
    Refused,
    Done { items: u32 },
    Released,
}

pub const MAX_LINE: usize = 1024;
pub const MAX_LINES: usize = 64;
