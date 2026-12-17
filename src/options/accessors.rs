//! Generated typed option accessors. Do not edit; run `tools/generate_options.py`.
// Source repository: https://github.com/zigai/gotmux
// Source commit: 04a0043c340b2b7a9841305ece8a3936018ff1bc
// Source path: internal/schema/options.json

use super::{OptionValue, PaneOptions, Scope, ServerOptions, SessionOptions, WindowOptions};
use crate::error::{Error, Result};
use crate::input::Key;

fn parse_bool(value: String) -> Result<bool> {
    match value.as_str() {
        "on" | "1" => return Ok(true),
        "off" | "0" => return Ok(false),
        _ => {
            return Err(Error::Protocol(format!(
                "invalid boolean option value: {value:?}"
            )));
        }
    }
}

fn parse_integer(value: String, minimum: i64, maximum: i64) -> Result<i64> {
    let number = value.parse::<i64>().map_err(|source| {
        return Error::protocol_source(format!("invalid integer option value: {value:?}"), source);
    })?;
    if !(minimum..=maximum).contains(&number) {
        return Err(Error::Protocol(format!(
            "option value {number} outside {minimum}..={maximum}"
        )));
    }
    return Ok(number);
}

fn validate_integer(value: i64, minimum: i64, maximum: i64) -> Result<()> {
    if !(minimum..=maximum).contains(&value) {
        return Err(Error::InvalidArgument(format!(
            "option value {value} outside {minimum}..={maximum}"
        )));
    }
    return Ok(());
}

fn parse_key(value: String) -> Result<Key> {
    return Key::try_from(value)
        .map_err(|source| return Error::protocol_source("invalid key option value", source));
}

/// Values for the `AllowPassthrough` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AllowPassthrough {
    /// The `all` value.
    All,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl AllowPassthrough {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "all" => Self::All,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::All => return Ok("all"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `BellAction` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BellAction {
    /// The `any` value.
    Any,
    /// The `current` value.
    Current,
    /// The `none` value.
    None,
    /// The `other` value.
    Other,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl BellAction {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "any" => Self::Any,
            "current" => Self::Current,
            "none" => Self::None,
            "other" => Self::Other,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Any => return Ok("any"),
            Self::Current => return Ok("current"),
            Self::None => return Ok("none"),
            Self::Other => return Ok("other"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `Clipboard` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Clipboard {
    /// The `external` value.
    External,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl Clipboard {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "external" => Self::External,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::External => return Ok("external"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `ClockModeStyle` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClockModeStyle {
    /// The `12` value.
    Value12,
    /// The `12-with-seconds` value.
    Value12WithSeconds,
    /// The `24` value.
    Value24,
    /// The `24-with-seconds` value.
    Value24WithSeconds,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl ClockModeStyle {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "12" => Self::Value12,
            "12-with-seconds" => Self::Value12WithSeconds,
            "24" => Self::Value24,
            "24-with-seconds" => Self::Value24WithSeconds,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Value12 => return Ok("12"),
            Self::Value12WithSeconds => return Ok("12-with-seconds"),
            Self::Value24 => return Ok("24"),
            Self::Value24WithSeconds => return Ok("24-with-seconds"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `CursorStyle` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CursorStyle {
    /// The `bar` value.
    Bar,
    /// The `blinking-bar` value.
    BlinkingBar,
    /// The `blinking-block` value.
    BlinkingBlock,
    /// The `blinking-underline` value.
    BlinkingUnderline,
    /// The `block` value.
    Block,
    /// The `default` value.
    Default,
    /// The `underline` value.
    Underline,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl CursorStyle {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "bar" => Self::Bar,
            "blinking-bar" => Self::BlinkingBar,
            "blinking-block" => Self::BlinkingBlock,
            "blinking-underline" => Self::BlinkingUnderline,
            "block" => Self::Block,
            "default" => Self::Default,
            "underline" => Self::Underline,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Bar => return Ok("bar"),
            Self::BlinkingBar => return Ok("blinking-bar"),
            Self::BlinkingBlock => return Ok("blinking-block"),
            Self::BlinkingUnderline => return Ok("blinking-underline"),
            Self::Block => return Ok("block"),
            Self::Default => return Ok("default"),
            Self::Underline => return Ok("underline"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `DestroyUnattached` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DestroyUnattached {
    /// The `keep-group` value.
    KeepGroup,
    /// The `keep-last` value.
    KeepLast,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl DestroyUnattached {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "keep-group" => Self::KeepGroup,
            "keep-last" => Self::KeepLast,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::KeepGroup => return Ok("keep-group"),
            Self::KeepLast => return Ok("keep-last"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `DetachOnDestroy` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DetachOnDestroy {
    /// The `next` value.
    Next,
    /// The `no-detached` value.
    NoDetached,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// The `previous` value.
    Previous,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl DetachOnDestroy {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "next" => Self::Next,
            "no-detached" => Self::NoDetached,
            "off" => Self::Off,
            "on" => Self::On,
            "previous" => Self::Previous,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Next => return Ok("next"),
            Self::NoDetached => return Ok("no-detached"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Previous => return Ok("previous"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `ExtendedKeys` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExtendedKeys {
    /// The `always` value.
    Always,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl ExtendedKeys {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "always" => Self::Always,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Always => return Ok("always"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `ExtendedKeysFormat` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExtendedKeysFormat {
    /// The `csi-u` value.
    CsiU,
    /// The `xterm` value.
    Xterm,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl ExtendedKeysFormat {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "csi-u" => Self::CsiU,
            "xterm" => Self::Xterm,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::CsiU => return Ok("csi-u"),
            Self::Xterm => return Ok("xterm"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `MenuBorderLines` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MenuBorderLines {
    /// The `double` value.
    Double,
    /// The `heavy` value.
    Heavy,
    /// The `none` value.
    None,
    /// The `padded` value.
    Padded,
    /// The `rounded` value.
    Rounded,
    /// The `simple` value.
    Simple,
    /// The `single` value.
    Single,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl MenuBorderLines {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "double" => Self::Double,
            "heavy" => Self::Heavy,
            "none" => Self::None,
            "padded" => Self::Padded,
            "rounded" => Self::Rounded,
            "simple" => Self::Simple,
            "single" => Self::Single,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Double => return Ok("double"),
            Self::Heavy => return Ok("heavy"),
            Self::None => return Ok("none"),
            Self::Padded => return Ok("padded"),
            Self::Rounded => return Ok("rounded"),
            Self::Simple => return Ok("simple"),
            Self::Single => return Ok("single"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `MessageLine` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MessageLine {
    /// The `0` value.
    Value0,
    /// The `1` value.
    Value1,
    /// The `2` value.
    Value2,
    /// The `3` value.
    Value3,
    /// The `4` value.
    Value4,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl MessageLine {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "0" => Self::Value0,
            "1" => Self::Value1,
            "2" => Self::Value2,
            "3" => Self::Value3,
            "4" => Self::Value4,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Value0 => return Ok("0"),
            Self::Value1 => return Ok("1"),
            Self::Value2 => return Ok("2"),
            Self::Value3 => return Ok("3"),
            Self::Value4 => return Ok("4"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `ModeKeys` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ModeKeys {
    /// The `emacs` value.
    Emacs,
    /// The `vi` value.
    Vi,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl ModeKeys {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "emacs" => Self::Emacs,
            "vi" => Self::Vi,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Emacs => return Ok("emacs"),
            Self::Vi => return Ok("vi"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `PaneBorderIndicators` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaneBorderIndicators {
    /// The `arrows` value.
    Arrows,
    /// The `both` value.
    Both,
    /// The `colour` value.
    Colour,
    /// The `off` value.
    Off,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl PaneBorderIndicators {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "arrows" => Self::Arrows,
            "both" => Self::Both,
            "colour" => Self::Colour,
            "off" => Self::Off,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Arrows => return Ok("arrows"),
            Self::Both => return Ok("both"),
            Self::Colour => return Ok("colour"),
            Self::Off => return Ok("off"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `PaneBorderLineStyle` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaneBorderLineStyle {
    /// The `double` value.
    Double,
    /// The `heavy` value.
    Heavy,
    /// The `number` value.
    Number,
    /// The `simple` value.
    Simple,
    /// The `single` value.
    Single,
    /// The `spaces` value.
    Spaces,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl PaneBorderLineStyle {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "double" => Self::Double,
            "heavy" => Self::Heavy,
            "number" => Self::Number,
            "simple" => Self::Simple,
            "single" => Self::Single,
            "spaces" => Self::Spaces,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Double => return Ok("double"),
            Self::Heavy => return Ok("heavy"),
            Self::Number => return Ok("number"),
            Self::Simple => return Ok("simple"),
            Self::Single => return Ok("single"),
            Self::Spaces => return Ok("spaces"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `PaneScrollbars` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaneScrollbars {
    /// The `modal` value.
    Modal,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl PaneScrollbars {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "modal" => Self::Modal,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Modal => return Ok("modal"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `PaneScrollbarsPosition` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaneScrollbarsPosition {
    /// The `left` value.
    Left,
    /// The `right` value.
    Right,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl PaneScrollbarsPosition {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Left => return Ok("left"),
            Self::Right => return Ok("right"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `PaneStatus` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaneStatus {
    /// The `bottom` value.
    Bottom,
    /// The `off` value.
    Off,
    /// The `top` value.
    Top,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl PaneStatus {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "bottom" => Self::Bottom,
            "off" => Self::Off,
            "top" => Self::Top,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Bottom => return Ok("bottom"),
            Self::Off => return Ok("off"),
            Self::Top => return Ok("top"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `RemainOnExit` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RemainOnExit {
    /// The `failed` value.
    Failed,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl RemainOnExit {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "failed" => Self::Failed,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Failed => return Ok("failed"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `Status` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Status {
    /// The `2` value.
    Value2,
    /// The `3` value.
    Value3,
    /// The `4` value.
    Value4,
    /// The `5` value.
    Value5,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl Status {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "2" => Self::Value2,
            "3" => Self::Value3,
            "4" => Self::Value4,
            "5" => Self::Value5,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Value2 => return Ok("2"),
            Self::Value3 => return Ok("3"),
            Self::Value4 => return Ok("4"),
            Self::Value5 => return Ok("5"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `StatusJustify` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StatusJustify {
    /// The `absolute-centre` value.
    AbsoluteCentre,
    /// The `centre` value.
    Centre,
    /// The `left` value.
    Left,
    /// The `right` value.
    Right,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl StatusJustify {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "absolute-centre" => Self::AbsoluteCentre,
            "centre" => Self::Centre,
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::AbsoluteCentre => return Ok("absolute-centre"),
            Self::Centre => return Ok("centre"),
            Self::Left => return Ok("left"),
            Self::Right => return Ok("right"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `StatusKeys` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StatusKeys {
    /// The `emacs` value.
    Emacs,
    /// The `vi` value.
    Vi,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl StatusKeys {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "emacs" => Self::Emacs,
            "vi" => Self::Vi,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Emacs => return Ok("emacs"),
            Self::Vi => return Ok("vi"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `StatusPosition` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StatusPosition {
    /// The `bottom` value.
    Bottom,
    /// The `top` value.
    Top,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl StatusPosition {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "bottom" => Self::Bottom,
            "top" => Self::Top,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Bottom => return Ok("bottom"),
            Self::Top => return Ok("top"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `VisualBell` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VisualBell {
    /// The `both` value.
    Both,
    /// The `off` value.
    Off,
    /// The `on` value.
    On,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl VisualBell {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "both" => Self::Both,
            "off" => Self::Off,
            "on" => Self::On,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Both => return Ok("both"),
            Self::Off => return Ok("off"),
            Self::On => return Ok("on"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
/// Values for the `WindowSize` option choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WindowSize {
    /// The `largest` value.
    Largest,
    /// The `latest` value.
    Latest,
    /// The `manual` value.
    Manual,
    /// The `smallest` value.
    Smallest,
    /// A native value unknown to this schema; readable but not settable.
    Unknown(String),
}
impl WindowSize {
    fn from_wire(value: String) -> Self {
        return match value.as_str() {
            "largest" => Self::Largest,
            "latest" => Self::Latest,
            "manual" => Self::Manual,
            "smallest" => Self::Smallest,
            _ => Self::Unknown(value),
        };
    }
    fn setting(&self) -> Result<&str> {
        match self {
            Self::Largest => return Ok("largest"),
            Self::Latest => return Ok("latest"),
            Self::Manual => return Ok("manual"),
            Self::Smallest => return Ok("smallest"),
            Self::Unknown(_) => {
                return Err(Error::InvalidArgument(
                    "unknown option choice cannot be set".into(),
                ));
            }
        }
    }
}
impl PaneOptions {
    /// Reads local, effective and origin values of `allow-passthrough`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_passthrough(&self) -> Result<OptionValue<AllowPassthrough>> {
        return self.text("allow-passthrough")?.try_map(|value| {
            return Ok(AllowPassthrough::from_wire(value));
        });
    }
    /// Sets `allow-passthrough`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_passthrough(&self, value: &AllowPassthrough) -> Result<()> {
        return self.set("allow-passthrough", value.setting()?);
    }
    /// Unsets the local `allow-passthrough` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_passthrough(&self) -> Result<()> {
        return self.unset("allow-passthrough");
    }
    /// Reads local, effective and origin values of `allow-rename`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_rename(&self) -> Result<OptionValue<bool>> {
        return self.text("allow-rename")?.try_map(parse_bool);
    }
    /// Sets `allow-rename`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_rename(&self, value: bool) -> Result<()> {
        return self.set("allow-rename", if value { "on" } else { "off" });
    }
    /// Unsets the local `allow-rename` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_rename(&self) -> Result<()> {
        return self.unset("allow-rename");
    }
    /// Reads local, effective and origin values of `allow-set-title`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_set_title(&self) -> Result<OptionValue<bool>> {
        return self.text("allow-set-title")?.try_map(parse_bool);
    }
    /// Sets `allow-set-title`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_set_title(&self, value: bool) -> Result<()> {
        return self.set("allow-set-title", if value { "on" } else { "off" });
    }
    /// Unsets the local `allow-set-title` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_set_title(&self) -> Result<()> {
        return self.unset("allow-set-title");
    }
    /// Reads local, effective and origin values of `alternate-screen`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn alternate_screen(&self) -> Result<OptionValue<bool>> {
        return self.text("alternate-screen")?.try_map(parse_bool);
    }
    /// Sets `alternate-screen`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_alternate_screen(&self, value: bool) -> Result<()> {
        return self.set("alternate-screen", if value { "on" } else { "off" });
    }
    /// Unsets the local `alternate-screen` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_alternate_screen(&self) -> Result<()> {
        return self.unset("alternate-screen");
    }
    /// Reads local, effective and origin values of `copy-mode-position-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_position_format(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-position-format");
    }
    /// Sets `copy-mode-position-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_position_format(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-position-format", value);
    }
    /// Unsets the local `copy-mode-position-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_position_format(&self) -> Result<()> {
        return self.unset("copy-mode-position-format");
    }
    /// Reads local, effective and origin values of `cursor-colour`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn cursor_colour(&self) -> Result<OptionValue<String>> {
        return self.text("cursor-colour");
    }
    /// Sets `cursor-colour`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_cursor_colour(&self, value: &str) -> Result<()> {
        return self.set("cursor-colour", value);
    }
    /// Unsets the local `cursor-colour` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_cursor_colour(&self) -> Result<()> {
        return self.unset("cursor-colour");
    }
    /// Reads local, effective and origin values of `cursor-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn cursor_style(&self) -> Result<OptionValue<CursorStyle>> {
        return self.text("cursor-style")?.try_map(|value| {
            return Ok(CursorStyle::from_wire(value));
        });
    }
    /// Sets `cursor-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_cursor_style(&self, value: &CursorStyle) -> Result<()> {
        return self.set("cursor-style", value.setting()?);
    }
    /// Unsets the local `cursor-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_cursor_style(&self) -> Result<()> {
        return self.unset("cursor-style");
    }
    /// Reads local, effective and origin values of `pane-border-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_format(&self) -> Result<OptionValue<String>> {
        return self.text("pane-border-format");
    }
    /// Sets `pane-border-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_format(&self, value: &str) -> Result<()> {
        return self.set("pane-border-format", value);
    }
    /// Unsets the local `pane-border-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_format(&self) -> Result<()> {
        return self.unset("pane-border-format");
    }
    /// Reads local, effective and origin values of `pane-scrollbars-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_scrollbars_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-scrollbars-style");
    }
    /// Sets `pane-scrollbars-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_scrollbars_style(&self, value: &str) -> Result<()> {
        return self.set("pane-scrollbars-style", value);
    }
    /// Unsets the local `pane-scrollbars-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_scrollbars_style(&self) -> Result<()> {
        return self.unset("pane-scrollbars-style");
    }
    /// Reads local, effective and origin values of `remain-on-exit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn remain_on_exit(&self) -> Result<OptionValue<RemainOnExit>> {
        return self.text("remain-on-exit")?.try_map(|value| {
            return Ok(RemainOnExit::from_wire(value));
        });
    }
    /// Sets `remain-on-exit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_remain_on_exit(&self, value: &RemainOnExit) -> Result<()> {
        return self.set("remain-on-exit", value.setting()?);
    }
    /// Unsets the local `remain-on-exit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_remain_on_exit(&self) -> Result<()> {
        return self.unset("remain-on-exit");
    }
    /// Reads local, effective and origin values of `remain-on-exit-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn remain_on_exit_format(&self) -> Result<OptionValue<String>> {
        return self.text("remain-on-exit-format");
    }
    /// Sets `remain-on-exit-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_remain_on_exit_format(&self, value: &str) -> Result<()> {
        return self.set("remain-on-exit-format", value);
    }
    /// Unsets the local `remain-on-exit-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_remain_on_exit_format(&self) -> Result<()> {
        return self.unset("remain-on-exit-format");
    }
    /// Reads local, effective and origin values of `scroll-on-clear`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn scroll_on_clear(&self) -> Result<OptionValue<bool>> {
        return self.text("scroll-on-clear")?.try_map(parse_bool);
    }
    /// Sets `scroll-on-clear`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_scroll_on_clear(&self, value: bool) -> Result<()> {
        return self.set("scroll-on-clear", if value { "on" } else { "off" });
    }
    /// Unsets the local `scroll-on-clear` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_scroll_on_clear(&self) -> Result<()> {
        return self.unset("scroll-on-clear");
    }
    /// Reads local, effective and origin values of `synchronize-panes`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn synchronize_panes(&self) -> Result<OptionValue<bool>> {
        return self.text("synchronize-panes")?.try_map(parse_bool);
    }
    /// Sets `synchronize-panes`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_synchronize_panes(&self, value: bool) -> Result<()> {
        return self.set("synchronize-panes", if value { "on" } else { "off" });
    }
    /// Unsets the local `synchronize-panes` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_synchronize_panes(&self) -> Result<()> {
        return self.unset("synchronize-panes");
    }
    /// Reads local, effective and origin values of `window-active-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_active_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-active-style");
    }
    /// Sets `window-active-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_active_style(&self, value: &str) -> Result<()> {
        return self.set("window-active-style", value);
    }
    /// Unsets the local `window-active-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_active_style(&self) -> Result<()> {
        return self.unset("window-active-style");
    }
    /// Reads local, effective and origin values of `window-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-style");
    }
    /// Sets `window-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_style(&self, value: &str) -> Result<()> {
        return self.set("window-style", value);
    }
    /// Unsets the local `window-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_style(&self) -> Result<()> {
        return self.unset("window-style");
    }
}
impl ServerOptions {
    /// Reads local, effective and origin values of `backspace`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn backspace(&self) -> Result<OptionValue<Key>> {
        return self.text("backspace")?.try_map(parse_key);
    }
    /// Sets `backspace`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_backspace(&self, value: &Key) -> Result<()> {
        return self.set("backspace", value.as_str());
    }
    /// Unsets the local `backspace` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_backspace(&self) -> Result<()> {
        return self.unset("backspace");
    }
    /// Reads local, effective and origin values of `buffer-limit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn buffer_limit(&self) -> Result<OptionValue<i64>> {
        return self.text("buffer-limit")?.try_map(|value| {
            return parse_integer(value, 1, 2_147_483_647);
        });
    }
    /// Sets `buffer-limit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_buffer_limit(&self, value: i64) -> Result<()> {
        validate_integer(value, 1, 2_147_483_647)?;
        return self.set("buffer-limit", value.to_string());
    }
    /// Unsets the local `buffer-limit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_buffer_limit(&self) -> Result<()> {
        return self.unset("buffer-limit");
    }
    /// Reads local, effective and origin values of `set-clipboard`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn clipboard(&self) -> Result<OptionValue<Clipboard>> {
        return self.text("set-clipboard")?.try_map(|value| {
            return Ok(Clipboard::from_wire(value));
        });
    }
    /// Sets `set-clipboard`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_clipboard(&self, value: &Clipboard) -> Result<()> {
        return self.set("set-clipboard", value.setting()?);
    }
    /// Unsets the local `set-clipboard` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_clipboard(&self) -> Result<()> {
        return self.unset("set-clipboard");
    }
    /// Reads local, effective and origin values of `copy-command`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_command(&self) -> Result<OptionValue<String>> {
        return self.text("copy-command");
    }
    /// Sets `copy-command`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_command(&self, value: &str) -> Result<()> {
        return self.set("copy-command", value);
    }
    /// Unsets the local `copy-command` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_command(&self) -> Result<()> {
        return self.unset("copy-command");
    }
    /// Reads local, effective and origin values of `default-client-command`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn default_client_command(&self) -> Result<OptionValue<String>> {
        return self.text("default-client-command");
    }
    /// Sets `default-client-command`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_default_client_command(&self, value: &str) -> Result<()> {
        return self.set("default-client-command", value);
    }
    /// Unsets the local `default-client-command` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_default_client_command(&self) -> Result<()> {
        return self.unset("default-client-command");
    }
    /// Reads local, effective and origin values of `default-terminal`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn default_terminal(&self) -> Result<OptionValue<String>> {
        return self.text("default-terminal");
    }
    /// Sets `default-terminal`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_default_terminal(&self, value: &str) -> Result<()> {
        return self.set("default-terminal", value);
    }
    /// Unsets the local `default-terminal` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_default_terminal(&self) -> Result<()> {
        return self.unset("default-terminal");
    }
    /// Reads local, effective and origin values of `editor`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn editor(&self) -> Result<OptionValue<String>> {
        return self.text("editor");
    }
    /// Sets `editor`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_editor(&self, value: &str) -> Result<()> {
        return self.set("editor", value);
    }
    /// Unsets the local `editor` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_editor(&self) -> Result<()> {
        return self.unset("editor");
    }
    /// Reads local, effective and origin values of `escape-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn escape_time(&self) -> Result<OptionValue<i64>> {
        return self.text("escape-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `escape-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_escape_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("escape-time", value.to_string());
    }
    /// Unsets the local `escape-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_escape_time(&self) -> Result<()> {
        return self.unset("escape-time");
    }
    /// Reads local, effective and origin values of `exit-empty`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn exit_empty(&self) -> Result<OptionValue<bool>> {
        return self.text("exit-empty")?.try_map(parse_bool);
    }
    /// Sets `exit-empty`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_exit_empty(&self, value: bool) -> Result<()> {
        return self.set("exit-empty", if value { "on" } else { "off" });
    }
    /// Unsets the local `exit-empty` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_exit_empty(&self) -> Result<()> {
        return self.unset("exit-empty");
    }
    /// Reads local, effective and origin values of `exit-unattached`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn exit_unattached(&self) -> Result<OptionValue<bool>> {
        return self.text("exit-unattached")?.try_map(parse_bool);
    }
    /// Sets `exit-unattached`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_exit_unattached(&self, value: bool) -> Result<()> {
        return self.set("exit-unattached", if value { "on" } else { "off" });
    }
    /// Unsets the local `exit-unattached` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_exit_unattached(&self) -> Result<()> {
        return self.unset("exit-unattached");
    }
    /// Reads local, effective and origin values of `extended-keys`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn extended_keys(&self) -> Result<OptionValue<ExtendedKeys>> {
        return self.text("extended-keys")?.try_map(|value| {
            return Ok(ExtendedKeys::from_wire(value));
        });
    }
    /// Sets `extended-keys`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_extended_keys(&self, value: &ExtendedKeys) -> Result<()> {
        return self.set("extended-keys", value.setting()?);
    }
    /// Unsets the local `extended-keys` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_extended_keys(&self) -> Result<()> {
        return self.unset("extended-keys");
    }
    /// Reads local, effective and origin values of `extended-keys-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn extended_keys_format(&self) -> Result<OptionValue<ExtendedKeysFormat>> {
        return self.text("extended-keys-format")?.try_map(|value| {
            return Ok(ExtendedKeysFormat::from_wire(value));
        });
    }
    /// Sets `extended-keys-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_extended_keys_format(&self, value: &ExtendedKeysFormat) -> Result<()> {
        return self.set("extended-keys-format", value.setting()?);
    }
    /// Unsets the local `extended-keys-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_extended_keys_format(&self) -> Result<()> {
        return self.unset("extended-keys-format");
    }
    /// Reads local, effective and origin values of `focus-events`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn focus_events(&self) -> Result<OptionValue<bool>> {
        return self.text("focus-events")?.try_map(parse_bool);
    }
    /// Sets `focus-events`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_focus_events(&self, value: bool) -> Result<()> {
        return self.set("focus-events", if value { "on" } else { "off" });
    }
    /// Unsets the local `focus-events` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_focus_events(&self) -> Result<()> {
        return self.unset("focus-events");
    }
    /// Reads local, effective and origin values of `history-file`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn history_file(&self) -> Result<OptionValue<String>> {
        return self.text("history-file");
    }
    /// Sets `history-file`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_history_file(&self, value: &str) -> Result<()> {
        return self.set("history-file", value);
    }
    /// Unsets the local `history-file` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_history_file(&self) -> Result<()> {
        return self.unset("history-file");
    }
    /// Reads local, effective and origin values of `input-buffer-size`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn input_buffer_size(&self) -> Result<OptionValue<i64>> {
        return self.text("input-buffer-size")?.try_map(|value| {
            return parse_integer(value, 1_048_576, 4_294_967_295);
        });
    }
    /// Sets `input-buffer-size`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_input_buffer_size(&self, value: i64) -> Result<()> {
        validate_integer(value, 1_048_576, 4_294_967_295)?;
        return self.set("input-buffer-size", value.to_string());
    }
    /// Unsets the local `input-buffer-size` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_input_buffer_size(&self) -> Result<()> {
        return self.unset("input-buffer-size");
    }
    /// Reads local, effective and origin values of `message-limit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn message_limit(&self) -> Result<OptionValue<i64>> {
        return self.text("message-limit")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `message-limit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_message_limit(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("message-limit", value.to_string());
    }
    /// Unsets the local `message-limit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_message_limit(&self) -> Result<()> {
        return self.unset("message-limit");
    }
    /// Reads local, effective and origin values of `prefix-timeout`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prefix_timeout(&self) -> Result<OptionValue<i64>> {
        return self.text("prefix-timeout")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `prefix-timeout`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prefix_timeout(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("prefix-timeout", value.to_string());
    }
    /// Unsets the local `prefix-timeout` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prefix_timeout(&self) -> Result<()> {
        return self.unset("prefix-timeout");
    }
    /// Reads local, effective and origin values of `prompt-history-limit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prompt_history_limit(&self) -> Result<OptionValue<i64>> {
        return self.text("prompt-history-limit")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `prompt-history-limit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prompt_history_limit(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("prompt-history-limit", value.to_string());
    }
    /// Unsets the local `prompt-history-limit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prompt_history_limit(&self) -> Result<()> {
        return self.unset("prompt-history-limit");
    }
    /// Reads local, effective and origin values of `variation-selector-always-wide`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn variation_selector_always_wide(&self) -> Result<OptionValue<bool>> {
        return self
            .text("variation-selector-always-wide")?
            .try_map(parse_bool);
    }
    /// Sets `variation-selector-always-wide`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_variation_selector_always_wide(&self, value: bool) -> Result<()> {
        return self.set(
            "variation-selector-always-wide",
            if value { "on" } else { "off" },
        );
    }
    /// Unsets the local `variation-selector-always-wide` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_variation_selector_always_wide(&self) -> Result<()> {
        return self.unset("variation-selector-always-wide");
    }
}
impl SessionOptions {
    /// Reads local, effective and origin values of `activity-action`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn activity_action(&self) -> Result<OptionValue<BellAction>> {
        return self.text("activity-action")?.try_map(|value| {
            return Ok(BellAction::from_wire(value));
        });
    }
    /// Sets `activity-action`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_activity_action(&self, value: &BellAction) -> Result<()> {
        return self.set("activity-action", value.setting()?);
    }
    /// Unsets the local `activity-action` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_activity_action(&self) -> Result<()> {
        return self.unset("activity-action");
    }
    /// Reads local, effective and origin values of `assume-paste-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn assume_paste_time(&self) -> Result<OptionValue<i64>> {
        return self.text("assume-paste-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `assume-paste-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_assume_paste_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("assume-paste-time", value.to_string());
    }
    /// Unsets the local `assume-paste-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_assume_paste_time(&self) -> Result<()> {
        return self.unset("assume-paste-time");
    }
    /// Reads local, effective and origin values of `base-index`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn base_index(&self) -> Result<OptionValue<i64>> {
        return self.text("base-index")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `base-index`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_base_index(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("base-index", value.to_string());
    }
    /// Unsets the local `base-index` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_base_index(&self) -> Result<()> {
        return self.unset("base-index");
    }
    /// Reads local, effective and origin values of `bell-action`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn bell_action(&self) -> Result<OptionValue<BellAction>> {
        return self.text("bell-action")?.try_map(|value| {
            return Ok(BellAction::from_wire(value));
        });
    }
    /// Sets `bell-action`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_bell_action(&self, value: &BellAction) -> Result<()> {
        return self.set("bell-action", value.setting()?);
    }
    /// Unsets the local `bell-action` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_bell_action(&self) -> Result<()> {
        return self.unset("bell-action");
    }
    /// Reads local, effective and origin values of `default-command`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn default_command(&self) -> Result<OptionValue<String>> {
        return self.text("default-command");
    }
    /// Sets `default-command`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_default_command(&self, value: &str) -> Result<()> {
        return self.set("default-command", value);
    }
    /// Unsets the local `default-command` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_default_command(&self) -> Result<()> {
        return self.unset("default-command");
    }
    /// Reads local, effective and origin values of `default-shell`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn default_shell(&self) -> Result<OptionValue<String>> {
        return self.text("default-shell");
    }
    /// Sets `default-shell`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_default_shell(&self, value: &str) -> Result<()> {
        return self.set("default-shell", value);
    }
    /// Unsets the local `default-shell` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_default_shell(&self) -> Result<()> {
        return self.unset("default-shell");
    }
    /// Reads local, effective and origin values of `default-size`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn default_size(&self) -> Result<OptionValue<String>> {
        return self.text("default-size");
    }
    /// Sets `default-size`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_default_size(&self, value: &str) -> Result<()> {
        return self.set("default-size", value);
    }
    /// Unsets the local `default-size` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_default_size(&self) -> Result<()> {
        return self.unset("default-size");
    }
    /// Reads local, effective and origin values of `destroy-unattached`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn destroy_unattached(&self) -> Result<OptionValue<DestroyUnattached>> {
        return self.text("destroy-unattached")?.try_map(|value| {
            return Ok(DestroyUnattached::from_wire(value));
        });
    }
    /// Sets `destroy-unattached`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_destroy_unattached(&self, value: &DestroyUnattached) -> Result<()> {
        return self.set("destroy-unattached", value.setting()?);
    }
    /// Unsets the local `destroy-unattached` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_destroy_unattached(&self) -> Result<()> {
        return self.unset("destroy-unattached");
    }
    /// Reads local, effective and origin values of `detach-on-destroy`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn detach_on_destroy(&self) -> Result<OptionValue<DetachOnDestroy>> {
        return self.text("detach-on-destroy")?.try_map(|value| {
            return Ok(DetachOnDestroy::from_wire(value));
        });
    }
    /// Sets `detach-on-destroy`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_detach_on_destroy(&self, value: &DetachOnDestroy) -> Result<()> {
        return self.set("detach-on-destroy", value.setting()?);
    }
    /// Unsets the local `detach-on-destroy` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_detach_on_destroy(&self) -> Result<()> {
        return self.unset("detach-on-destroy");
    }
    /// Reads local, effective and origin values of `display-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn display_time(&self) -> Result<OptionValue<i64>> {
        return self.text("display-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `display-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_display_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("display-time", value.to_string());
    }
    /// Unsets the local `display-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_display_time(&self) -> Result<()> {
        return self.unset("display-time");
    }
    /// Reads local, effective and origin values of `history-limit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn history_limit(&self) -> Result<OptionValue<i64>> {
        return self.text("history-limit")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `history-limit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_history_limit(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("history-limit", value.to_string());
    }
    /// Unsets the local `history-limit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_history_limit(&self) -> Result<()> {
        return self.unset("history-limit");
    }
    /// Reads local, effective and origin values of `initial-repeat-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn initial_repeat_time(&self) -> Result<OptionValue<i64>> {
        return self.text("initial-repeat-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_000_000);
        });
    }
    /// Sets `initial-repeat-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_initial_repeat_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_000_000)?;
        return self.set("initial-repeat-time", value.to_string());
    }
    /// Unsets the local `initial-repeat-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_initial_repeat_time(&self) -> Result<()> {
        return self.unset("initial-repeat-time");
    }
    /// Reads local, effective and origin values of `key-table`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn key_table(&self) -> Result<OptionValue<String>> {
        return self.text("key-table");
    }
    /// Sets `key-table`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_key_table(&self, value: &str) -> Result<()> {
        return self.set("key-table", value);
    }
    /// Unsets the local `key-table` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_key_table(&self) -> Result<()> {
        return self.unset("key-table");
    }
    /// Reads local, effective and origin values of `lock-after-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn lock_after_time(&self) -> Result<OptionValue<i64>> {
        return self.text("lock-after-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `lock-after-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_lock_after_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("lock-after-time", value.to_string());
    }
    /// Unsets the local `lock-after-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_lock_after_time(&self) -> Result<()> {
        return self.unset("lock-after-time");
    }
    /// Reads local, effective and origin values of `lock-command`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn lock_command(&self) -> Result<OptionValue<String>> {
        return self.text("lock-command");
    }
    /// Sets `lock-command`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_lock_command(&self, value: &str) -> Result<()> {
        return self.set("lock-command", value);
    }
    /// Unsets the local `lock-command` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_lock_command(&self) -> Result<()> {
        return self.unset("lock-command");
    }
    /// Reads local, effective and origin values of `message-command-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn message_command_style(&self) -> Result<OptionValue<String>> {
        return self.text("message-command-style");
    }
    /// Sets `message-command-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_message_command_style(&self, value: &str) -> Result<()> {
        return self.set("message-command-style", value);
    }
    /// Unsets the local `message-command-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_message_command_style(&self) -> Result<()> {
        return self.unset("message-command-style");
    }
    /// Reads local, effective and origin values of `message-line`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn message_line(&self) -> Result<OptionValue<MessageLine>> {
        return self.text("message-line")?.try_map(|value| {
            return Ok(MessageLine::from_wire(value));
        });
    }
    /// Sets `message-line`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_message_line(&self, value: &MessageLine) -> Result<()> {
        return self.set("message-line", value.setting()?);
    }
    /// Unsets the local `message-line` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_message_line(&self) -> Result<()> {
        return self.unset("message-line");
    }
    /// Reads local, effective and origin values of `message-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn message_style(&self) -> Result<OptionValue<String>> {
        return self.text("message-style");
    }
    /// Sets `message-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_message_style(&self, value: &str) -> Result<()> {
        return self.set("message-style", value);
    }
    /// Unsets the local `message-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_message_style(&self) -> Result<()> {
        return self.unset("message-style");
    }
    /// Reads local, effective and origin values of `mouse`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn mouse(&self) -> Result<OptionValue<bool>> {
        return self.text("mouse")?.try_map(parse_bool);
    }
    /// Sets `mouse`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_mouse(&self, value: bool) -> Result<()> {
        return self.set("mouse", if value { "on" } else { "off" });
    }
    /// Unsets the local `mouse` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_mouse(&self) -> Result<()> {
        return self.unset("mouse");
    }
    /// Reads local, effective and origin values of `prefix`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prefix(&self) -> Result<OptionValue<Key>> {
        return self.text("prefix")?.try_map(parse_key);
    }
    /// Sets `prefix`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prefix(&self, value: &Key) -> Result<()> {
        return self.set("prefix", value.as_str());
    }
    /// Unsets the local `prefix` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prefix(&self) -> Result<()> {
        return self.unset("prefix");
    }
    /// Reads local, effective and origin values of `prefix2`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prefix2(&self) -> Result<OptionValue<Key>> {
        return self.text("prefix2")?.try_map(parse_key);
    }
    /// Sets `prefix2`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prefix2(&self, value: &Key) -> Result<()> {
        return self.set("prefix2", value.as_str());
    }
    /// Unsets the local `prefix2` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prefix2(&self) -> Result<()> {
        return self.unset("prefix2");
    }
    /// Reads local, effective and origin values of `prompt-cursor-colour`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prompt_cursor_colour(&self) -> Result<OptionValue<String>> {
        return self.text("prompt-cursor-colour");
    }
    /// Sets `prompt-cursor-colour`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prompt_cursor_colour(&self, value: &str) -> Result<()> {
        return self.set("prompt-cursor-colour", value);
    }
    /// Unsets the local `prompt-cursor-colour` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prompt_cursor_colour(&self) -> Result<()> {
        return self.unset("prompt-cursor-colour");
    }
    /// Reads local, effective and origin values of `prompt-cursor-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn prompt_cursor_style(&self) -> Result<OptionValue<CursorStyle>> {
        return self.text("prompt-cursor-style")?.try_map(|value| {
            return Ok(CursorStyle::from_wire(value));
        });
    }
    /// Sets `prompt-cursor-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_prompt_cursor_style(&self, value: &CursorStyle) -> Result<()> {
        return self.set("prompt-cursor-style", value.setting()?);
    }
    /// Unsets the local `prompt-cursor-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_prompt_cursor_style(&self) -> Result<()> {
        return self.unset("prompt-cursor-style");
    }
    /// Reads local, effective and origin values of `renumber-windows`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn renumber_windows(&self) -> Result<OptionValue<bool>> {
        return self.text("renumber-windows")?.try_map(parse_bool);
    }
    /// Sets `renumber-windows`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_renumber_windows(&self, value: bool) -> Result<()> {
        return self.set("renumber-windows", if value { "on" } else { "off" });
    }
    /// Unsets the local `renumber-windows` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_renumber_windows(&self) -> Result<()> {
        return self.unset("renumber-windows");
    }
    /// Reads local, effective and origin values of `repeat-time`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn repeat_time(&self) -> Result<OptionValue<i64>> {
        return self.text("repeat-time")?.try_map(|value| {
            return parse_integer(value, 0, 2_000_000);
        });
    }
    /// Sets `repeat-time`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_repeat_time(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_000_000)?;
        return self.set("repeat-time", value.to_string());
    }
    /// Unsets the local `repeat-time` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_repeat_time(&self) -> Result<()> {
        return self.unset("repeat-time");
    }
    /// Reads local, effective and origin values of `silence-action`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn silence_action(&self) -> Result<OptionValue<BellAction>> {
        return self.text("silence-action")?.try_map(|value| {
            return Ok(BellAction::from_wire(value));
        });
    }
    /// Sets `silence-action`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_silence_action(&self, value: &BellAction) -> Result<()> {
        return self.set("silence-action", value.setting()?);
    }
    /// Unsets the local `silence-action` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_silence_action(&self) -> Result<()> {
        return self.unset("silence-action");
    }
    /// Reads local, effective and origin values of `status`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status(&self) -> Result<OptionValue<Status>> {
        return self.text("status")?.try_map(|value| {
            return Ok(Status::from_wire(value));
        });
    }
    /// Sets `status`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status(&self, value: &Status) -> Result<()> {
        return self.set("status", value.setting()?);
    }
    /// Unsets the local `status` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status(&self) -> Result<()> {
        return self.unset("status");
    }
    /// Reads local, effective and origin values of `status-bg`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_bg(&self) -> Result<OptionValue<String>> {
        return self.text("status-bg");
    }
    /// Sets `status-bg`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_bg(&self, value: &str) -> Result<()> {
        return self.set("status-bg", value);
    }
    /// Unsets the local `status-bg` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_bg(&self) -> Result<()> {
        return self.unset("status-bg");
    }
    /// Reads local, effective and origin values of `status-fg`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_fg(&self) -> Result<OptionValue<String>> {
        return self.text("status-fg");
    }
    /// Sets `status-fg`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_fg(&self, value: &str) -> Result<()> {
        return self.set("status-fg", value);
    }
    /// Unsets the local `status-fg` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_fg(&self) -> Result<()> {
        return self.unset("status-fg");
    }
    /// Reads local, effective and origin values of `status-interval`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_interval(&self) -> Result<OptionValue<i64>> {
        return self.text("status-interval")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `status-interval`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_interval(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("status-interval", value.to_string());
    }
    /// Unsets the local `status-interval` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_interval(&self) -> Result<()> {
        return self.unset("status-interval");
    }
    /// Reads local, effective and origin values of `status-justify`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_justify(&self) -> Result<OptionValue<StatusJustify>> {
        return self.text("status-justify")?.try_map(|value| {
            return Ok(StatusJustify::from_wire(value));
        });
    }
    /// Sets `status-justify`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_justify(&self, value: &StatusJustify) -> Result<()> {
        return self.set("status-justify", value.setting()?);
    }
    /// Unsets the local `status-justify` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_justify(&self) -> Result<()> {
        return self.unset("status-justify");
    }
    /// Reads local, effective and origin values of `status-keys`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_keys(&self) -> Result<OptionValue<StatusKeys>> {
        return self.text("status-keys")?.try_map(|value| {
            return Ok(StatusKeys::from_wire(value));
        });
    }
    /// Sets `status-keys`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_keys(&self, value: &StatusKeys) -> Result<()> {
        return self.set("status-keys", value.setting()?);
    }
    /// Unsets the local `status-keys` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_keys(&self) -> Result<()> {
        return self.unset("status-keys");
    }
    /// Reads local, effective and origin values of `status-left`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_left(&self) -> Result<OptionValue<String>> {
        return self.text("status-left");
    }
    /// Sets `status-left`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_left(&self, value: &str) -> Result<()> {
        return self.set("status-left", value);
    }
    /// Unsets the local `status-left` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_left(&self) -> Result<()> {
        return self.unset("status-left");
    }
    /// Reads local, effective and origin values of `status-left-length`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_left_length(&self) -> Result<OptionValue<i64>> {
        return self.text("status-left-length")?.try_map(|value| {
            return parse_integer(value, 0, 32_767);
        });
    }
    /// Sets `status-left-length`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_left_length(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 32_767)?;
        return self.set("status-left-length", value.to_string());
    }
    /// Unsets the local `status-left-length` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_left_length(&self) -> Result<()> {
        return self.unset("status-left-length");
    }
    /// Reads local, effective and origin values of `status-left-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_left_style(&self) -> Result<OptionValue<String>> {
        return self.text("status-left-style");
    }
    /// Sets `status-left-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_left_style(&self, value: &str) -> Result<()> {
        return self.set("status-left-style", value);
    }
    /// Unsets the local `status-left-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_left_style(&self) -> Result<()> {
        return self.unset("status-left-style");
    }
    /// Reads local, effective and origin values of `status-position`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_position(&self) -> Result<OptionValue<StatusPosition>> {
        return self.text("status-position")?.try_map(|value| {
            return Ok(StatusPosition::from_wire(value));
        });
    }
    /// Sets `status-position`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_position(&self, value: &StatusPosition) -> Result<()> {
        return self.set("status-position", value.setting()?);
    }
    /// Unsets the local `status-position` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_position(&self) -> Result<()> {
        return self.unset("status-position");
    }
    /// Reads local, effective and origin values of `status-right`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_right(&self) -> Result<OptionValue<String>> {
        return self.text("status-right");
    }
    /// Sets `status-right`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_right(&self, value: &str) -> Result<()> {
        return self.set("status-right", value);
    }
    /// Unsets the local `status-right` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_right(&self) -> Result<()> {
        return self.unset("status-right");
    }
    /// Reads local, effective and origin values of `status-right-length`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_right_length(&self) -> Result<OptionValue<i64>> {
        return self.text("status-right-length")?.try_map(|value| {
            return parse_integer(value, 0, 32_767);
        });
    }
    /// Sets `status-right-length`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_right_length(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 32_767)?;
        return self.set("status-right-length", value.to_string());
    }
    /// Unsets the local `status-right-length` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_right_length(&self) -> Result<()> {
        return self.unset("status-right-length");
    }
    /// Reads local, effective and origin values of `status-right-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_right_style(&self) -> Result<OptionValue<String>> {
        return self.text("status-right-style");
    }
    /// Sets `status-right-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_right_style(&self, value: &str) -> Result<()> {
        return self.set("status-right-style", value);
    }
    /// Unsets the local `status-right-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_right_style(&self) -> Result<()> {
        return self.unset("status-right-style");
    }
    /// Reads local, effective and origin values of `status-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn status_style(&self) -> Result<OptionValue<String>> {
        return self.text("status-style");
    }
    /// Sets `status-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_status_style(&self, value: &str) -> Result<()> {
        return self.set("status-style", value);
    }
    /// Unsets the local `status-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_status_style(&self) -> Result<()> {
        return self.unset("status-style");
    }
    /// Reads local, effective and origin values of `set-titles`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn titles(&self) -> Result<OptionValue<bool>> {
        return self.text("set-titles")?.try_map(parse_bool);
    }
    /// Sets `set-titles`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_titles(&self, value: bool) -> Result<()> {
        return self.set("set-titles", if value { "on" } else { "off" });
    }
    /// Unsets the local `set-titles` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_titles(&self) -> Result<()> {
        return self.unset("set-titles");
    }
    /// Reads local, effective and origin values of `set-titles-string`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn titles_string(&self) -> Result<OptionValue<String>> {
        return self.text("set-titles-string");
    }
    /// Sets `set-titles-string`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_titles_string(&self, value: &str) -> Result<()> {
        return self.set("set-titles-string", value);
    }
    /// Unsets the local `set-titles-string` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_titles_string(&self) -> Result<()> {
        return self.unset("set-titles-string");
    }
    /// Reads local, effective and origin values of `visual-activity`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn visual_activity(&self) -> Result<OptionValue<VisualBell>> {
        return self.text("visual-activity")?.try_map(|value| {
            return Ok(VisualBell::from_wire(value));
        });
    }
    /// Sets `visual-activity`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_visual_activity(&self, value: &VisualBell) -> Result<()> {
        return self.set("visual-activity", value.setting()?);
    }
    /// Unsets the local `visual-activity` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_visual_activity(&self) -> Result<()> {
        return self.unset("visual-activity");
    }
    /// Reads local, effective and origin values of `visual-bell`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn visual_bell(&self) -> Result<OptionValue<VisualBell>> {
        return self.text("visual-bell")?.try_map(|value| {
            return Ok(VisualBell::from_wire(value));
        });
    }
    /// Sets `visual-bell`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_visual_bell(&self, value: &VisualBell) -> Result<()> {
        return self.set("visual-bell", value.setting()?);
    }
    /// Unsets the local `visual-bell` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_visual_bell(&self) -> Result<()> {
        return self.unset("visual-bell");
    }
    /// Reads local, effective and origin values of `visual-silence`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn visual_silence(&self) -> Result<OptionValue<VisualBell>> {
        return self.text("visual-silence")?.try_map(|value| {
            return Ok(VisualBell::from_wire(value));
        });
    }
    /// Sets `visual-silence`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_visual_silence(&self, value: &VisualBell) -> Result<()> {
        return self.set("visual-silence", value.setting()?);
    }
    /// Unsets the local `visual-silence` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_visual_silence(&self) -> Result<()> {
        return self.unset("visual-silence");
    }
    /// Reads local, effective and origin values of `word-separators`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn word_separators(&self) -> Result<OptionValue<String>> {
        return self.text("word-separators");
    }
    /// Sets `word-separators`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_word_separators(&self, value: &str) -> Result<()> {
        return self.set("word-separators", value);
    }
    /// Unsets the local `word-separators` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_word_separators(&self) -> Result<()> {
        return self.unset("word-separators");
    }
}
impl WindowOptions {
    /// Reads local, effective and origin values of `aggressive-resize`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn aggressive_resize(&self) -> Result<OptionValue<bool>> {
        return self.text("aggressive-resize")?.try_map(parse_bool);
    }
    /// Sets `aggressive-resize`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_aggressive_resize(&self, value: bool) -> Result<()> {
        return self.set("aggressive-resize", if value { "on" } else { "off" });
    }
    /// Unsets the local `aggressive-resize` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_aggressive_resize(&self) -> Result<()> {
        return self.unset("aggressive-resize");
    }
    /// Reads local, effective and origin values of `allow-passthrough`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_passthrough(&self) -> Result<OptionValue<AllowPassthrough>> {
        return self.text("allow-passthrough")?.try_map(|value| {
            return Ok(AllowPassthrough::from_wire(value));
        });
    }
    /// Sets `allow-passthrough`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_passthrough(&self, value: &AllowPassthrough) -> Result<()> {
        return self.set("allow-passthrough", value.setting()?);
    }
    /// Unsets the local `allow-passthrough` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_passthrough(&self) -> Result<()> {
        return self.unset("allow-passthrough");
    }
    /// Reads local, effective and origin values of `allow-rename`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_rename(&self) -> Result<OptionValue<bool>> {
        return self.text("allow-rename")?.try_map(parse_bool);
    }
    /// Sets `allow-rename`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_rename(&self, value: bool) -> Result<()> {
        return self.set("allow-rename", if value { "on" } else { "off" });
    }
    /// Unsets the local `allow-rename` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_rename(&self) -> Result<()> {
        return self.unset("allow-rename");
    }
    /// Reads local, effective and origin values of `allow-set-title`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn allow_set_title(&self) -> Result<OptionValue<bool>> {
        return self.text("allow-set-title")?.try_map(parse_bool);
    }
    /// Sets `allow-set-title`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_allow_set_title(&self, value: bool) -> Result<()> {
        return self.set("allow-set-title", if value { "on" } else { "off" });
    }
    /// Unsets the local `allow-set-title` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_allow_set_title(&self) -> Result<()> {
        return self.unset("allow-set-title");
    }
    /// Reads local, effective and origin values of `alternate-screen`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn alternate_screen(&self) -> Result<OptionValue<bool>> {
        return self.text("alternate-screen")?.try_map(parse_bool);
    }
    /// Sets `alternate-screen`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_alternate_screen(&self, value: bool) -> Result<()> {
        return self.set("alternate-screen", if value { "on" } else { "off" });
    }
    /// Unsets the local `alternate-screen` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_alternate_screen(&self) -> Result<()> {
        return self.unset("alternate-screen");
    }
    /// Reads local, effective and origin values of `automatic-rename`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn automatic_rename(&self) -> Result<OptionValue<bool>> {
        return self.text("automatic-rename")?.try_map(parse_bool);
    }
    /// Sets `automatic-rename`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_automatic_rename(&self, value: bool) -> Result<()> {
        return self.set("automatic-rename", if value { "on" } else { "off" });
    }
    /// Unsets the local `automatic-rename` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_automatic_rename(&self) -> Result<()> {
        return self.unset("automatic-rename");
    }
    /// Reads local, effective and origin values of `automatic-rename-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn automatic_rename_format(&self) -> Result<OptionValue<String>> {
        return self.text("automatic-rename-format");
    }
    /// Sets `automatic-rename-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_automatic_rename_format(&self, value: &str) -> Result<()> {
        return self.set("automatic-rename-format", value);
    }
    /// Unsets the local `automatic-rename-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_automatic_rename_format(&self) -> Result<()> {
        return self.unset("automatic-rename-format");
    }
    /// Reads local, effective and origin values of `clock-mode-colour`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn clock_mode_colour(&self) -> Result<OptionValue<String>> {
        return self.text("clock-mode-colour");
    }
    /// Sets `clock-mode-colour`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_clock_mode_colour(&self, value: &str) -> Result<()> {
        return self.set("clock-mode-colour", value);
    }
    /// Unsets the local `clock-mode-colour` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_clock_mode_colour(&self) -> Result<()> {
        return self.unset("clock-mode-colour");
    }
    /// Reads local, effective and origin values of `clock-mode-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn clock_mode_style(&self) -> Result<OptionValue<ClockModeStyle>> {
        return self.text("clock-mode-style")?.try_map(|value| {
            return Ok(ClockModeStyle::from_wire(value));
        });
    }
    /// Sets `clock-mode-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_clock_mode_style(&self, value: &ClockModeStyle) -> Result<()> {
        return self.set("clock-mode-style", value.setting()?);
    }
    /// Unsets the local `clock-mode-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_clock_mode_style(&self) -> Result<()> {
        return self.unset("clock-mode-style");
    }
    /// Reads local, effective and origin values of `copy-mode-current-match-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_current_match_style(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-current-match-style");
    }
    /// Sets `copy-mode-current-match-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_current_match_style(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-current-match-style", value);
    }
    /// Unsets the local `copy-mode-current-match-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_current_match_style(&self) -> Result<()> {
        return self.unset("copy-mode-current-match-style");
    }
    /// Reads local, effective and origin values of `copy-mode-mark-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_mark_style(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-mark-style");
    }
    /// Sets `copy-mode-mark-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_mark_style(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-mark-style", value);
    }
    /// Unsets the local `copy-mode-mark-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_mark_style(&self) -> Result<()> {
        return self.unset("copy-mode-mark-style");
    }
    /// Reads local, effective and origin values of `copy-mode-match-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_match_style(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-match-style");
    }
    /// Sets `copy-mode-match-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_match_style(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-match-style", value);
    }
    /// Unsets the local `copy-mode-match-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_match_style(&self) -> Result<()> {
        return self.unset("copy-mode-match-style");
    }
    /// Reads local, effective and origin values of `copy-mode-position-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_position_format(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-position-format");
    }
    /// Sets `copy-mode-position-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_position_format(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-position-format", value);
    }
    /// Unsets the local `copy-mode-position-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_position_format(&self) -> Result<()> {
        return self.unset("copy-mode-position-format");
    }
    /// Reads local, effective and origin values of `copy-mode-position-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_position_style(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-position-style");
    }
    /// Sets `copy-mode-position-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_position_style(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-position-style", value);
    }
    /// Unsets the local `copy-mode-position-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_position_style(&self) -> Result<()> {
        return self.unset("copy-mode-position-style");
    }
    /// Reads local, effective and origin values of `copy-mode-selection-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn copy_mode_selection_style(&self) -> Result<OptionValue<String>> {
        return self.text("copy-mode-selection-style");
    }
    /// Sets `copy-mode-selection-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_copy_mode_selection_style(&self, value: &str) -> Result<()> {
        return self.set("copy-mode-selection-style", value);
    }
    /// Unsets the local `copy-mode-selection-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_copy_mode_selection_style(&self) -> Result<()> {
        return self.unset("copy-mode-selection-style");
    }
    /// Reads local, effective and origin values of `cursor-colour`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn cursor_colour(&self) -> Result<OptionValue<String>> {
        return self.text("cursor-colour");
    }
    /// Sets `cursor-colour`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_cursor_colour(&self, value: &str) -> Result<()> {
        return self.set("cursor-colour", value);
    }
    /// Unsets the local `cursor-colour` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_cursor_colour(&self) -> Result<()> {
        return self.unset("cursor-colour");
    }
    /// Reads local, effective and origin values of `cursor-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn cursor_style(&self) -> Result<OptionValue<CursorStyle>> {
        return self.text("cursor-style")?.try_map(|value| {
            return Ok(CursorStyle::from_wire(value));
        });
    }
    /// Sets `cursor-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_cursor_style(&self, value: &CursorStyle) -> Result<()> {
        return self.set("cursor-style", value.setting()?);
    }
    /// Unsets the local `cursor-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_cursor_style(&self) -> Result<()> {
        return self.unset("cursor-style");
    }
    /// Reads local, effective and origin values of `fill-character`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn fill_character(&self) -> Result<OptionValue<String>> {
        return self.text("fill-character");
    }
    /// Sets `fill-character`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_fill_character(&self, value: &str) -> Result<()> {
        return self.set("fill-character", value);
    }
    /// Unsets the local `fill-character` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_fill_character(&self) -> Result<()> {
        return self.unset("fill-character");
    }
    /// Reads local, effective and origin values of `main-pane-height`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn main_pane_height(&self) -> Result<OptionValue<String>> {
        return self.text("main-pane-height");
    }
    /// Sets `main-pane-height`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_main_pane_height(&self, value: &str) -> Result<()> {
        return self.set("main-pane-height", value);
    }
    /// Unsets the local `main-pane-height` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_main_pane_height(&self) -> Result<()> {
        return self.unset("main-pane-height");
    }
    /// Reads local, effective and origin values of `main-pane-width`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn main_pane_width(&self) -> Result<OptionValue<String>> {
        return self.text("main-pane-width");
    }
    /// Sets `main-pane-width`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_main_pane_width(&self, value: &str) -> Result<()> {
        return self.set("main-pane-width", value);
    }
    /// Unsets the local `main-pane-width` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_main_pane_width(&self) -> Result<()> {
        return self.unset("main-pane-width");
    }
    /// Reads local, effective and origin values of `menu-border-lines`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn menu_border_lines(&self) -> Result<OptionValue<MenuBorderLines>> {
        return self.text("menu-border-lines")?.try_map(|value| {
            return Ok(MenuBorderLines::from_wire(value));
        });
    }
    /// Sets `menu-border-lines`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_menu_border_lines(&self, value: &MenuBorderLines) -> Result<()> {
        return self.set("menu-border-lines", value.setting()?);
    }
    /// Unsets the local `menu-border-lines` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_menu_border_lines(&self) -> Result<()> {
        return self.unset("menu-border-lines");
    }
    /// Reads local, effective and origin values of `menu-border-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn menu_border_style(&self) -> Result<OptionValue<String>> {
        return self.text("menu-border-style");
    }
    /// Sets `menu-border-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_menu_border_style(&self, value: &str) -> Result<()> {
        return self.set("menu-border-style", value);
    }
    /// Unsets the local `menu-border-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_menu_border_style(&self) -> Result<()> {
        return self.unset("menu-border-style");
    }
    /// Reads local, effective and origin values of `menu-selected-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn menu_selected_style(&self) -> Result<OptionValue<String>> {
        return self.text("menu-selected-style");
    }
    /// Sets `menu-selected-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_menu_selected_style(&self, value: &str) -> Result<()> {
        return self.set("menu-selected-style", value);
    }
    /// Unsets the local `menu-selected-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_menu_selected_style(&self) -> Result<()> {
        return self.unset("menu-selected-style");
    }
    /// Reads local, effective and origin values of `menu-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn menu_style(&self) -> Result<OptionValue<String>> {
        return self.text("menu-style");
    }
    /// Sets `menu-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_menu_style(&self, value: &str) -> Result<()> {
        return self.set("menu-style", value);
    }
    /// Unsets the local `menu-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_menu_style(&self) -> Result<()> {
        return self.unset("menu-style");
    }
    /// Reads local, effective and origin values of `mode-keys`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn mode_keys(&self) -> Result<OptionValue<ModeKeys>> {
        return self.text("mode-keys")?.try_map(|value| {
            return Ok(ModeKeys::from_wire(value));
        });
    }
    /// Sets `mode-keys`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_mode_keys(&self, value: &ModeKeys) -> Result<()> {
        return self.set("mode-keys", value.setting()?);
    }
    /// Unsets the local `mode-keys` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_mode_keys(&self) -> Result<()> {
        return self.unset("mode-keys");
    }
    /// Reads local, effective and origin values of `mode-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn mode_style(&self) -> Result<OptionValue<String>> {
        return self.text("mode-style");
    }
    /// Sets `mode-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_mode_style(&self, value: &str) -> Result<()> {
        return self.set("mode-style", value);
    }
    /// Unsets the local `mode-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_mode_style(&self) -> Result<()> {
        return self.unset("mode-style");
    }
    /// Reads local, effective and origin values of `monitor-activity`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn monitor_activity(&self) -> Result<OptionValue<bool>> {
        return self.text("monitor-activity")?.try_map(parse_bool);
    }
    /// Sets `monitor-activity`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_monitor_activity(&self, value: bool) -> Result<()> {
        return self.set("monitor-activity", if value { "on" } else { "off" });
    }
    /// Unsets the local `monitor-activity` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_monitor_activity(&self) -> Result<()> {
        return self.unset("monitor-activity");
    }
    /// Reads local, effective and origin values of `monitor-bell`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn monitor_bell(&self) -> Result<OptionValue<bool>> {
        return self.text("monitor-bell")?.try_map(parse_bool);
    }
    /// Sets `monitor-bell`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_monitor_bell(&self, value: bool) -> Result<()> {
        return self.set("monitor-bell", if value { "on" } else { "off" });
    }
    /// Unsets the local `monitor-bell` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_monitor_bell(&self) -> Result<()> {
        return self.unset("monitor-bell");
    }
    /// Reads local, effective and origin values of `monitor-silence`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn monitor_silence(&self) -> Result<OptionValue<i64>> {
        return self.text("monitor-silence")?.try_map(|value| {
            return parse_integer(value, 0, 2_147_483_647);
        });
    }
    /// Sets `monitor-silence`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_monitor_silence(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 2_147_483_647)?;
        return self.set("monitor-silence", value.to_string());
    }
    /// Unsets the local `monitor-silence` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_monitor_silence(&self) -> Result<()> {
        return self.unset("monitor-silence");
    }
    /// Reads local, effective and origin values of `other-pane-height`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn other_pane_height(&self) -> Result<OptionValue<String>> {
        return self.text("other-pane-height");
    }
    /// Sets `other-pane-height`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_other_pane_height(&self, value: &str) -> Result<()> {
        return self.set("other-pane-height", value);
    }
    /// Unsets the local `other-pane-height` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_other_pane_height(&self) -> Result<()> {
        return self.unset("other-pane-height");
    }
    /// Reads local, effective and origin values of `other-pane-width`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn other_pane_width(&self) -> Result<OptionValue<String>> {
        return self.text("other-pane-width");
    }
    /// Sets `other-pane-width`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_other_pane_width(&self, value: &str) -> Result<()> {
        return self.set("other-pane-width", value);
    }
    /// Unsets the local `other-pane-width` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_other_pane_width(&self) -> Result<()> {
        return self.unset("other-pane-width");
    }
    /// Reads local, effective and origin values of `pane-active-border-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_active_border_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-active-border-style");
    }
    /// Sets `pane-active-border-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_active_border_style(&self, value: &str) -> Result<()> {
        return self.set("pane-active-border-style", value);
    }
    /// Unsets the local `pane-active-border-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_active_border_style(&self) -> Result<()> {
        return self.unset("pane-active-border-style");
    }
    /// Reads local, effective and origin values of `pane-base-index`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_base_index(&self) -> Result<OptionValue<i64>> {
        return self.text("pane-base-index")?.try_map(|value| {
            return parse_integer(value, 0, 65_535);
        });
    }
    /// Sets `pane-base-index`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_base_index(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 65_535)?;
        return self.set("pane-base-index", value.to_string());
    }
    /// Unsets the local `pane-base-index` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_base_index(&self) -> Result<()> {
        return self.unset("pane-base-index");
    }
    /// Reads local, effective and origin values of `pane-border-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_format(&self) -> Result<OptionValue<String>> {
        return self.text("pane-border-format");
    }
    /// Sets `pane-border-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_format(&self, value: &str) -> Result<()> {
        return self.set("pane-border-format", value);
    }
    /// Unsets the local `pane-border-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_format(&self) -> Result<()> {
        return self.unset("pane-border-format");
    }
    /// Reads local, effective and origin values of `pane-border-indicators`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_indicators(&self) -> Result<OptionValue<PaneBorderIndicators>> {
        return self.text("pane-border-indicators")?.try_map(|value| {
            return Ok(PaneBorderIndicators::from_wire(value));
        });
    }
    /// Sets `pane-border-indicators`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_indicators(&self, value: &PaneBorderIndicators) -> Result<()> {
        return self.set("pane-border-indicators", value.setting()?);
    }
    /// Unsets the local `pane-border-indicators` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_indicators(&self) -> Result<()> {
        return self.unset("pane-border-indicators");
    }
    /// Reads local, effective and origin values of `pane-border-lines`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_lines(&self) -> Result<OptionValue<PaneBorderLineStyle>> {
        return self.text("pane-border-lines")?.try_map(|value| {
            return Ok(PaneBorderLineStyle::from_wire(value));
        });
    }
    /// Sets `pane-border-lines`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_lines(&self, value: &PaneBorderLineStyle) -> Result<()> {
        return self.set("pane-border-lines", value.setting()?);
    }
    /// Unsets the local `pane-border-lines` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_lines(&self) -> Result<()> {
        return self.unset("pane-border-lines");
    }
    /// Reads local, effective and origin values of `pane-border-status`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_status(&self) -> Result<OptionValue<PaneStatus>> {
        return self.text("pane-border-status")?.try_map(|value| {
            return Ok(PaneStatus::from_wire(value));
        });
    }
    /// Sets `pane-border-status`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_status(&self, value: &PaneStatus) -> Result<()> {
        return self.set("pane-border-status", value.setting()?);
    }
    /// Unsets the local `pane-border-status` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_status(&self) -> Result<()> {
        return self.unset("pane-border-status");
    }
    /// Reads local, effective and origin values of `pane-border-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_border_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-border-style");
    }
    /// Sets `pane-border-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_border_style(&self, value: &str) -> Result<()> {
        return self.set("pane-border-style", value);
    }
    /// Unsets the local `pane-border-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_border_style(&self) -> Result<()> {
        return self.unset("pane-border-style");
    }
    /// Reads local, effective and origin values of `pane-scrollbars`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_scrollbars(&self) -> Result<OptionValue<PaneScrollbars>> {
        return self.text("pane-scrollbars")?.try_map(|value| {
            return Ok(PaneScrollbars::from_wire(value));
        });
    }
    /// Sets `pane-scrollbars`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_scrollbars(&self, value: &PaneScrollbars) -> Result<()> {
        return self.set("pane-scrollbars", value.setting()?);
    }
    /// Unsets the local `pane-scrollbars` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_scrollbars(&self) -> Result<()> {
        return self.unset("pane-scrollbars");
    }
    /// Reads local, effective and origin values of `pane-scrollbars-position`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_scrollbars_position(&self) -> Result<OptionValue<PaneScrollbarsPosition>> {
        return self.text("pane-scrollbars-position")?.try_map(|value| {
            return Ok(PaneScrollbarsPosition::from_wire(value));
        });
    }
    /// Sets `pane-scrollbars-position`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_scrollbars_position(&self, value: &PaneScrollbarsPosition) -> Result<()> {
        return self.set("pane-scrollbars-position", value.setting()?);
    }
    /// Unsets the local `pane-scrollbars-position` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_scrollbars_position(&self) -> Result<()> {
        return self.unset("pane-scrollbars-position");
    }
    /// Reads local, effective and origin values of `pane-scrollbars-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_scrollbars_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-scrollbars-style");
    }
    /// Sets `pane-scrollbars-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_scrollbars_style(&self, value: &str) -> Result<()> {
        return self.set("pane-scrollbars-style", value);
    }
    /// Unsets the local `pane-scrollbars-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_scrollbars_style(&self) -> Result<()> {
        return self.unset("pane-scrollbars-style");
    }
    /// Reads local, effective and origin values of `pane-status-current-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_status_current_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-status-current-style");
    }
    /// Sets `pane-status-current-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_status_current_style(&self, value: &str) -> Result<()> {
        return self.set("pane-status-current-style", value);
    }
    /// Unsets the local `pane-status-current-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_status_current_style(&self) -> Result<()> {
        return self.unset("pane-status-current-style");
    }
    /// Reads local, effective and origin values of `pane-status-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn pane_status_style(&self) -> Result<OptionValue<String>> {
        return self.text("pane-status-style");
    }
    /// Sets `pane-status-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_pane_status_style(&self, value: &str) -> Result<()> {
        return self.set("pane-status-style", value);
    }
    /// Unsets the local `pane-status-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_pane_status_style(&self) -> Result<()> {
        return self.unset("pane-status-style");
    }
    /// Reads local, effective and origin values of `remain-on-exit`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn remain_on_exit(&self) -> Result<OptionValue<RemainOnExit>> {
        return self.text("remain-on-exit")?.try_map(|value| {
            return Ok(RemainOnExit::from_wire(value));
        });
    }
    /// Sets `remain-on-exit`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_remain_on_exit(&self, value: &RemainOnExit) -> Result<()> {
        return self.set("remain-on-exit", value.setting()?);
    }
    /// Unsets the local `remain-on-exit` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_remain_on_exit(&self) -> Result<()> {
        return self.unset("remain-on-exit");
    }
    /// Reads local, effective and origin values of `remain-on-exit-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn remain_on_exit_format(&self) -> Result<OptionValue<String>> {
        return self.text("remain-on-exit-format");
    }
    /// Sets `remain-on-exit-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_remain_on_exit_format(&self, value: &str) -> Result<()> {
        return self.set("remain-on-exit-format", value);
    }
    /// Unsets the local `remain-on-exit-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_remain_on_exit_format(&self) -> Result<()> {
        return self.unset("remain-on-exit-format");
    }
    /// Reads local, effective and origin values of `scroll-on-clear`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn scroll_on_clear(&self) -> Result<OptionValue<bool>> {
        return self.text("scroll-on-clear")?.try_map(parse_bool);
    }
    /// Sets `scroll-on-clear`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_scroll_on_clear(&self, value: bool) -> Result<()> {
        return self.set("scroll-on-clear", if value { "on" } else { "off" });
    }
    /// Unsets the local `scroll-on-clear` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_scroll_on_clear(&self) -> Result<()> {
        return self.unset("scroll-on-clear");
    }
    /// Reads local, effective and origin values of `session-status-current-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn session_status_current_style(&self) -> Result<OptionValue<String>> {
        return self.text("session-status-current-style");
    }
    /// Sets `session-status-current-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_session_status_current_style(&self, value: &str) -> Result<()> {
        return self.set("session-status-current-style", value);
    }
    /// Unsets the local `session-status-current-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_session_status_current_style(&self) -> Result<()> {
        return self.unset("session-status-current-style");
    }
    /// Reads local, effective and origin values of `session-status-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn session_status_style(&self) -> Result<OptionValue<String>> {
        return self.text("session-status-style");
    }
    /// Sets `session-status-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_session_status_style(&self, value: &str) -> Result<()> {
        return self.set("session-status-style", value);
    }
    /// Unsets the local `session-status-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_session_status_style(&self) -> Result<()> {
        return self.unset("session-status-style");
    }
    /// Reads local, effective and origin values of `synchronize-panes`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn synchronize_panes(&self) -> Result<OptionValue<bool>> {
        return self.text("synchronize-panes")?.try_map(parse_bool);
    }
    /// Sets `synchronize-panes`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_synchronize_panes(&self, value: bool) -> Result<()> {
        return self.set("synchronize-panes", if value { "on" } else { "off" });
    }
    /// Unsets the local `synchronize-panes` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_synchronize_panes(&self) -> Result<()> {
        return self.unset("synchronize-panes");
    }
    /// Reads local, effective and origin values of `tiled-layout-max-columns`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn tiled_layout_max_columns(&self) -> Result<OptionValue<i64>> {
        return self.text("tiled-layout-max-columns")?.try_map(|value| {
            return parse_integer(value, 0, 65_535);
        });
    }
    /// Sets `tiled-layout-max-columns`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_tiled_layout_max_columns(&self, value: i64) -> Result<()> {
        validate_integer(value, 0, 65_535)?;
        return self.set("tiled-layout-max-columns", value.to_string());
    }
    /// Unsets the local `tiled-layout-max-columns` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_tiled_layout_max_columns(&self) -> Result<()> {
        return self.unset("tiled-layout-max-columns");
    }
    /// Reads local, effective and origin values of `window-active-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_active_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-active-style");
    }
    /// Sets `window-active-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_active_style(&self, value: &str) -> Result<()> {
        return self.set("window-active-style", value);
    }
    /// Unsets the local `window-active-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_active_style(&self) -> Result<()> {
        return self.unset("window-active-style");
    }
    /// Reads local, effective and origin values of `window-size`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_size(&self) -> Result<OptionValue<WindowSize>> {
        return self.text("window-size")?.try_map(|value| {
            return Ok(WindowSize::from_wire(value));
        });
    }
    /// Sets `window-size`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_size(&self, value: &WindowSize) -> Result<()> {
        return self.set("window-size", value.setting()?);
    }
    /// Unsets the local `window-size` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_size(&self) -> Result<()> {
        return self.unset("window-size");
    }
    /// Reads local, effective and origin values of `window-status-activity-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_activity_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-activity-style");
    }
    /// Sets `window-status-activity-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_activity_style(&self, value: &str) -> Result<()> {
        return self.set("window-status-activity-style", value);
    }
    /// Unsets the local `window-status-activity-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_activity_style(&self) -> Result<()> {
        return self.unset("window-status-activity-style");
    }
    /// Reads local, effective and origin values of `window-status-bell-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_bell_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-bell-style");
    }
    /// Sets `window-status-bell-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_bell_style(&self, value: &str) -> Result<()> {
        return self.set("window-status-bell-style", value);
    }
    /// Unsets the local `window-status-bell-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_bell_style(&self) -> Result<()> {
        return self.unset("window-status-bell-style");
    }
    /// Reads local, effective and origin values of `window-status-current-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_current_format(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-current-format");
    }
    /// Sets `window-status-current-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_current_format(&self, value: &str) -> Result<()> {
        return self.set("window-status-current-format", value);
    }
    /// Unsets the local `window-status-current-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_current_format(&self) -> Result<()> {
        return self.unset("window-status-current-format");
    }
    /// Reads local, effective and origin values of `window-status-current-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_current_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-current-style");
    }
    /// Sets `window-status-current-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_current_style(&self, value: &str) -> Result<()> {
        return self.set("window-status-current-style", value);
    }
    /// Unsets the local `window-status-current-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_current_style(&self) -> Result<()> {
        return self.unset("window-status-current-style");
    }
    /// Reads local, effective and origin values of `window-status-format`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_format(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-format");
    }
    /// Sets `window-status-format`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_format(&self, value: &str) -> Result<()> {
        return self.set("window-status-format", value);
    }
    /// Unsets the local `window-status-format` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_format(&self) -> Result<()> {
        return self.unset("window-status-format");
    }
    /// Reads local, effective and origin values of `window-status-last-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_last_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-last-style");
    }
    /// Sets `window-status-last-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_last_style(&self, value: &str) -> Result<()> {
        return self.set("window-status-last-style", value);
    }
    /// Unsets the local `window-status-last-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_last_style(&self) -> Result<()> {
        return self.unset("window-status-last-style");
    }
    /// Reads local, effective and origin values of `window-status-separator`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_separator(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-separator");
    }
    /// Sets `window-status-separator`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_separator(&self, value: &str) -> Result<()> {
        return self.set("window-status-separator", value);
    }
    /// Unsets the local `window-status-separator` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_separator(&self) -> Result<()> {
        return self.unset("window-status-separator");
    }
    /// Reads local, effective and origin values of `window-status-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_status_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-status-style");
    }
    /// Sets `window-status-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_status_style(&self, value: &str) -> Result<()> {
        return self.set("window-status-style", value);
    }
    /// Unsets the local `window-status-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_status_style(&self) -> Result<()> {
        return self.unset("window-status-style");
    }
    /// Reads local, effective and origin values of `window-style`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn window_style(&self) -> Result<OptionValue<String>> {
        return self.text("window-style");
    }
    /// Sets `window-style`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_window_style(&self, value: &str) -> Result<()> {
        return self.set("window-style", value);
    }
    /// Unsets the local `window-style` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_window_style(&self) -> Result<()> {
        return self.unset("window-style");
    }
    /// Reads local, effective and origin values of `wrap-search`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn wrap_search(&self) -> Result<OptionValue<bool>> {
        return self.text("wrap-search")?.try_map(parse_bool);
    }
    /// Sets `wrap-search`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_wrap_search(&self, value: bool) -> Result<()> {
        return self.set("wrap-search", if value { "on" } else { "off" });
    }
    /// Unsets the local `wrap-search` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_wrap_search(&self) -> Result<()> {
        return self.unset("wrap-search");
    }
    /// Reads local, effective and origin values of `xterm-keys`.
    ///
    /// # Errors
    /// Returns query or malformed-value errors.
    pub fn xterm_keys(&self) -> Result<OptionValue<bool>> {
        return self.text("xterm-keys")?.try_map(parse_bool);
    }
    /// Sets `xterm-keys`.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn set_xterm_keys(&self, value: bool) -> Result<()> {
        return self.set("xterm-keys", if value { "on" } else { "off" });
    }
    /// Unsets the local `xterm-keys` value, restoring inheritance.
    ///
    /// # Errors
    /// Returns validation or native mutation errors.
    pub fn unset_xterm_keys(&self) -> Result<()> {
        return self.unset("xterm-keys");
    }
}
pub(super) fn native_scope(name: &str) -> Option<Scope> {
    match name {
        "activity-action" => return Some(Scope::Session),
        "after-bind-key" => return Some(Scope::Session),
        "after-capture-pane" => return Some(Scope::Session),
        "after-copy-mode" => return Some(Scope::Session),
        "after-display-message" => return Some(Scope::Session),
        "after-display-panes" => return Some(Scope::Session),
        "after-kill-pane" => return Some(Scope::Session),
        "after-list-buffers" => return Some(Scope::Session),
        "after-list-clients" => return Some(Scope::Session),
        "after-list-keys" => return Some(Scope::Session),
        "after-list-panes" => return Some(Scope::Session),
        "after-list-sessions" => return Some(Scope::Session),
        "after-list-windows" => return Some(Scope::Session),
        "after-load-buffer" => return Some(Scope::Session),
        "after-lock-server" => return Some(Scope::Session),
        "after-new-session" => return Some(Scope::Session),
        "after-new-window" => return Some(Scope::Session),
        "after-paste-buffer" => return Some(Scope::Session),
        "after-pipe-pane" => return Some(Scope::Session),
        "after-queue" => return Some(Scope::Session),
        "after-refresh-client" => return Some(Scope::Session),
        "after-rename-session" => return Some(Scope::Session),
        "after-rename-window" => return Some(Scope::Session),
        "after-resize-pane" => return Some(Scope::Session),
        "after-resize-window" => return Some(Scope::Session),
        "after-save-buffer" => return Some(Scope::Session),
        "after-select-layout" => return Some(Scope::Session),
        "after-select-pane" => return Some(Scope::Session),
        "after-select-window" => return Some(Scope::Session),
        "after-send-keys" => return Some(Scope::Session),
        "after-set-buffer" => return Some(Scope::Session),
        "after-set-environment" => return Some(Scope::Session),
        "after-set-hook" => return Some(Scope::Session),
        "after-set-option" => return Some(Scope::Session),
        "after-show-environment" => return Some(Scope::Session),
        "after-show-messages" => return Some(Scope::Session),
        "after-show-options" => return Some(Scope::Session),
        "after-split-window" => return Some(Scope::Session),
        "after-swap-window" => return Some(Scope::Session),
        "after-unbind-key" => return Some(Scope::Session),
        "aggressive-resize" => return Some(Scope::Window),
        "alert-activity" => return Some(Scope::Session),
        "alert-bell" => return Some(Scope::Session),
        "alert-silence" => return Some(Scope::Session),
        "allow-passthrough" => return Some(Scope::Pane),
        "allow-rename" => return Some(Scope::Pane),
        "allow-set-title" => return Some(Scope::Pane),
        "alternate-screen" => return Some(Scope::Pane),
        "assume-paste-time" => return Some(Scope::Session),
        "automatic-rename" => return Some(Scope::Window),
        "automatic-rename-format" => return Some(Scope::Window),
        "backspace" => return Some(Scope::Server),
        "base-index" => return Some(Scope::Session),
        "bell-action" => return Some(Scope::Session),
        "buffer-limit" => return Some(Scope::Server),
        "clear-on-attach" => return Some(Scope::Server),
        "client-active" => return Some(Scope::Session),
        "client-attached" => return Some(Scope::Session),
        "client-closed" => return Some(Scope::Session),
        "client-created" => return Some(Scope::Session),
        "client-dark-theme" => return Some(Scope::Session),
        "client-detached" => return Some(Scope::Session),
        "client-focus-in" => return Some(Scope::Session),
        "client-focus-out" => return Some(Scope::Session),
        "client-light-theme" => return Some(Scope::Session),
        "client-resized" => return Some(Scope::Session),
        "client-session-changed" => return Some(Scope::Session),
        "clock-mode-colour" => return Some(Scope::Window),
        "clock-mode-style" => return Some(Scope::Window),
        "codepoint-widths" => return Some(Scope::Server),
        "command-alias" => return Some(Scope::Server),
        "command-error" => return Some(Scope::Session),
        "copy-command" => return Some(Scope::Server),
        "copy-mode-current-line-number-style" => return Some(Scope::Window),
        "copy-mode-current-line-style" => return Some(Scope::Window),
        "copy-mode-current-match-style" => return Some(Scope::Window),
        "copy-mode-keep-column" => return Some(Scope::Window),
        "copy-mode-line-number-style" => return Some(Scope::Window),
        "copy-mode-line-numbers" => return Some(Scope::Window),
        "copy-mode-mark-style" => return Some(Scope::Window),
        "copy-mode-match-style" => return Some(Scope::Window),
        "copy-mode-position-format" => return Some(Scope::Pane),
        "copy-mode-position-style" => return Some(Scope::Window),
        "copy-mode-selection-style" => return Some(Scope::Window),
        "cursor-colour" => return Some(Scope::Pane),
        "cursor-style" => return Some(Scope::Pane),
        "dark-theme-black" => return Some(Scope::Server),
        "dark-theme-blue" => return Some(Scope::Server),
        "dark-theme-cyan" => return Some(Scope::Server),
        "dark-theme-dark-grey" => return Some(Scope::Server),
        "dark-theme-green" => return Some(Scope::Server),
        "dark-theme-light-grey" => return Some(Scope::Server),
        "dark-theme-magenta" => return Some(Scope::Server),
        "dark-theme-red" => return Some(Scope::Server),
        "dark-theme-white" => return Some(Scope::Server),
        "dark-theme-yellow" => return Some(Scope::Server),
        "default-client-command" => return Some(Scope::Server),
        "default-command" => return Some(Scope::Session),
        "default-shell" => return Some(Scope::Session),
        "default-size" => return Some(Scope::Session),
        "default-terminal" => return Some(Scope::Server),
        "destroy-unattached" => return Some(Scope::Session),
        "detach-on-destroy" => return Some(Scope::Session),
        "display-panes-active-colour" => return Some(Scope::Window),
        "display-panes-border-style" => return Some(Scope::Window),
        "display-panes-colour" => return Some(Scope::Window),
        "display-panes-format" => return Some(Scope::Window),
        "display-panes-time" => return Some(Scope::Window),
        "display-time" => return Some(Scope::Session),
        "editor" => return Some(Scope::Server),
        "escape-time" => return Some(Scope::Server),
        "exit-empty" => return Some(Scope::Server),
        "exit-unattached" => return Some(Scope::Server),
        "extended-keys" => return Some(Scope::Server),
        "extended-keys-format" => return Some(Scope::Server),
        "fill-character" => return Some(Scope::Window),
        "focus-events" => return Some(Scope::Server),
        "focus-follows-mouse" => return Some(Scope::Session),
        "get-clipboard" => return Some(Scope::Server),
        "history-file" => return Some(Scope::Server),
        "history-limit" => return Some(Scope::Session),
        "image-size-limit" => return Some(Scope::Server),
        "image-total-count-limit" => return Some(Scope::Server),
        "image-total-size-limit" => return Some(Scope::Server),
        "initial-repeat-time" => return Some(Scope::Session),
        "input-buffer-size" => return Some(Scope::Server),
        "key-table" => return Some(Scope::Session),
        "light-theme-black" => return Some(Scope::Server),
        "light-theme-blue" => return Some(Scope::Server),
        "light-theme-cyan" => return Some(Scope::Server),
        "light-theme-dark-grey" => return Some(Scope::Server),
        "light-theme-green" => return Some(Scope::Server),
        "light-theme-light-grey" => return Some(Scope::Server),
        "light-theme-magenta" => return Some(Scope::Server),
        "light-theme-red" => return Some(Scope::Server),
        "light-theme-white" => return Some(Scope::Server),
        "light-theme-yellow" => return Some(Scope::Server),
        "lock-after-time" => return Some(Scope::Session),
        "lock-command" => return Some(Scope::Session),
        "main-pane-height" => return Some(Scope::Window),
        "main-pane-width" => return Some(Scope::Window),
        "marked-pane-changed" => return Some(Scope::Session),
        "menu-border-lines" => return Some(Scope::Window),
        "menu-border-style" => return Some(Scope::Window),
        "menu-selected-style" => return Some(Scope::Window),
        "menu-style" => return Some(Scope::Window),
        "message-command-style" => return Some(Scope::Session),
        "message-format" => return Some(Scope::Session),
        "message-limit" => return Some(Scope::Server),
        "message-line" => return Some(Scope::Session),
        "message-style" => return Some(Scope::Session),
        "mode-keys" => return Some(Scope::Window),
        "mode-style" => return Some(Scope::Window),
        "monitor-activity" => return Some(Scope::Window),
        "monitor-bell" => return Some(Scope::Window),
        "monitor-silence" => return Some(Scope::Window),
        "mouse" => return Some(Scope::Session),
        "other-pane-height" => return Some(Scope::Window),
        "other-pane-width" => return Some(Scope::Window),
        "pane-active-border-style" => return Some(Scope::Pane),
        "pane-activity" => return Some(Scope::Pane),
        "pane-base-index" => return Some(Scope::Window),
        "pane-bell" => return Some(Scope::Pane),
        "pane-border-format" => return Some(Scope::Pane),
        "pane-border-indicators" => return Some(Scope::Window),
        "pane-border-lines" => return Some(Scope::Pane),
        "pane-border-status" => return Some(Scope::Pane),
        "pane-border-style" => return Some(Scope::Pane),
        "pane-colours" => return Some(Scope::Pane),
        "pane-command-finished" => return Some(Scope::Pane),
        "pane-command-started" => return Some(Scope::Pane),
        "pane-created" => return Some(Scope::Pane),
        "pane-died" => return Some(Scope::Pane),
        "pane-exited" => return Some(Scope::Pane),
        "pane-focus-in" => return Some(Scope::Pane),
        "pane-focus-out" => return Some(Scope::Pane),
        "pane-mode-changed" => return Some(Scope::Pane),
        "pane-mode-entered" => return Some(Scope::Pane),
        "pane-mode-exited" => return Some(Scope::Pane),
        "pane-moved" => return Some(Scope::Pane),
        "pane-prompt-closed" => return Some(Scope::Pane),
        "pane-prompt-opened" => return Some(Scope::Pane),
        "pane-resized" => return Some(Scope::Pane),
        "pane-scrollbars" => return Some(Scope::Window),
        "pane-scrollbars-position" => return Some(Scope::Window),
        "pane-scrollbars-style" => return Some(Scope::Pane),
        "pane-scrollbars-timeout" => return Some(Scope::Window),
        "pane-set-clipboard" => return Some(Scope::Pane),
        "pane-shell-prompt" => return Some(Scope::Pane),
        "pane-status-current-style" => return Some(Scope::Window),
        "pane-status-style" => return Some(Scope::Window),
        "pane-title-changed" => return Some(Scope::Pane),
        "popup-border-lines" => return Some(Scope::Window),
        "popup-border-style" => return Some(Scope::Window),
        "popup-style" => return Some(Scope::Window),
        "prefix" => return Some(Scope::Session),
        "prefix-timeout" => return Some(Scope::Server),
        "prefix2" => return Some(Scope::Session),
        "prompt-command-cursor-colour" => return Some(Scope::Session),
        "prompt-command-cursor-style" => return Some(Scope::Session),
        "prompt-cursor-colour" => return Some(Scope::Session),
        "prompt-cursor-style" => return Some(Scope::Session),
        "prompt-history-limit" => return Some(Scope::Server),
        "remain-on-exit" => return Some(Scope::Pane),
        "remain-on-exit-format" => return Some(Scope::Pane),
        "renumber-windows" => return Some(Scope::Session),
        "repeat-time" => return Some(Scope::Session),
        "scroll-on-clear" => return Some(Scope::Pane),
        "session-added-to-group" => return Some(Scope::Session),
        "session-closed" => return Some(Scope::Session),
        "session-created" => return Some(Scope::Session),
        "session-removed-from-group" => return Some(Scope::Session),
        "session-renamed" => return Some(Scope::Session),
        "session-status-current-style" => return Some(Scope::Window),
        "session-status-style" => return Some(Scope::Window),
        "session-window-changed" => return Some(Scope::Session),
        "set-clipboard" => return Some(Scope::Server),
        "set-titles" => return Some(Scope::Session),
        "set-titles-string" => return Some(Scope::Session),
        "side-status" => return Some(Scope::Session),
        "side-status-format" => return Some(Scope::Session),
        "side-status-style" => return Some(Scope::Session),
        "side-status-width" => return Some(Scope::Session),
        "silence-action" => return Some(Scope::Session),
        "status" => return Some(Scope::Session),
        "status-bg" => return Some(Scope::Session),
        "status-fg" => return Some(Scope::Session),
        "status-format" => return Some(Scope::Session),
        "status-interval" => return Some(Scope::Session),
        "status-justify" => return Some(Scope::Session),
        "status-keys" => return Some(Scope::Session),
        "status-left" => return Some(Scope::Session),
        "status-left-length" => return Some(Scope::Session),
        "status-left-style" => return Some(Scope::Session),
        "status-position" => return Some(Scope::Session),
        "status-right" => return Some(Scope::Session),
        "status-right-length" => return Some(Scope::Session),
        "status-right-style" => return Some(Scope::Session),
        "status-style" => return Some(Scope::Session),
        "switch-mode-match-style" => return Some(Scope::Pane),
        "synchronize-panes" => return Some(Scope::Pane),
        "terminal-features" => return Some(Scope::Server),
        "terminal-overrides" => return Some(Scope::Server),
        "theme" => return Some(Scope::Server),
        "tiled-layout-max-columns" => return Some(Scope::Window),
        "tree-mode-border-style" => return Some(Scope::Window),
        "tree-mode-preview-format" => return Some(Scope::Pane),
        "tree-mode-preview-style" => return Some(Scope::Window),
        "tree-mode-selection-style" => return Some(Scope::Window),
        "update-environment" => return Some(Scope::Session),
        "user-keys" => return Some(Scope::Server),
        "utmp" => return Some(Scope::Server),
        "variation-selector-always-wide" => return Some(Scope::Server),
        "visual-activity" => return Some(Scope::Session),
        "visual-bell" => return Some(Scope::Session),
        "visual-silence" => return Some(Scope::Session),
        "window-active-style" => return Some(Scope::Pane),
        "window-closed" => return Some(Scope::Window),
        "window-created" => return Some(Scope::Window),
        "window-default-command" => return Some(Scope::Window),
        "window-layout-changed" => return Some(Scope::Window),
        "window-linked" => return Some(Scope::Session),
        "window-pane-changed" => return Some(Scope::Window),
        "window-pane-current-status-format" => return Some(Scope::Window),
        "window-pane-status-format" => return Some(Scope::Window),
        "window-renamed" => return Some(Scope::Window),
        "window-resized" => return Some(Scope::Window),
        "window-size" => return Some(Scope::Window),
        "window-status-activity-style" => return Some(Scope::Window),
        "window-status-bell-style" => return Some(Scope::Window),
        "window-status-current-format" => return Some(Scope::Window),
        "window-status-current-style" => return Some(Scope::Window),
        "window-status-format" => return Some(Scope::Window),
        "window-status-last-style" => return Some(Scope::Window),
        "window-status-separator" => return Some(Scope::Window),
        "window-status-style" => return Some(Scope::Window),
        "window-style" => return Some(Scope::Pane),
        "window-unlinked" => return Some(Scope::Session),
        "window-unzoomed" => return Some(Scope::Window),
        "window-zoomed" => return Some(Scope::Window),
        "word-separators" => return Some(Scope::Session),
        "wrap-search" => return Some(Scope::Window),
        "xterm-keys" => return Some(Scope::Window),
        _ => return None,
    }
}
