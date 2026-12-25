//! One shape for every setting a page can show, so the graphics page, the Windows pages and
//! the tray menu are drawn by the same code and a new setting needs no new screen.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// What a setting looks like. `value`, `default` and what a page sends back are, by kind:
/// Toggle a boolean, Range a number, Choice one of the choices' values, Hotkey text such as
/// "Win+Alt+T" ("" for none), Colour one of the choices' values or "#rrggbb", Curve a list of [x, y] points, Action nothing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Kind {
    Toggle,
    Range { min: f64, max: f64, step: f64, unit: String },
    Choice { choices: Vec<Choice> },
    Hotkey,
    /// A colour of one's own, or one of these.
    Colour { choices: Vec<Choice> },
    Curve { x_min: f64, x_max: f64, x_unit: String, y_min: f64, y_max: f64, y_unit: String, points: usize },
    Action { verb: String },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Control {
    pub id: String,
    pub label: String,
    pub help: String,
    pub group: String,
    #[serde(flatten)]
    pub kind: Kind,
    /// Read from the system each time. Null when it could not be read.
    pub value: Value,
    pub default: Value,
    /// Why it cannot be changed here. None when it can.
    pub locked: Option<String>,
    /// The change is undone by itself unless the user confirms it in time.
    pub confirm: bool,
    /// "", "signout", "explorer" or "restart": what the change needs before it shows.
    pub needs: String,
}

/// A change waiting for the user to keep it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: String,
    pub label: String,
    pub seconds_left: u32,
}
