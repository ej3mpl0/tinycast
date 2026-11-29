//! Window management: Rectangle-style tiling, sizing, nudging and display moves for the window
//! that was in front before the launcher appeared, plus fullscreen, minimize and virtual-desktop
//! switching. A port of upstream `Features/WindowManagement` (docs/features/window-management.md).
//!
//! The module is two layers:
//!
//! * **A pure geometry core** ([`Rect`], [`Screen`], [`placement`], [`ActionMemory`]) that never
//!   calls Win32, so the unit tests cover every frame a command can produce headlessly.
//! * **The Win32 effect layer** ([`WindowManager`], [`foreground_window`]): it snapshots the
//!   monitors once per command, reads the window, asks the core for a frame and writes it with
//!   `SetWindowPos`, or synthesizes keys with `SendInput`.
//!
//! Coordinates are physical pixels of the virtual screen (the process is Per-Monitor-V2 aware),
//! and every frame is the window's *visible* frame (`DWMWA_EXTENDED_FRAME_BOUNDS`), never
//! `GetWindowRect`, whose invisible resize borders would leave seams between tiles. Sizes the user
//! thinks of in logical pixels (the gap, Reasonable Size's cap, Make Smaller's floor) are scaled
//! by the monitor's effective DPI / 96 where they apply.

use std::collections::HashMap;

// MARK: - Catalog

/// Every window command, in the order Settings lists them ([`WindowCommand::ALL`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowCommand {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeftQuarter,
    TopRightQuarter,
    BottomLeftQuarter,
    BottomRightQuarter,
    FirstThreeFourths,
    LastThreeFourths,
    FirstThird,
    CenterThird,
    LastThird,
    FirstTwoThirds,
    LastTwoThirds,
    Maximize,
    AlmostMaximize,
    ReasonableSize,
    MaximizeHeight,
    MaximizeWidth,
    Center,
    CenterHalf,
    CenterTwoThirds,
    MakeLarger,
    MakeSmaller,
    Restore,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    MoveToLeftEdge,
    MoveToRightEdge,
    MoveToTopEdge,
    MoveToBottomEdge,
    NextDisplay,
    PreviousDisplay,
    ToggleFullscreen,
    PreviousDesktop,
    NextDesktop,
    Minimize,
}

/// What the effect layer has to do for a command, so its dispatch stays exhaustive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// A frame computed by [`placement`].
    Geometry,
    /// A frame sourced from the restore point recorded before the first command on the window.
    Restore,
    /// F11, sent to the window; best-effort.
    Fullscreen,
    Minimize,
    /// No window at all: Ctrl+Win+Left/Right.
    Desktop,
}

#[allow(dead_code)] // The catalog is UI-facing; a surface may not read every accessor.
impl WindowCommand {
    /// Grouped in [`WindowCommand::GROUPS`] order, so partitioning by [`group`] keeps it sorted.
    ///
    /// [`group`]: WindowCommand::group
    pub const ALL: &'static [WindowCommand] = &[
        Self::LeftHalf,
        Self::RightHalf,
        Self::TopHalf,
        Self::BottomHalf,
        Self::TopLeftQuarter,
        Self::TopRightQuarter,
        Self::BottomLeftQuarter,
        Self::BottomRightQuarter,
        Self::FirstThreeFourths,
        Self::LastThreeFourths,
        Self::FirstThird,
        Self::CenterThird,
        Self::LastThird,
        Self::FirstTwoThirds,
        Self::LastTwoThirds,
        Self::Maximize,
        Self::AlmostMaximize,
        Self::ReasonableSize,
        Self::MaximizeHeight,
        Self::MaximizeWidth,
        Self::Center,
        Self::CenterHalf,
        Self::CenterTwoThirds,
        Self::MakeLarger,
        Self::MakeSmaller,
        Self::Restore,
        Self::Minimize,
        Self::MoveLeft,
        Self::MoveRight,
        Self::MoveUp,
        Self::MoveDown,
        Self::MoveToLeftEdge,
        Self::MoveToRightEdge,
        Self::MoveToTopEdge,
        Self::MoveToBottomEdge,
        Self::NextDisplay,
        Self::PreviousDisplay,
        Self::ToggleFullscreen,
        Self::PreviousDesktop,
        Self::NextDesktop,
    ];

    /// The launcher sections, in the order Settings lists them.
    pub const GROUPS: &'static [&'static str] = &[
        "Halves",
        "Quarters",
        "Fourths",
        "Thirds",
        "Sizing",
        "Moving",
        "Fullscreen",
        "Desktops",
    ];

    /// Stable identifier, shared with upstream for every command upstream also has.
    pub fn id(self) -> &'static str {
        match self {
            Self::LeftHalf => "left-half",
            Self::RightHalf => "right-half",
            Self::TopHalf => "top-half",
            Self::BottomHalf => "bottom-half",
            Self::TopLeftQuarter => "top-left-quarter",
            Self::TopRightQuarter => "top-right-quarter",
            Self::BottomLeftQuarter => "bottom-left-quarter",
            Self::BottomRightQuarter => "bottom-right-quarter",
            Self::FirstThreeFourths => "first-three-fourths",
            Self::LastThreeFourths => "last-three-fourths",
            Self::FirstThird => "first-third",
            Self::CenterThird => "center-third",
            Self::LastThird => "last-third",
            Self::FirstTwoThirds => "first-two-thirds",
            Self::LastTwoThirds => "last-two-thirds",
            Self::Maximize => "maximize",
            Self::AlmostMaximize => "almost-maximize",
            Self::ReasonableSize => "reasonable-size",
            Self::MaximizeHeight => "maximize-height",
            Self::MaximizeWidth => "maximize-width",
            Self::Center => "center",
            Self::CenterHalf => "center-half",
            Self::CenterTwoThirds => "center-two-thirds",
            Self::MakeLarger => "make-larger",
            Self::MakeSmaller => "make-smaller",
            Self::Restore => "restore",
            Self::MoveLeft => "move-left",
            Self::MoveRight => "move-right",
            Self::MoveUp => "move-up",
            Self::MoveDown => "move-down",
            Self::MoveToLeftEdge => "move-to-left-edge",
            Self::MoveToRightEdge => "move-to-right-edge",
            Self::MoveToTopEdge => "move-to-top-edge",
            Self::MoveToBottomEdge => "move-to-bottom-edge",
            Self::NextDisplay => "next-display",
            Self::PreviousDisplay => "previous-display",
            Self::ToggleFullscreen => "toggle-fullscreen",
            Self::PreviousDesktop => "previous-desktop",
            Self::NextDesktop => "next-desktop",
            Self::Minimize => "minimize",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|command| command.id() == id)
    }

    /// English title, as upstream names it.
    pub fn title(self) -> &'static str {
        match self {
            Self::LeftHalf => "Left Half",
            Self::RightHalf => "Right Half",
            Self::TopHalf => "Top Half",
            Self::BottomHalf => "Bottom Half",
            Self::TopLeftQuarter => "Top Left Quarter",
            Self::TopRightQuarter => "Top Right Quarter",
            Self::BottomLeftQuarter => "Bottom Left Quarter",
            Self::BottomRightQuarter => "Bottom Right Quarter",
            Self::FirstThreeFourths => "First Three Fourths",
            Self::LastThreeFourths => "Last Three Fourths",
            Self::FirstThird => "First Third",
            Self::CenterThird => "Center Third",
            Self::LastThird => "Last Third",
            Self::FirstTwoThirds => "First Two Thirds",
            Self::LastTwoThirds => "Last Two Thirds",
            Self::Maximize => "Maximize",
            Self::AlmostMaximize => "Almost Maximize",
            Self::ReasonableSize => "Reasonable Size",
            Self::MaximizeHeight => "Maximize Height",
            Self::MaximizeWidth => "Maximize Width",
            Self::Center => "Center",
            Self::CenterHalf => "Center Half",
            Self::CenterTwoThirds => "Center Two Thirds",
            Self::MakeLarger => "Make Larger",
            Self::MakeSmaller => "Make Smaller",
            Self::Restore => "Restore Window",
            Self::MoveLeft => "Move Left",
            Self::MoveRight => "Move Right",
            Self::MoveUp => "Move Up",
            Self::MoveDown => "Move Down",
            Self::MoveToLeftEdge => "Move to Left Edge",
            Self::MoveToRightEdge => "Move to Right Edge",
            Self::MoveToTopEdge => "Move to Top Edge",
            Self::MoveToBottomEdge => "Move to Bottom Edge",
            Self::NextDisplay => "Move to Next Display",
            Self::PreviousDisplay => "Move to Previous Display",
            Self::ToggleFullscreen => "Toggle Fullscreen",
            Self::PreviousDesktop => "Switch to Previous Desktop",
            Self::NextDesktop => "Switch to Next Desktop",
            Self::Minimize => "Minimize Window",
        }
    }

    /// Extra search words beyond the title.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::LeftHalf | Self::RightHalf => {
                &["snap", "tile", "window", "split", "side by side", "column"]
            }
            Self::TopHalf | Self::BottomHalf => {
                &["snap", "tile", "window", "split", "row", "stack"]
            }
            Self::TopLeftQuarter
            | Self::TopRightQuarter
            | Self::BottomLeftQuarter
            | Self::BottomRightQuarter => &["snap", "tile", "window", "corner", "grid"],
            Self::FirstThreeFourths | Self::LastThreeFourths => {
                &["snap", "tile", "window", "75%", "wide"]
            }
            Self::FirstThird | Self::CenterThird | Self::LastThird => {
                &["snap", "tile", "window", "column", "33%"]
            }
            Self::FirstTwoThirds | Self::LastTwoThirds => {
                &["snap", "tile", "window", "column", "66%", "wide"]
            }
            Self::Maximize => &["window", "fill", "full", "zoom", "expand"],
            Self::AlmostMaximize => &["window", "fill", "90%", "large", "expand"],
            Self::ReasonableSize => &["window", "resize", "default", "medium", "normal"],
            Self::MaximizeHeight => &["window", "vertical", "tall", "stretch"],
            Self::MaximizeWidth => &["window", "horizontal", "wide", "stretch"],
            Self::Center => &["window", "middle", "centre"],
            Self::CenterHalf | Self::CenterTwoThirds => {
                &["window", "middle", "centre", "focus", "column"]
            }
            Self::MakeLarger => &["window", "resize", "grow", "bigger", "increase", "enlarge"],
            Self::MakeSmaller => &["window", "resize", "shrink", "decrease", "reduce"],
            Self::Restore => &["window", "undo", "revert", "back", "original", "unsnap"],
            Self::Minimize => &["window", "hide", "iconify", "taskbar"],
            Self::MoveLeft | Self::MoveRight | Self::MoveUp | Self::MoveDown => {
                &["window", "nudge", "shift", "position"]
            }
            Self::MoveToLeftEdge
            | Self::MoveToRightEdge
            | Self::MoveToTopEdge
            | Self::MoveToBottomEdge => &["window", "align", "flush", "side", "position"],
            Self::NextDisplay | Self::PreviousDisplay => {
                &["window", "monitor", "screen", "send", "throw"]
            }
            Self::ToggleFullscreen => &["window", "f11", "full screen", "immersive"],
            Self::PreviousDesktop | Self::NextDesktop => &[
                "virtual desktop",
                "workspace",
                "space",
                "switch",
                "task view",
            ],
        }
    }

    /// The launcher section, one of [`WindowCommand::GROUPS`].
    pub fn group(self) -> &'static str {
        match self {
            Self::LeftHalf | Self::RightHalf | Self::TopHalf | Self::BottomHalf => "Halves",
            Self::TopLeftQuarter
            | Self::TopRightQuarter
            | Self::BottomLeftQuarter
            | Self::BottomRightQuarter => "Quarters",
            Self::FirstThreeFourths | Self::LastThreeFourths => "Fourths",
            Self::FirstThird
            | Self::CenterThird
            | Self::LastThird
            | Self::FirstTwoThirds
            | Self::LastTwoThirds => "Thirds",
            Self::Maximize
            | Self::AlmostMaximize
            | Self::ReasonableSize
            | Self::MaximizeHeight
            | Self::MaximizeWidth
            | Self::Center
            | Self::CenterHalf
            | Self::CenterTwoThirds
            | Self::MakeLarger
            | Self::MakeSmaller
            | Self::Restore
            | Self::Minimize => "Sizing",
            Self::MoveLeft
            | Self::MoveRight
            | Self::MoveUp
            | Self::MoveDown
            | Self::MoveToLeftEdge
            | Self::MoveToRightEdge
            | Self::MoveToTopEdge
            | Self::MoveToBottomEdge
            | Self::NextDisplay
            | Self::PreviousDisplay => "Moving",
            Self::ToggleFullscreen => "Fullscreen",
            Self::PreviousDesktop | Self::NextDesktop => "Desktops",
        }
    }

    pub fn kind(self) -> CommandKind {
        match self {
            Self::Restore => CommandKind::Restore,
            Self::ToggleFullscreen => CommandKind::Fullscreen,
            Self::Minimize => CommandKind::Minimize,
            Self::PreviousDesktop | Self::NextDesktop => CommandKind::Desktop,
            _ => CommandKind::Geometry,
        }
    }

    /// Whether a repeat press may step through a [`CycleMode`].
    pub fn cycles_on_repeat(self) -> bool {
        matches!(
            self,
            Self::LeftHalf | Self::RightHalf | Self::TopHalf | Self::BottomHalf | Self::CenterHalf
        )
    }

    /// False for the nudges and edge moves, which never write a size.
    pub fn resizes(self) -> bool {
        !matches!(
            self,
            Self::MoveLeft
                | Self::MoveRight
                | Self::MoveUp
                | Self::MoveDown
                | Self::MoveToLeftEdge
                | Self::MoveToRightEdge
                | Self::MoveToTopEdge
                | Self::MoveToBottomEdge
        )
    }

    /// Commands that still mean something for a window with no resize border: they reposition it.
    fn moves_fixed_size_windows(self) -> bool {
        !self.resizes()
            || matches!(
                self,
                Self::Center | Self::NextDisplay | Self::PreviousDisplay | Self::Restore
            )
    }

    fn is_display_move(self) -> bool {
        matches!(self, Self::NextDisplay | Self::PreviousDisplay)
    }
}

/// What a repeat press of a half does, as upstream's `WindowCycle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CycleMode {
    /// Repeating a half keeps the same frame.
    #[default]
    Off,
    /// ½ → ⅓ → ⅔ in place; Center Half steps through Center Third and Center Two Thirds.
    Sizes,
    /// Walk the half one slot along the strip of half-slots every display contributes.
    Displays,
}

#[allow(dead_code)] // UI-facing; Settings may not read every accessor.
impl CycleMode {
    pub const ALL: &'static [CycleMode] = &[Self::Off, Self::Sizes, Self::Displays];

    /// Upstream's persisted raw value.
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Sizes => "sizes",
            Self::Displays => "displays",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|mode| mode.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "None",
            Self::Sizes => "Cycle ½, ⅓ and ⅔",
            Self::Displays => "Cycle displays",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Off => "Repeating a half keeps the same frame.",
            Self::Sizes => "Repeating a half steps through ⅓ and ⅔.",
            Self::Displays => "Repeating a half moves it across your displays.",
        }
    }
}

/// The Settings › Window Management options a command reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WmOptions {
    /// Logical pixels between tiles and around the screen edge; scaled by each monitor's DPI.
    pub gap: i32,
    pub cycle: CycleMode,
    /// Off, Next/Previous Display past the first or last display is a no-op.
    pub wrap_displays: bool,
    /// Off, a display move keeps the window's logical size and its offset from the canvas.
    pub keep_proportions: bool,
}

impl Default for WmOptions {
    fn default() -> Self {
        Self {
            gap: 0,
            cycle: CycleMode::Off,
            wrap_displays: true,
            keep_proportions: true,
        }
    }
}

// MARK: - Geometry primitives

/// A rectangle by its four edges, in physical pixels of the virtual screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn intersection(&self, other: &Rect) -> Option<Rect> {
        let rect = Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!rect.is_empty()).then_some(rect)
    }

    fn overlap_area(&self, other: &Rect) -> i64 {
        self.intersection(other).map_or(0, |overlap| {
            i64::from(overlap.width()) * i64::from(overlap.height())
        })
    }

    fn contains_point(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.left)
            && x < f64::from(self.right)
            && y >= f64::from(self.top)
            && y < f64::from(self.bottom)
    }

    /// Within `tolerance` on origin and size, the comparison upstream's memory uses.
    fn approx_eq(&self, other: &Rect, tolerance: i32) -> bool {
        (self.left - other.left).abs() <= tolerance
            && (self.top - other.top).abs() <= tolerance
            && (self.width() - other.width()).abs() <= tolerance
            && (self.height() - other.height()).abs() <= tolerance
    }
}

/// A monitor, as `GetMonitorInfoW` and `GetDpiForMonitor` report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Screen {
    /// The `HMONITOR`; any stable value in tests.
    pub id: isize,
    /// `rcMonitor`: decides orientation, so a side taskbar never turns a landscape display.
    pub monitor: Rect,
    /// `rcWork`: the monitor minus the taskbar and app bars. Every tile is a fraction of it.
    pub work: Rect,
    /// Effective DPI; 96 is 100%.
    pub dpi: u32,
}

impl Screen {
    fn scale(&self) -> f64 {
        if self.dpi == 0 {
            1.0
        } else {
            f64::from(self.dpi) / 96.0
        }
    }

    fn is_portrait(&self) -> bool {
        self.monitor.height() > self.monitor.width()
    }
}

/// A rect in fractional pixels, origin + size like upstream's `CGRect`, rounded only at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl FRect {
    fn of(rect: Rect) -> Self {
        Self {
            x: f64::from(rect.left),
            y: f64::from(rect.top),
            w: f64::from(rect.width()),
            h: f64::from(rect.height()),
        }
    }

    fn inset(self, by: f64) -> Self {
        Self {
            x: self.x + by,
            y: self.y + by,
            w: self.w - 2.0 * by,
            h: self.h - 2.0 * by,
        }
    }
}

/// Half up rather than half away from zero, so a tile left of the primary display has the same
/// shape as its mirror on the right: rounding commutes with a whole-pixel translation.
fn round_px(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// Rounds the four edges, never origin + size, so two tiles sharing a boundary round it alike.
fn rounded(rect: FRect) -> Rect {
    let left = round_px(rect.x);
    let top = round_px(rect.y);
    Rect::new(
        left,
        top,
        round_px(rect.x + rect.w).max(left),
        round_px(rect.y + rect.h).max(top),
    )
}

/// Keeps `frame` inside `bounds` unresized; an oversized window pins its leading edge.
fn clamped(frame: FRect, bounds: FRect) -> FRect {
    FRect {
        x: frame
            .x
            .max(bounds.x)
            .min((bounds.x + bounds.w - frame.w).max(bounds.x)),
        y: frame
            .y
            .max(bounds.y)
            .min((bounds.y + bounds.h - frame.h).max(bounds.y)),
        ..frame
    }
}

/// A gap wider than a tenth of the screen would produce sliver tiles, so cap it before any math.
fn sanitized_gap(gap: f64, visible: Rect) -> f64 {
    if !gap.is_finite() || gap <= 0.0 || visible.is_empty() {
        return 0.0;
    }
    gap.min(f64::from(visible.width().min(visible.height())) / 10.0)
}

/// The logical gap in this screen's physical pixels, whole so both halves of a seam match.
fn screen_gap(logical: i32, screen: &Screen) -> f64 {
    sanitized_gap((f64::from(logical) * screen.scale()).round(), screen.work)
}

/// The box free-floating commands work in: the full gap on every side.
fn canvas(visible: Rect, gap: f64) -> Rect {
    rounded(FRect::of(visible).inset(gap))
}

fn scaled(logical: f64, screen: &Screen) -> f64 {
    logical * screen.scale()
}

/// Wraps into `0..length`, so neither a negative nor an overrun step escapes the cycle.
fn wrapped(value: i64, length: usize) -> usize {
    let length = length.max(1) as i64;
    value.rem_euclid(length) as usize
}

// MARK: - Placement

/// Which side of its slot a window that refused to shrink sits on, per axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnchorAxis {
    /// Left or top.
    Min,
    Center,
    /// Right or bottom.
    Max,
}

/// Where a window sits in its slot when it stays larger than asked; a left half stays left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub horizontal: AnchorAxis,
    pub vertical: AnchorAxis,
}

impl Anchor {
    const TOP_LEADING: Anchor = Anchor {
        horizontal: AnchorAxis::Min,
        vertical: AnchorAxis::Min,
    };
    const CENTERED: Anchor = Anchor {
        horizontal: AnchorAxis::Center,
        vertical: AnchorAxis::Center,
    };

    fn place(self, width: f64, height: f64, slot: FRect) -> FRect {
        fn origin(axis: AnchorAxis, start: f64, span: f64, length: f64) -> f64 {
            match axis {
                AnchorAxis::Min => start,
                AnchorAxis::Center => start + (span - length) / 2.0,
                AnchorAxis::Max => start + span - length,
            }
        }
        FRect {
            x: origin(self.horizontal, slot.x, slot.w, width),
            y: origin(self.vertical, slot.y, slot.h, height),
            w: width,
            h: height,
        }
    }

    fn transposed(self) -> Anchor {
        Anchor {
            horizontal: self.vertical,
            vertical: self.horizontal,
        }
    }
}

/// Everything [`placement`] reads. The memory supplies `step`, `origin_screen`, `restore_frame`
/// and `last_tile`, so the geometry itself stays stateless.
#[derive(Clone, Debug)]
pub struct PlacementInput<'a> {
    pub command: WindowCommand,
    /// The window's visible frame (the work area for a maximized window).
    pub window: Rect,
    pub screens: &'a [Screen],
    /// The window's monitor, as `MonitorFromWindow` names it; `None` derives it from `window`.
    pub host: Option<isize>,
    /// Logical pixels.
    pub gap: i32,
    pub step: i64,
    pub cycle: CycleMode,
    /// The display a display-cycle chain started on; `None`, or one since unplugged, is the host.
    pub origin_screen: Option<isize>,
    /// Read only by Restore.
    pub restore_frame: Option<Rect>,
    /// The tile that last placed this window, so a display move re-derives rather than scales.
    pub last_tile: Option<WindowCommand>,
    pub wrap_displays: bool,
    pub keep_proportions: bool,
}

/// The frame a command resolves to, and how to land it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub frame: Rect,
    /// The monitor the frame lies on.
    pub screen: isize,
    pub anchor: Anchor,
    /// False for move-only commands: the effect layer must not write a size.
    pub resizes: bool,
    /// The tile the window now is, which a later display move re-derives instead of scaling.
    pub tile: Option<WindowCommand>,
}

const STEP_FRACTION: f64 = 0.05;
const ALMOST_MAXIMIZE_FRACTION: f64 = 0.9;
const REASONABLE_SIZE_FRACTION: f64 = 0.6;
/// Logical-pixel ceiling: 60% of a 4K display is not a reasonable size for a window.
const REASONABLE_SIZE_MAX: (f64, f64) = (1025.0, 900.0);
const MINIMUM_SIZE: (f64, f64) = (200.0, 150.0);
const MINIMUM_FRACTION: f64 = 0.15;
/// A restore point overlapping its display by less than this (logical px) comes back centred.
const RESTORE_MIN_VISIBLE: f64 = 40.0;
const ONE_THIRD: f64 = 1.0 / 3.0;
const TWO_THIRDS: f64 = 2.0 / 3.0;
const SIZE_CYCLE: [f64; 3] = [0.5, ONE_THIRD, TWO_THIRDS];

/// The frame `input.command` lands the window on, or `None` when nothing should be written.
pub fn placement(input: &PlacementInput) -> Option<Placement> {
    let mut placed = geometry(input)?;
    placed.tile = tile_landed_by(input);
    Some(placed)
}

/// Off, Keep proportions moves the window in pixels, so it stops being the tile it was.
fn tile_landed_by(input: &PlacementInput) -> Option<WindowCommand> {
    if input.command.is_display_move() {
        return input
            .last_tile
            .filter(|tile| input.keep_proportions && is_tile(*tile));
    }
    is_tile(input.command).then_some(input.command)
}

fn geometry(input: &PlacementInput) -> Option<Placement> {
    let command = input.command;
    if input.screens.is_empty() {
        return None;
    }
    match command.kind() {
        CommandKind::Geometry => {}
        CommandKind::Restore => return restore_placement(input),
        _ => return None,
    }
    let host = input
        .host
        .and_then(|id| input.screens.iter().find(|screen| screen.id == id))
        .or_else(|| screen_containing(input.window, input.screens))?;
    if host.work.is_empty() {
        return None;
    }
    if command.is_display_move() {
        return display_placement(input, host);
    }

    let gap = screen_gap(input.gap, host);
    // `cycle_length` is 1 for a non-cycling command, so a stale step can never leak in.
    let step = wrapped(
        input.step,
        cycle_length(command, input.screens.len(), input.cycle),
    );
    if let Some(half) = Half::of(command) {
        return Some(half_placement(input, half, host, step));
    }
    let base = if command == WindowCommand::CenterHalf {
        Some(centered_fractions(SIZE_CYCLE[step]))
    } else {
        tile_fractions(command)
    };
    if let Some(base) = base {
        return Some(tile_placement(
            oriented(base, command, host),
            host,
            input.gap,
        ));
    }

    let canvas = canvas(host.work, gap);
    if canvas.is_empty() {
        return None;
    }
    let area = FRect::of(canvas);
    let current = FRect::of(input.window);
    let place = |frame: Rect, anchor: Anchor, resizes: bool| {
        Some(Placement {
            frame,
            screen: host.id,
            anchor,
            resizes,
            tile: None,
        })
    };
    match command {
        WindowCommand::Maximize => place(canvas, Anchor::TOP_LEADING, true),
        WindowCommand::AlmostMaximize => {
            let (w, h) = (
                area.w * ALMOST_MAXIMIZE_FRACTION,
                area.h * ALMOST_MAXIMIZE_FRACTION,
            );
            place(
                rounded(Anchor::CENTERED.place(w, h, area)),
                Anchor::CENTERED,
                true,
            )
        }
        // The cap makes this display-independent; 0.6 < 1 stays inside the canvas unclamped.
        WindowCommand::ReasonableSize => {
            let w = (area.w * REASONABLE_SIZE_FRACTION).min(scaled(REASONABLE_SIZE_MAX.0, host));
            let h = (area.h * REASONABLE_SIZE_FRACTION).min(scaled(REASONABLE_SIZE_MAX.1, host));
            place(
                rounded(Anchor::CENTERED.place(w, h, area)),
                Anchor::CENTERED,
                true,
            )
        }
        // Both keep the untouched axis, capped and clamped, so an off-display window comes back.
        WindowCommand::MaximizeHeight => {
            let frame = FRect {
                y: area.y,
                h: area.h,
                w: current.w.min(area.w),
                ..current
            };
            place(rounded(clamped(frame, area)), Anchor::TOP_LEADING, true)
        }
        WindowCommand::MaximizeWidth => {
            let frame = FRect {
                x: area.x,
                w: area.w,
                h: current.h.min(area.h),
                ..current
            };
            place(rounded(clamped(frame, area)), Anchor::TOP_LEADING, true)
        }
        WindowCommand::Center => {
            let (w, h) = (current.w.min(area.w), current.h.min(area.h));
            place(
                rounded(Anchor::CENTERED.place(w, h, area)),
                Anchor::CENTERED,
                true,
            )
        }
        WindowCommand::MakeLarger | WindowCommand::MakeSmaller => {
            let larger = command == WindowCommand::MakeLarger;
            place(resized(current, area, larger, host), Anchor::CENTERED, true)
        }
        WindowCommand::MoveLeft
        | WindowCommand::MoveRight
        | WindowCommand::MoveUp
        | WindowCommand::MoveDown
        | WindowCommand::MoveToLeftEdge
        | WindowCommand::MoveToRightEdge
        | WindowCommand::MoveToTopEdge
        | WindowCommand::MoveToBottomEdge => {
            // A window with no area pushed to an edge would sit on the boundary and change host.
            if input.window.is_empty() {
                return None;
            }
            place(shifted(current, area, command), Anchor::TOP_LEADING, false)
        }
        _ => None,
    }
}

/// Never let repeated shrinking collapse a window to nothing.
fn minimum_size(canvas: FRect, screen: &Screen) -> (f64, f64) {
    (
        canvas
            .w
            .min(scaled(MINIMUM_SIZE.0, screen).max(canvas.w * MINIMUM_FRACTION)),
        canvas
            .h
            .min(scaled(MINIMUM_SIZE.1, screen).max(canvas.h * MINIMUM_FRACTION)),
    )
}

/// Even, so each edge moves a whole pixel and Larger / Smaller stay exactly invertible.
fn even_step(dimension: f64) -> f64 {
    ((dimension * STEP_FRACTION / 2.0 + 0.5).floor() * 2.0).max(2.0)
}

/// About the centre, by a fraction of the screen rather than of the window.
fn resized(frame: FRect, canvas: FRect, larger: bool, screen: &Screen) -> Rect {
    let direction = if larger { 1.0 } else { -1.0 };
    let (min_w, min_h) = minimum_size(canvas, screen);
    let w = canvas
        .w
        .min(min_w.max(frame.w + direction * even_step(canvas.w)));
    let h = canvas
        .h
        .min(min_h.max(frame.h + direction * even_step(canvas.h)));
    let centred = FRect {
        x: frame.x - (w - frame.w) / 2.0,
        y: frame.y - (h - frame.h) / 2.0,
        w,
        h,
    };
    rounded(clamped(centred, canvas))
}

fn shifted(frame: FRect, canvas: FRect, command: WindowCommand) -> Rect {
    let dx = (canvas.w * STEP_FRACTION).round();
    let dy = (canvas.h * STEP_FRACTION).round();
    let mut moved = frame;
    match command {
        WindowCommand::MoveLeft => moved.x -= dx,
        WindowCommand::MoveRight => moved.x += dx,
        WindowCommand::MoveUp => moved.y -= dy,
        WindowCommand::MoveDown => moved.y += dy,
        WindowCommand::MoveToLeftEdge => moved.x = canvas.x,
        WindowCommand::MoveToRightEdge => moved.x = canvas.x + canvas.w - frame.w,
        WindowCommand::MoveToTopEdge => moved.y = canvas.y,
        WindowCommand::MoveToBottomEdge => moved.y = canvas.y + canvas.h - frame.h,
        _ => {}
    }
    rounded(clamped(moved, canvas))
}

// MARK: - Screens

/// The display a window lives on: most overlapping area wins, else the one holding its centre.
pub fn screen_containing(frame: Rect, screens: &[Screen]) -> Option<&Screen> {
    let best = screens
        .iter()
        .map(|screen| (screen, screen.monitor.overlap_area(&frame)))
        .fold(None::<(&Screen, i64)>, |best, (screen, area)| match best {
            Some((_, top)) if top >= area => best,
            _ => Some((screen, area)),
        });
    if let Some((screen, area)) = best
        && area > 0
    {
        return Some(screen);
    }
    let (x, y) = (
        (f64::from(frame.left) + f64::from(frame.right)) / 2.0,
        (f64::from(frame.top) + f64::from(frame.bottom)) / 2.0,
    );
    screens
        .iter()
        .find(|screen| screen.monitor.contains_point(x, y))
        .or(screens.first())
}

/// Left-to-right, then top-to-bottom: stable however `EnumDisplayMonitors` orders them.
pub fn ordered_screens(screens: &[Screen]) -> Vec<Screen> {
    let mut ordered = screens.to_vec();
    ordered.sort_by_key(|screen| (screen.monitor.left, screen.monitor.top));
    ordered
}

/// Where Next / Previous Display sends a window on `host`; `None` on one display, or past
/// either end with wrapping off.
fn display_destination(
    screens: &[Screen],
    host: &Screen,
    next: bool,
    wraps: bool,
) -> Option<Screen> {
    let ordered = ordered_screens(screens);
    let index = ordered.iter().position(|screen| screen.id == host.id)?;
    if ordered.len() < 2 {
        return None;
    }
    let target = index as i64 + if next { 1 } else { -1 };
    if !wraps && (target < 0 || target >= ordered.len() as i64) {
        return None;
    }
    Some(ordered[wrapped(target, ordered.len())])
}

fn display_placement(input: &PlacementInput, host: &Screen) -> Option<Placement> {
    let next = input.command == WindowCommand::NextDisplay;
    let destination = display_destination(input.screens, host, next, input.wrap_displays)?;
    let move_input = DisplayMove {
        gap: input.gap,
        last_tile: input.last_tile,
        keep_proportions: input.keep_proportions,
    };
    Some(Placement {
        frame: moved(input.window, host, &destination, &move_input),
        screen: destination.id,
        anchor: Anchor::CENTERED,
        resizes: true,
        tile: None,
    })
}

struct DisplayMove {
    gap: i32,
    last_tile: Option<WindowCommand>,
    keep_proportions: bool,
}

/// `frame` carried from `from` to `to`: the same tile, the same canvas fractions, or (with Keep
/// proportions off) the same logical size and offset, each display applying its own gap.
fn moved(frame: Rect, from: &Screen, to: &Screen, how: &DisplayMove) -> Rect {
    let window = FRect::of(frame);
    let target_gap = screen_gap(how.gap, to);
    let source = FRect::of(canvas(from.work, screen_gap(how.gap, from)));
    let target = FRect::of(canvas(to.work, target_gap));
    let bounds = FRect::of(to.work);
    if !how.keep_proportions {
        // Logical pixels are what the user sees, so a move across DPIs keeps the apparent size.
        let ratio = to.scale() / from.scale();
        let kept = FRect {
            x: target.x + (window.x - source.x) * ratio,
            y: target.y + (window.y - source.y) * ratio,
            w: bounds.w.min(window.w * ratio),
            h: bounds.h.min(window.h * ratio),
        };
        return rounded(clamped(kept, bounds));
    }
    // Exactness beats proportion: an untouched tile re-derives instead of being scaled.
    if let Some(last) = how.last_tile
        && let Some(base) = tile_fractions(last)
    {
        return tile(to.work, oriented(base, last, to), target_gap);
    }
    if source.w <= 0.0 || source.h <= 0.0 {
        return frame;
    }
    let scaled = FRect {
        x: target.x + (window.x - source.x) / source.w * target.w,
        y: target.y + (window.y - source.y) / source.h * target.h,
        w: bounds.w.min(window.w / source.w * target.w),
        h: bounds.h.min(window.h / source.h * target.h),
    };
    rounded(clamped(scaled, bounds))
}

// MARK: - Restore

fn restore_placement(input: &PlacementInput) -> Option<Placement> {
    let restore = input.restore_frame?;
    let host = screen_containing(restore, input.screens)?;
    let minimum = round_px(scaled(RESTORE_MIN_VISIBLE, host));
    // A restore point stranded off every display comes back centred, not unreachable.
    let stranded = host
        .work
        .intersection(&restore)
        .is_none_or(|overlap| overlap.width() < minimum || overlap.height() < minimum);
    let frame = if stranded {
        let work = FRect::of(host.work);
        let size = FRect::of(restore);
        rounded(clamped(Anchor::CENTERED.place(size.w, size.h, work), work))
    } else {
        restore
    };
    Some(Placement {
        frame,
        screen: host.id,
        anchor: Anchor::CENTERED,
        resizes: true,
        tile: None,
    })
}

// MARK: - Tiles

/// A tile as fractional bounds of the work area.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fractions {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    anchor: Anchor,
}

impl Fractions {
    const fn new(x0: f64, x1: f64, y0: f64, y1: f64, anchor: Anchor) -> Self {
        Self {
            x0,
            x1,
            y0,
            y1,
            anchor,
        }
    }

    fn transposed(self) -> Self {
        Self::new(self.y0, self.y1, self.x0, self.x1, self.anchor.transposed())
    }
}

const fn anchor(horizontal: AnchorAxis, vertical: AnchorAxis) -> Anchor {
    Anchor {
        horizontal,
        vertical,
    }
}

/// Named by order rather than by side, so a portrait display stacks them top to bottom.
fn follows_long_side(command: WindowCommand) -> bool {
    matches!(
        command,
        WindowCommand::FirstThreeFourths
            | WindowCommand::LastThreeFourths
            | WindowCommand::FirstThird
            | WindowCommand::CenterThird
            | WindowCommand::LastThird
            | WindowCommand::FirstTwoThirds
            | WindowCommand::LastTwoThirds
            | WindowCommand::CenterHalf
            | WindowCommand::CenterTwoThirds
    )
}

/// Reads `rcMonitor`, so a side or bottom taskbar never decides the orientation.
fn oriented(fractions: Fractions, command: WindowCommand, screen: &Screen) -> Fractions {
    if screen.is_portrait() && follows_long_side(command) {
        fractions.transposed()
    } else {
        fractions
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HalfAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HalfEdge {
    Leading,
    Trailing,
}

/// The (axis, edge) pair that makes the size and display cycles one expression for all four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Half {
    axis: HalfAxis,
    edge: HalfEdge,
}

impl Half {
    fn of(command: WindowCommand) -> Option<Half> {
        let (axis, edge) = match command {
            WindowCommand::LeftHalf => (HalfAxis::Horizontal, HalfEdge::Leading),
            WindowCommand::RightHalf => (HalfAxis::Horizontal, HalfEdge::Trailing),
            WindowCommand::TopHalf => (HalfAxis::Vertical, HalfEdge::Leading),
            WindowCommand::BottomHalf => (HalfAxis::Vertical, HalfEdge::Trailing),
            _ => return None,
        };
        Some(Half { axis, edge })
    }

    /// Bounds covering `fraction` of the screen along the axis, pinned to the edge.
    fn fractions(self, fraction: f64) -> Fractions {
        let leads = self.edge == HalfEdge::Leading;
        let (start, end) = if leads {
            (0.0, fraction)
        } else {
            (1.0 - fraction, 1.0)
        };
        let along = if leads {
            AnchorAxis::Min
        } else {
            AnchorAxis::Max
        };
        match self.axis {
            HalfAxis::Horizontal => {
                Fractions::new(start, end, 0.0, 1.0, anchor(along, AnchorAxis::Min))
            }
            HalfAxis::Vertical => {
                Fractions::new(0.0, 1.0, start, end, anchor(AnchorAxis::Min, along))
            }
        }
    }
}

/// Presses before a chain wraps; 1 means this command doesn't cycle at all.
fn cycle_length(command: WindowCommand, screen_count: usize, cycle: CycleMode) -> usize {
    if !command.cycles_on_repeat() {
        return 1;
    }
    match cycle {
        CycleMode::Off => 1,
        CycleMode::Sizes => SIZE_CYCLE.len(),
        // Only an edge half has a strip slot; one display is a no-op, not an in-place flip.
        CycleMode::Displays => {
            if screen_count > 1 && Half::of(command).is_some() {
                screen_count * 2
            } else {
                1
            }
        }
    }
}

/// A half's slot this press: its own edge on the host, or one walked along the display strip.
fn half_placement(input: &PlacementInput, half: Half, host: &Screen, step: usize) -> Placement {
    if input.cycle != CycleMode::Displays {
        return tile_placement(half.fractions(SIZE_CYCLE[step]), host, input.gap);
    }
    let strip = ordered_screens(input.screens);
    // Mid-chain the window sits on another display, so counting from it would overshoot.
    let origin = input
        .origin_screen
        .and_then(|id| strip.iter().position(|screen| screen.id == id))
        .or_else(|| strip.iter().position(|screen| screen.id == host.id));
    let Some(origin) = origin.filter(|_| strip.len() > 1) else {
        return tile_placement(half.fractions(0.5), host, input.gap);
    };
    // Left and Top walk backwards, so one shortcut sweeps the whole desktop in one direction.
    let leads = half.edge == HalfEdge::Leading;
    let start = origin as i64 * 2 + i64::from(!leads);
    let walked = if leads {
        start - step as i64
    } else {
        start + step as i64
    };
    let slot = wrapped(walked, strip.len() * 2);
    let edge = if slot.is_multiple_of(2) {
        HalfEdge::Leading
    } else {
        HalfEdge::Trailing
    };
    tile_placement(
        Half {
            axis: half.axis,
            edge,
        }
        .fractions(0.5),
        &strip[slot / 2],
        input.gap,
    )
}

fn tile_placement(fractions: Fractions, screen: &Screen, gap: i32) -> Placement {
    Placement {
        frame: tile(screen.work, fractions, screen_gap(gap, screen)),
        screen: screen.id,
        anchor: fractions.anchor,
        resizes: true,
        tile: None,
    }
}

fn centered_fractions(width: f64) -> Fractions {
    Fractions::new(
        (1.0 - width) / 2.0,
        (1.0 + width) / 2.0,
        0.0,
        1.0,
        anchor(AnchorAxis::Center, AnchorAxis::Min),
    )
}

/// Fractional bounds of a tile command at its base position, or `None` if it isn't one.
fn tile_fractions(command: WindowCommand) -> Option<Fractions> {
    use AnchorAxis::{Center, Max, Min};
    if let Some(half) = Half::of(command) {
        return Some(half.fractions(0.5));
    }
    let fractions = match command {
        WindowCommand::TopLeftQuarter => Fractions::new(0.0, 0.5, 0.0, 0.5, anchor(Min, Min)),
        WindowCommand::TopRightQuarter => Fractions::new(0.5, 1.0, 0.0, 0.5, anchor(Max, Min)),
        WindowCommand::BottomLeftQuarter => Fractions::new(0.0, 0.5, 0.5, 1.0, anchor(Min, Max)),
        WindowCommand::BottomRightQuarter => Fractions::new(0.5, 1.0, 0.5, 1.0, anchor(Max, Max)),
        WindowCommand::FirstThreeFourths => Fractions::new(0.0, 0.75, 0.0, 1.0, anchor(Min, Min)),
        WindowCommand::LastThreeFourths => Fractions::new(0.25, 1.0, 0.0, 1.0, anchor(Max, Min)),
        WindowCommand::FirstThird => Fractions::new(0.0, ONE_THIRD, 0.0, 1.0, anchor(Min, Min)),
        WindowCommand::CenterThird => {
            Fractions::new(ONE_THIRD, TWO_THIRDS, 0.0, 1.0, anchor(Center, Min))
        }
        WindowCommand::LastThird => Fractions::new(TWO_THIRDS, 1.0, 0.0, 1.0, anchor(Max, Min)),
        WindowCommand::FirstTwoThirds => {
            Fractions::new(0.0, TWO_THIRDS, 0.0, 1.0, anchor(Min, Min))
        }
        WindowCommand::LastTwoThirds => Fractions::new(ONE_THIRD, 1.0, 0.0, 1.0, anchor(Max, Min)),
        // Half the screen's area, so it reads as the family sibling of Center Third.
        WindowCommand::CenterHalf => centered_fractions(0.5),
        WindowCommand::CenterTwoThirds => Fractions::new(
            ONE_THIRD / 2.0,
            1.0 - ONE_THIRD / 2.0,
            0.0,
            1.0,
            anchor(Center, Min),
        ),
        _ => return None,
    };
    Some(fractions)
}

/// Whether the command lands on the fractional grid, which a display move can re-derive.
fn is_tile(command: WindowCommand) -> bool {
    tile_fractions(command).is_some()
}

/// A tile from fractional bounds of `visible`: a screen-boundary edge takes the full gap and an
/// interior edge half, so neighbours leave exactly `gap` between them with no special cases.
fn tile(visible: Rect, fractions: Fractions, gap: f64) -> Rect {
    let area = FRect::of(visible);
    let inset = |at_boundary: bool| if at_boundary { gap } else { gap / 2.0 };
    let left = area.x + fractions.x0 * area.w + inset(fractions.x0 <= 0.0);
    let right = area.x + fractions.x1 * area.w - inset(fractions.x1 >= 1.0);
    let top = area.y + fractions.y0 * area.h + inset(fractions.y0 <= 0.0);
    let bottom = area.y + fractions.y1 * area.h - inset(fractions.y1 >= 1.0);
    rounded(FRect {
        x: left,
        y: top,
        w: (right - left).max(1.0),
        h: (bottom - top).max(1.0),
    })
}

// MARK: - Action memory

/// A window as the effect layer reads it, or as a write left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    /// Visible frame; the work area while maximized.
    pub frame: Rect,
    pub screen: isize,
    pub maximized: bool,
}

/// What [`ActionMemory`] remembers about one window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MemoryRecord {
    /// Where the window was before Tinycast first touched it.
    restore_frame: Rect,
    /// Restore re-maximizes after placing `restore_frame`.
    restore_maximized: bool,
    /// Where we *observed* it after our last write, never what we asked for.
    applied_frame: Rect,
    /// We left it maximized, so its maximized state still counts as untouched.
    applied_maximized: bool,
    command: Option<WindowCommand>,
    tile: Option<WindowCommand>,
    step: usize,
    /// Where it landed; a press from any other display starts a new chain.
    screen: isize,
    origin_screen: isize,
    /// F11 was sent: the next drift is the app going fullscreen, not the user moving it.
    drift_expected: bool,
}

/// One press's cycle step and restore point, resolved before any write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Cycle position, fed straight into [`PlacementInput::step`].
    pub step: usize,
    /// The display the chain started on, which the display cycle counts `step` from.
    pub origin_screen: isize,
    pub restore_frame: Rect,
    pub restore_maximized: bool,
    /// False on first sight: there is nothing to go back to, so Restore must do nothing.
    pub can_restore: bool,
    /// Set only while the window sits where a tile, or a display move of one, left it.
    pub last_tile: Option<WindowCommand>,
    /// The restore point was taken on this press (first sight, or the user moved the window).
    pub captured: bool,
}

/// Per-window cycle position and restore point, keyed by raw `HWND`. A reused handle is caught
/// by its frame: a stranger window will not sit exactly where we left the old one.
#[derive(Debug)]
pub struct ActionMemory {
    capacity: usize,
    records: HashMap<isize, MemoryRecord>,
    /// Least-recently-used first.
    order: Vec<isize>,
}

impl ActionMemory {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            records: HashMap::new(),
            order: Vec::new(),
        }
    }

    /// Resolves the cycle step and restore point; [`ActionMemory::commit`] records what landed.
    pub fn decide(
        &self,
        key: isize,
        command: Option<WindowCommand>,
        now: Observation,
        cycle_length: usize,
        tolerance: i32,
    ) -> Decision {
        let fresh = |can_restore: bool| Decision {
            step: 0,
            origin_screen: now.screen,
            restore_frame: now.frame,
            restore_maximized: now.maximized,
            can_restore,
            last_tile: None,
            captured: true,
        };
        // First sight: capture where it was, so Restore works for a never-moved window.
        let Some(record) = self.records.get(&key) else {
            return fresh(false);
        };
        // Against the observed frame, never the requested one: Terminal snaps to whole cells.
        let untouched = if now.maximized {
            record.applied_maximized
        } else {
            now.frame.approx_eq(&record.applied_frame, tolerance)
        };
        if !untouched {
            if !record.drift_expected {
                return fresh(true);
            }
            return Decision {
                captured: false,
                restore_frame: record.restore_frame,
                restore_maximized: record.restore_maximized,
                ..fresh(true)
            };
        }
        let continues = cycle_length > 1
            && command.is_some()
            && command == record.command
            && now.screen == record.screen;
        Decision {
            step: if continues {
                (record.step + 1) % cycle_length
            } else {
                0
            },
            origin_screen: if continues {
                record.origin_screen
            } else {
                now.screen
            },
            restore_frame: record.restore_frame,
            restore_maximized: record.restore_maximized,
            can_restore: true,
            last_tile: record.tile,
            captured: false,
        }
    }

    /// Records what actually landed; `applied.frame` must be read back from the window.
    pub fn commit(
        &mut self,
        key: isize,
        command: Option<WindowCommand>,
        tile: Option<WindowCommand>,
        decision: &Decision,
        applied: Observation,
    ) {
        self.records.insert(
            key,
            MemoryRecord {
                restore_frame: decision.restore_frame,
                restore_maximized: decision.restore_maximized,
                applied_frame: applied.frame,
                applied_maximized: applied.maximized,
                command,
                tile,
                step: decision.step,
                screen: applied.screen,
                origin_screen: decision.origin_screen,
                drift_expected: false,
            },
        );
        self.order.retain(|other| *other != key);
        self.order.push(key);
        while self.order.len() > self.capacity {
            let oldest = self.order.remove(0);
            self.records.remove(&oldest);
        }
    }

    /// Breaks the chain but keeps the restore point across the app's own fullscreen resize.
    pub fn expect_drift(&mut self, key: isize) {
        if let Some(record) = self.records.get_mut(&key) {
            record.command = None;
            record.step = 0;
            record.origin_screen = record.screen;
            record.drift_expected = true;
        }
    }

    pub fn forget(&mut self, key: isize) {
        if self.records.remove(&key).is_some() {
            self.order.retain(|other| *other != key);
        }
    }

    /// Drops every window `keep` rejects, such as one that no longer exists.
    pub fn retain(&mut self, mut keep: impl FnMut(isize) -> bool) {
        self.records.retain(|key, _| keep(*key));
        let records = &self.records;
        self.order.retain(|key| records.contains_key(key));
    }
}

// MARK: - Effect layer

/// Whether a command visibly changed anything; refusals are `Err` instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    /// Nothing to do: already there, nowhere to go, or nothing to restore.
    Unchanged,
}

/// `dwExtraInfo` on every key this module synthesizes, so a low-level keyboard hook can skip them.
pub const SYNTHETIC_INPUT_TAG: usize = 0x5443_574D;

const MEMORY_CAPACITY: usize = 64;
/// Logical pixels of subpixel drift that still count as "where we left it".
const DRIFT_TOLERANCE: f64 = 2.0;

const NO_WINDOW: &str = "No window is in front to act on.";
const NO_DISPLAYS: &str = "Windows reported no displays.";
const WINDOW_GONE: &str = "That window no longer exists.";
const FIXED_SIZE: &str = "This window has a fixed size, so it can't be resized.";

/// Applies window commands to other apps' windows and remembers what it did to each.
#[derive(Debug)]
pub struct WindowManager {
    memory: ActionMemory,
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

/// The window one press acts on, read once.
struct Target<'a> {
    window: win::Window,
    key: isize,
    screens: &'a [Screen],
    host: Screen,
    /// Visible frame, or the work area while maximized.
    current: Rect,
    maximized: bool,
    resizable: bool,
    tolerance: i32,
}

impl Target<'_> {
    fn observed(&self) -> Observation {
        Observation {
            frame: self.current,
            screen: self.host.id,
            maximized: self.maximized,
        }
    }

    fn input(
        &self,
        command: WindowCommand,
        decision: &Decision,
        opts: &WmOptions,
    ) -> PlacementInput<'_> {
        PlacementInput {
            command,
            window: self.current,
            screens: self.screens,
            host: Some(self.host.id),
            gap: opts.gap,
            step: decision.step as i64,
            cycle: opts.cycle,
            origin_screen: Some(decision.origin_screen),
            restore_frame: decision.can_restore.then_some(decision.restore_frame),
            last_tile: decision.last_tile,
            wrap_displays: opts.wrap_displays,
            keep_proportions: opts.keep_proportions,
        }
    }
}

impl WindowManager {
    pub fn new() -> Self {
        Self {
            memory: ActionMemory::new(MEMORY_CAPACITY),
        }
    }

    /// Runs `cmd` on `hwnd`, a raw `HWND` (the window in front before the launcher appeared).
    /// The desktop commands ignore it. `Err` carries a message fit to show the user.
    pub fn perform(
        &mut self,
        cmd: WindowCommand,
        hwnd: isize,
        opts: &WmOptions,
    ) -> Result<(), String> {
        self.perform_reporting(cmd, hwnd, opts).map(|_| ())
    }

    /// [`WindowManager::perform`], also saying whether anything changed.
    pub fn perform_reporting(
        &mut self,
        cmd: WindowCommand,
        hwnd: isize,
        opts: &WmOptions,
    ) -> Result<Outcome, String> {
        if cmd.kind() == CommandKind::Desktop {
            win::switch_desktop(cmd == WindowCommand::NextDesktop)?;
            return Ok(Outcome::Changed);
        }
        let window = win::Window::validated(hwnd)?;
        self.memory.retain(win::exists);
        match cmd.kind() {
            CommandKind::Minimize => Ok(if window.minimize() {
                Outcome::Changed
            } else {
                Outcome::Unchanged
            }),
            CommandKind::Fullscreen => {
                window.toggle_fullscreen()?;
                self.memory.expect_drift(window.raw());
                Ok(Outcome::Changed)
            }
            CommandKind::Geometry | CommandKind::Restore => self.place(cmd, window, opts),
            CommandKind::Desktop => unreachable!("handled before resolving a window"),
        }
    }

    /// Drops what is remembered about a window, e.g. when it is destroyed.
    #[allow(dead_code)] // Optional: handles are pruned lazily on every command anyway.
    pub fn forget(&mut self, hwnd: isize) {
        self.memory.forget(hwnd);
    }

    fn place(
        &mut self,
        cmd: WindowCommand,
        window: win::Window,
        opts: &WmOptions,
    ) -> Result<Outcome, String> {
        let screens = win::monitors();
        if screens.is_empty() {
            return Err(NO_DISPLAYS.into());
        }
        if window.is_minimized() {
            window.show(win::Show::Restore);
            if window.is_minimized() {
                return Err("That window won't come back from the taskbar.".into());
            }
        }
        let maximized = window.is_maximized();
        let visible = window.visible_frame().ok_or(WINDOW_GONE)?;
        let monitor = window.monitor();
        let host = *screens
            .iter()
            .find(|screen| screen.id == monitor)
            .or_else(|| screen_containing(visible, &screens))
            .ok_or(NO_DISPLAYS)?;
        let target = Target {
            window,
            key: window.raw(),
            screens: &screens,
            host,
            current: if maximized { host.work } else { visible },
            maximized,
            resizable: window.is_resizable(),
            tolerance: round_px(scaled(DRIFT_TOLERANCE, &host)).max(2),
        };
        let cycle = cycle_length(cmd, screens.len(), opts.cycle);
        let decision = self.memory.decide(
            target.key,
            Some(cmd),
            target.observed(),
            cycle,
            target.tolerance,
        );
        if cmd == WindowCommand::Restore {
            return self.restore(&target, decision, opts);
        }
        self.place_geometry(cmd, &target, decision, opts)
    }

    fn place_geometry(
        &mut self,
        cmd: WindowCommand,
        target: &Target,
        mut decision: Decision,
        opts: &WmOptions,
    ) -> Result<Outcome, String> {
        // A maximized window already sits flush against every edge there is to nudge it to.
        if target.maximized && !cmd.resizes() {
            return Ok(Outcome::Unchanged);
        }
        if !target.resizable && !cmd.moves_fixed_size_windows() {
            return Err(FIXED_SIZE.into());
        }
        if cmd == WindowCommand::Maximize
            && screen_gap(opts.gap, &target.host) == 0.0
            && target.window.has_native_maximize()
        {
            return Ok(self.maximize_natively(target, &decision));
        }
        let Some(placed) = placement(&target.input(cmd, &decision, opts)) else {
            return Ok(Outcome::Unchanged);
        };

        let mut current = target.current;
        if target.maximized {
            target.window.show(win::Show::Restore);
            let normal = target.window.visible_frame().unwrap_or(current);
            // Leaving a maximize we didn't make: Restore re-maximizes, as upstream's fullscreen.
            if decision.captured {
                decision.restore_frame = normal;
                decision.restore_maximized = true;
            }
            if cmd.is_display_move() {
                return self.move_maximized(cmd, target, &decision, normal, placed.screen, opts);
            }
            current = normal;
        }
        let applied = self.write(
            target,
            &placed,
            current,
            placed.resizes && target.resizable,
            opts,
        )?;
        let landed = screen_containing(applied, target.screens).map_or(placed.screen, |s| s.id);
        let observed = Observation {
            frame: applied,
            screen: landed,
            maximized: false,
        };
        self.memory
            .commit(target.key, Some(cmd), placed.tile, &decision, observed);
        Ok(if applied != target.current || target.maximized {
            Outcome::Changed
        } else {
            Outcome::Unchanged
        })
    }

    /// Native maximize, which is what a gapless Maximize means on Windows.
    fn maximize_natively(&mut self, target: &Target, decision: &Decision) -> Outcome {
        if target.maximized {
            return Outcome::Unchanged;
        }
        target.window.show(win::Show::Maximize);
        // The windowed frame, as upstream records for fullscreen: un-maximizing lands back on it.
        let observed = Observation {
            frame: target.current,
            screen: target.host.id,
            maximized: target.window.is_maximized(),
        };
        self.memory.commit(
            target.key,
            Some(WindowCommand::Maximize),
            None,
            decision,
            observed,
        );
        Outcome::Changed
    }

    /// A maximized window stays maximized on the next display, its windowed frame carried along.
    fn move_maximized(
        &mut self,
        cmd: WindowCommand,
        target: &Target,
        decision: &Decision,
        normal: Rect,
        destination: isize,
        opts: &WmOptions,
    ) -> Result<Outcome, String> {
        let to = *target
            .screens
            .iter()
            .find(|s| s.id == destination)
            .ok_or(NO_DISPLAYS)?;
        let from = *screen_containing(normal, target.screens).unwrap_or(&target.host);
        let how = DisplayMove {
            gap: opts.gap,
            last_tile: None,
            keep_proportions: opts.keep_proportions,
        };
        let placed = Placement {
            frame: moved(normal, &from, &to, &how),
            screen: to.id,
            anchor: Anchor::CENTERED,
            resizes: true,
            tile: None,
        };
        let applied = self.write(target, &placed, normal, target.resizable, opts)?;
        target.window.show(win::Show::Maximize);
        let observed = Observation {
            frame: applied,
            screen: to.id,
            maximized: target.window.is_maximized(),
        };
        self.memory
            .commit(target.key, Some(cmd), None, decision, observed);
        Ok(Outcome::Changed)
    }

    fn restore(
        &mut self,
        target: &Target,
        decision: Decision,
        opts: &WmOptions,
    ) -> Result<Outcome, String> {
        // Restore is single-level and a no-op until a command has recorded a restore point.
        if !decision.can_restore || (decision.restore_maximized && target.maximized) {
            return Ok(Outcome::Unchanged);
        }
        let Some(placed) = placement(&target.input(WindowCommand::Restore, &decision, opts)) else {
            return Ok(Outcome::Unchanged);
        };
        let mut current = target.current;
        if target.maximized {
            target.window.show(win::Show::Restore);
            current = target.window.visible_frame().unwrap_or(current);
        }
        // The windowed frame lands first, so maximize picks its display and un-maximize returns.
        let applied = self.write(target, &placed, current, target.resizable, opts)?;
        let maximized = decision.restore_maximized && {
            target.window.show(win::Show::Maximize);
            target.window.is_maximized()
        };
        let landed = screen_containing(applied, target.screens).map_or(placed.screen, |s| s.id);
        let observed = Observation {
            frame: applied,
            screen: landed,
            maximized,
        };
        self.memory.commit(
            target.key,
            Some(WindowCommand::Restore),
            None,
            &decision,
            observed,
        );
        Ok(
            if applied != target.current || maximized != target.maximized {
                Outcome::Changed
            } else {
                Outcome::Unchanged
            },
        )
    }

    /// Lands `placed` and returns the visible frame read back afterwards.
    fn write(
        &self,
        target: &Target,
        placed: &Placement,
        current: Rect,
        can_resize: bool,
        opts: &WmOptions,
    ) -> Result<Rect, String> {
        let window = target.window;
        let canvas = target
            .screens
            .iter()
            .find(|screen| screen.id == placed.screen)
            .map(|screen| canvas(screen.work, screen_gap(opts.gap, screen)));
        let seat = |size: Rect| {
            let slot = FRect::of(placed.frame);
            let mut frame =
                placed
                    .anchor
                    .place(f64::from(size.width()), f64::from(size.height()), slot);
            if let Some(canvas) = canvas {
                frame = clamped(frame, FRect::of(canvas));
            }
            rounded(frame)
        };
        let dpi = window.dpi();
        if !can_resize {
            window.set_frame(seat(current), false)?;
            let mut actual = window.visible_frame().unwrap_or(current);
            // A per-monitor-aware app rescales itself on a new DPI, so seat its new size again.
            if window.dpi() != dpi {
                window.set_frame(seat(actual), false)?;
                actual = window.visible_frame().unwrap_or(actual);
            }
            return Ok(actual);
        }

        let goal = placed.frame;
        window.set_frame(goal, true)?;
        let mut actual = window.visible_frame().unwrap_or(goal);
        // Crossing a DPI boundary rescales the window and its invisible borders: land it again.
        if window.dpi() != dpi || !actual.approx_eq(&goal, 1) {
            window.set_frame(goal, true)?;
            actual = window.visible_frame().unwrap_or(actual);
        }
        // An app-imposed minimum: re-seat once per the anchor. No loop, which would jitter.
        if actual.width() > goal.width() + target.tolerance
            || actual.height() > goal.height() + target.tolerance
        {
            window.set_frame(seat(actual), false)?;
            actual = window.visible_frame().unwrap_or(actual);
        }
        Ok(actual)
    }
}

/// The window in front, resolved through its owners to the window the user thinks of as the app
/// (a dialog resolves to its main window), as `GA_ROOTOWNER` would, except that the walk stops
/// below a hidden owner such as a framework's parking window. 0 when there is none.
pub fn foreground_window() -> isize {
    win::foreground_root()
}

/// Every Win32 call the module makes, behind safe functions.
mod win {
    use super::{NO_WINDOW, Rect, SYNTHETIC_INPUT_TAG, Screen, WINDOW_GONE};
    use std::ffi::c_void;
    use std::thread::sleep;
    use std::time::Duration;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
        VIRTUAL_KEY, VK_DOWN, VK_F11, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
        VK_RCONTROL, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GW_OWNER, GWL_STYLE, GetAncestor, GetClassNameW, GetDesktopWindow,
        GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
        IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SHOW_WINDOW_CMD,
        SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SetForegroundWindow, SetWindowPos, ShowWindow, WINDOW_STYLE, WS_CAPTION, WS_CHILD,
        WS_MAXIMIZEBOX, WS_THICKFRAME,
    };
    use windows::core::BOOL;

    /// Top-level windows that are the shell itself; moving one would rearrange the desktop.
    const SHELL_CLASSES: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
    ];
    /// An unassigned key: tapping it keeps a released Win or Alt from opening Start or a menu bar.
    const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    const MODIFIERS: [VIRTUAL_KEY; 8] = [
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ];
    const EXTENDED_KEYS: [VIRTUAL_KEY; 8] = [
        VK_LWIN,
        VK_RWIN,
        VK_RCONTROL,
        VK_RMENU,
        VK_LEFT,
        VK_RIGHT,
        VK_UP,
        VK_DOWN,
    ];
    const FOCUS_POLLS: u32 = 25;
    const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(10);
    const ACCESS_DENIED: u32 = 0x8007_0005;
    const ELEVATED: &str =
        "Windows won't let Tinycast move this window; it may be running as administrator.";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Show {
        Restore,
        Maximize,
    }

    /// A validated top-level window. Never stored: the manager keeps raw handles only.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Window(HWND);

    fn handle(raw: isize) -> HWND {
        HWND(raw as *mut c_void)
    }

    fn rect(raw: RECT) -> Rect {
        Rect::new(raw.left, raw.top, raw.right, raw.bottom)
    }

    pub fn exists(raw: isize) -> bool {
        raw != 0 && unsafe { IsWindow(Some(handle(raw))) }.as_bool()
    }

    fn is_visible(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn is_cloaked(hwnd: HWND) -> bool {
        let mut cloaked = 0u32;
        let size = size_of::<u32>() as u32;
        let read =
            unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size) };
        read.is_ok() && cloaked != 0
    }

    fn style(hwnd: HWND) -> WINDOW_STYLE {
        WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32)
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buffer = [0u16; 256];
        let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
        String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0)])
    }

    fn is_shell(hwnd: HWND) -> bool {
        hwnd == unsafe { GetShellWindow() }
            || hwnd == unsafe { GetDesktopWindow() }
            || SHELL_CLASSES.contains(&class_name(hwnd).as_str())
    }

    fn window_rect(hwnd: HWND) -> Option<Rect> {
        let mut raw = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut raw) }
            .ok()
            .map(|()| rect(raw))
    }

    /// The top-level window, then up through visible owners, as described on `foreground_window`.
    fn root_owner(hwnd: HWND) -> HWND {
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let mut current = if root.is_invalid() { hwnd } else { root };
        for _ in 0..32 {
            match unsafe { GetWindow(current, GW_OWNER) } {
                Ok(owner) if !owner.is_invalid() && is_visible(owner) && !is_cloaked(owner) => {
                    current = owner;
                }
                _ => break,
            }
        }
        current
    }

    pub fn foreground_root() -> isize {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_invalid() {
            0
        } else {
            root_owner(foreground).0 as isize
        }
    }

    impl Window {
        pub fn validated(raw: isize) -> Result<Window, String> {
            if raw == 0 {
                return Err(NO_WINDOW.into());
            }
            if !exists(raw) {
                return Err(WINDOW_GONE.into());
            }
            let mut hwnd = handle(raw);
            if style(hwnd).contains(WS_CHILD) {
                hwnd = unsafe { GetAncestor(hwnd, GA_ROOT) };
            }
            if is_shell(hwnd) {
                return Err("The desktop and the taskbar can't be moved.".into());
            }
            if !is_visible(hwnd) || is_cloaked(hwnd) {
                return Err("That window is hidden.".into());
            }
            if unsafe { IsHungAppWindow(hwnd) }.as_bool() {
                return Err("That window isn't responding.".into());
            }
            Ok(Window(hwnd))
        }

        pub fn raw(self) -> isize {
            self.0.0 as isize
        }

        pub fn is_minimized(self) -> bool {
            unsafe { IsIconic(self.0) }.as_bool()
        }

        pub fn is_maximized(self) -> bool {
            unsafe { IsZoomed(self.0) }.as_bool()
        }

        pub fn is_resizable(self) -> bool {
            style(self.0).contains(WS_THICKFRAME)
        }

        /// A captionless window maximizes over the taskbar, so it gets a canvas fill instead.
        pub fn has_native_maximize(self) -> bool {
            let style = style(self.0);
            style.contains(WS_MAXIMIZEBOX) && style.contains(WS_CAPTION)
        }

        pub fn dpi(self) -> u32 {
            unsafe { GetDpiForWindow(self.0) }
        }

        pub fn monitor(self) -> isize {
            unsafe { MonitorFromWindow(self.0, MONITOR_DEFAULTTONEAREST) }.0 as isize
        }

        /// The frame the user sees, without Windows 10/11's invisible resize borders.
        pub fn visible_frame(self) -> Option<Rect> {
            let mut raw = RECT::default();
            let size = size_of::<RECT>() as u32;
            let read = unsafe {
                DwmGetWindowAttribute(
                    self.0,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut raw).cast(),
                    size,
                )
            };
            match read {
                Ok(()) if raw.right > raw.left && raw.bottom > raw.top => Some(rect(raw)),
                _ => window_rect(self.0),
            }
        }

        pub fn show(self, how: Show) {
            let command: SHOW_WINDOW_CMD = match how {
                Show::Restore => SW_RESTORE,
                Show::Maximize => SW_MAXIMIZE,
            };
            // The return value is the previous visibility, not success.
            let _ = unsafe { ShowWindow(self.0, command) };
        }

        pub fn minimize(self) -> bool {
            if self.is_minimized() {
                return false;
            }
            let _ = unsafe { ShowWindow(self.0, SW_MINIMIZE) };
            true
        }

        /// Places the *visible* frame on `target`, compensating for the invisible borders as
        /// measured right now: they differ per DPI, so a cross-monitor move measures again.
        pub fn set_frame(self, target: Rect, resize: bool) -> Result<(), String> {
            let outer = window_rect(self.0).ok_or(WINDOW_GONE)?;
            let visible = self.visible_frame().unwrap_or(outer);
            let left = (visible.left - outer.left).max(0);
            let top = (visible.top - outer.top).max(0);
            let right = (outer.right - visible.right).max(0);
            let bottom = (outer.bottom - visible.bottom).max(0);
            let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
            if !resize {
                flags |= SWP_NOSIZE;
            }
            let moved = unsafe {
                SetWindowPos(
                    self.0,
                    None,
                    target.left - left,
                    target.top - top,
                    target.width() + left + right,
                    target.height() + top + bottom,
                    flags,
                )
            };
            moved.map_err(|error| {
                if error.code().0 as u32 == ACCESS_DENIED {
                    ELEVATED.to_string()
                } else {
                    format!("Windows couldn't move the window: {}", error.message())
                }
            })
        }

        /// Best effort: F11 is the convention for browsers, Explorer and most media apps, but a
        /// window that doesn't handle it ignores it, and nothing confirms the switch.
        pub fn toggle_fullscreen(self) -> Result<(), String> {
            if self.is_minimized() {
                self.show(Show::Restore);
            }
            if !self.focus() {
                return Err("Couldn't bring that window to the front to send it F11.".into());
            }
            send_chord(&[VK_F11])
        }

        fn is_foreground(self) -> bool {
            let foreground = unsafe { GetForegroundWindow() };
            foreground == self.0 || (!foreground.is_invalid() && root_owner(foreground) == self.0)
        }

        fn focus(self) -> bool {
            if self.is_foreground() {
                return true;
            }
            if !unsafe { SetForegroundWindow(self.0) }.as_bool() {
                // The last process to send input may take the foreground; a no-op key earns that.
                let _ = send(&[key(MASK_KEY, false), key(MASK_KEY, true)]);
                let _ = unsafe { SetForegroundWindow(self.0) };
            }
            for _ in 0..FOCUS_POLLS {
                if self.is_foreground() {
                    return true;
                }
                sleep(FOCUS_POLL_INTERVAL);
            }
            false
        }
    }

    unsafe extern "system" fn collect_monitor(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        screens: LPARAM,
    ) -> BOOL {
        // SAFETY: `monitors` passes its own `&mut Vec<Screen>`, which outlives the enumeration.
        let screens = unsafe { &mut *(screens.0 as *mut Vec<Screen>) };
        if let Some(screen) = screen_of(monitor) {
            screens.push(screen);
        }
        TRUE
    }

    fn screen_of(monitor: HMONITOR) -> Option<Screen> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return None;
        }
        let (mut dpi, mut unused) = (0u32, 0u32);
        let dpi =
            match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) } {
                Ok(()) if dpi > 0 => dpi,
                _ => 96,
            };
        Some(Screen {
            id: monitor.0 as isize,
            monitor: rect(info.rcMonitor),
            work: rect(info.rcWork),
            dpi,
        })
    }

    /// Every monitor, snapshotted once per command: hotplug can change them between calls.
    pub fn monitors() -> Vec<Screen> {
        let mut screens: Vec<Screen> = Vec::new();
        let data = LPARAM(&raw mut screens as isize);
        // A partial enumeration still yields the monitors it reached.
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), data) };
        screens
    }

    fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if EXTENDED_KEYS.contains(&vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: u16::try_from(scan).unwrap_or(0),
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: SYNTHETIC_INPUT_TAG,
                },
            },
        }
    }

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err("Windows blocked the synthetic keystroke.".into())
        }
    }

    fn is_down(vk: VIRTUAL_KEY) -> bool {
        (unsafe { GetAsyncKeyState(i32::from(vk.0)) }) < 0
    }

    /// Presses `chord` in order and releases it in reverse, in one `SendInput` so no physical
    /// key can interleave. Modifiers still held from the hotkey are released first and never
    /// pressed again: re-pressing one the user lets go of meanwhile would leave it stuck.
    fn send_chord(chord: &[VIRTUAL_KEY]) -> Result<(), String> {
        let held: Vec<VIRTUAL_KEY> = MODIFIERS.into_iter().filter(|vk| is_down(*vk)).collect();
        let mut inputs = Vec::with_capacity(held.len() + chord.len() * 2 + 2);
        if held
            .iter()
            .any(|vk| [VK_LWIN, VK_RWIN, VK_LMENU, VK_RMENU].contains(vk))
        {
            inputs.extend([key(MASK_KEY, false), key(MASK_KEY, true)]);
        }
        inputs.extend(held.iter().map(|vk| key(*vk, true)));
        inputs.extend(chord.iter().map(|vk| key(*vk, false)));
        inputs.extend(chord.iter().rev().map(|vk| key(*vk, true)));
        send(&inputs)
    }

    /// Ctrl+Win+Left/Right, the shell's own virtual-desktop shortcut.
    pub fn switch_desktop(next: bool) -> Result<(), String> {
        send_chord(&[VK_LCONTROL, VK_LWIN, if next { VK_RIGHT } else { VK_LEFT }])
    }
}

// MARK: - Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const MAIN: Screen = Screen {
        id: 1,
        monitor: Rect::new(0, 0, 1440, 900),
        work: Rect::new(0, 0, 1440, 900),
        dpi: 96,
    };

    fn screen(id: isize, monitor: Rect, work: Rect, dpi: u32) -> Screen {
        Screen {
            id,
            monitor,
            work,
            dpi,
        }
    }

    fn flat(id: isize, left: i32, top: i32, width: i32, height: i32) -> Screen {
        let rect = Rect::new(left, top, left + width, top + height);
        screen(id, rect, rect, 96)
    }

    fn xywh(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(x, y, x + w, y + h)
    }

    const WINDOW: Rect = Rect::new(100, 100, 700, 500);

    fn input<'a>(command: WindowCommand, screens: &'a [Screen]) -> PlacementInput<'a> {
        PlacementInput {
            command,
            window: WINDOW,
            screens,
            host: None,
            gap: 0,
            step: 0,
            cycle: CycleMode::Off,
            origin_screen: None,
            restore_frame: None,
            last_tile: None,
            wrap_displays: true,
            keep_proportions: true,
        }
    }

    fn frame_on(command: WindowCommand, on: Screen) -> Rect {
        placement(&input(command, &[on])).unwrap().frame
    }

    fn frame(command: WindowCommand) -> Rect {
        frame_on(command, MAIN)
    }

    fn with<'a>(
        command: WindowCommand,
        screens: &'a [Screen],
        edit: impl FnOnce(&mut PlacementInput<'a>),
    ) -> Option<Placement> {
        let mut built = input(command, screens);
        edit(&mut built);
        placement(&built)
    }

    fn union(a: Rect, b: Rect) -> Rect {
        Rect::new(
            a.left.min(b.left),
            a.top.min(b.top),
            a.right.max(b.right),
            a.bottom.max(b.bottom),
        )
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.intersection(&b).is_some()
    }

    /// Presses like `WindowManager`: each press starts from where the last one landed.
    fn presses(
        command: WindowCommand,
        count: usize,
        from: Rect,
        screens: &[Screen],
        cycle: CycleMode,
    ) -> Vec<Placement> {
        let mut memory = ActionMemory::new(64);
        let mut current = from;
        let mut landed = Vec::new();
        for _ in 0..count {
            let host = screen_containing(current, screens).unwrap().id;
            let now = Observation {
                frame: current,
                screen: host,
                maximized: false,
            };
            let length = cycle_length(command, screens.len(), cycle);
            let decision = memory.decide(1, Some(command), now, length, 2);
            let placed = with(command, screens, |i| {
                i.window = current;
                i.step = decision.step as i64;
                i.cycle = cycle;
                i.origin_screen = Some(decision.origin_screen);
                i.last_tile = decision.last_tile;
            })
            .unwrap();
            let applied = Observation {
                frame: placed.frame,
                screen: placed.screen,
                maximized: false,
            };
            memory.commit(1, Some(command), placed.tile, &decision, applied);
            current = placed.frame;
            landed.push(placed);
        }
        landed
    }

    /// Runs each command in order like `WindowManager`, with Keep proportions as each sets it.
    fn sequence(steps: &[(WindowCommand, bool)], from: Rect, screens: &[Screen]) -> Vec<Rect> {
        let mut memory = ActionMemory::new(64);
        let mut current = from;
        let mut landed = Vec::new();
        for &(command, keep) in steps {
            let host = screen_containing(current, screens).unwrap().id;
            let now = Observation {
                frame: current,
                screen: host,
                maximized: false,
            };
            let decision = memory.decide(1, Some(command), now, 1, 2);
            let placed = with(command, screens, |i| {
                i.window = current;
                i.last_tile = decision.last_tile;
                i.keep_proportions = keep;
                i.restore_frame = decision.can_restore.then_some(decision.restore_frame);
            })
            .unwrap();
            let applied = Observation {
                frame: placed.frame,
                screen: placed.screen,
                maximized: false,
            };
            memory.commit(1, Some(command), placed.tile, &decision, applied);
            current = placed.frame;
            landed.push(placed.frame);
        }
        landed
    }

    #[test]
    fn catalog_ids_titles_and_groups() {
        assert_eq!(WindowCommand::ALL.len(), 40);
        let ids: HashSet<_> = WindowCommand::ALL.iter().map(|c| c.id()).collect();
        assert_eq!(ids.len(), WindowCommand::ALL.len(), "ids are unique");
        for &command in WindowCommand::ALL {
            assert_eq!(WindowCommand::from_id(command.id()), Some(command));
            assert!(!command.title().is_empty());
            assert!(!command.keywords().is_empty());
            assert!(
                WindowCommand::GROUPS.contains(&command.group()),
                "{command:?}"
            );
        }
        assert_eq!(WindowCommand::from_id("nope"), None);
        assert_eq!(
            WindowCommand::from_id("next-display"),
            Some(WindowCommand::NextDisplay)
        );
        assert_eq!(WindowCommand::Restore.title(), "Restore Window");
        assert_eq!(WindowCommand::Minimize.title(), "Minimize Window");
        assert_eq!(WindowCommand::NextDesktop.id(), "next-desktop");

        // ALL partitions into GROUPS order, so a UI can split it without sorting.
        let mut seen = Vec::new();
        for command in WindowCommand::ALL {
            if seen.last() != Some(&command.group()) {
                assert!(
                    !seen.contains(&command.group()),
                    "{} is contiguous",
                    command.group()
                );
                seen.push(command.group());
            }
        }
        assert_eq!(seen, WindowCommand::GROUPS);
        let count = |group| {
            WindowCommand::ALL
                .iter()
                .filter(|c| c.group() == group)
                .count()
        };
        assert_eq!(
            [
                count("Halves"),
                count("Quarters"),
                count("Fourths"),
                count("Thirds"),
                count("Sizing")
            ],
            [4, 4, 2, 5, 12]
        );
        assert_eq!(
            [count("Moving"), count("Fullscreen"), count("Desktops")],
            [10, 1, 2]
        );

        for &mode in CycleMode::ALL {
            assert_eq!(CycleMode::from_id(mode.id()), Some(mode));
        }
        assert_eq!(CycleMode::default(), CycleMode::Off);
    }

    #[test]
    fn halves_and_quarters_cover_the_screen_exactly() {
        let work = MAIN.work;
        assert_eq!(frame(WindowCommand::LeftHalf), xywh(0, 0, 720, 900));
        assert_eq!(frame(WindowCommand::RightHalf), xywh(720, 0, 720, 900));
        // Top Half's top is the work area's top: y grows downwards on Windows too.
        assert_eq!(frame(WindowCommand::TopHalf), xywh(0, 0, 1440, 450));
        assert_eq!(frame(WindowCommand::BottomHalf), xywh(0, 450, 1440, 450));

        let quarters = [
            WindowCommand::TopLeftQuarter,
            WindowCommand::TopRightQuarter,
            WindowCommand::BottomLeftQuarter,
            WindowCommand::BottomRightQuarter,
        ]
        .map(frame);
        for (i, a) in quarters.iter().enumerate() {
            for b in &quarters[i + 1..] {
                assert!(!overlaps(*a, *b), "quarters never overlap");
            }
        }
        let area: i64 = quarters
            .iter()
            .map(|q| i64::from(q.width()) * i64::from(q.height()))
            .sum();
        assert_eq!(area, i64::from(work.width()) * i64::from(work.height()));
        assert_eq!(quarters.into_iter().reduce(union), Some(work));

        let fourths = frame(WindowCommand::FirstThreeFourths)
            .intersection(&frame(WindowCommand::LastThreeFourths));
        assert_eq!(
            fourths,
            Some(frame(WindowCommand::CenterHalf)),
            "the fourths overlap on the centre half"
        );
        assert_eq!(
            frame(WindowCommand::CenterTwoThirds),
            xywh(240, 0, 960, 900)
        );
    }

    #[test]
    fn thirds_of_odd_widths_have_no_seams_or_overlaps() {
        // 1366 is the tie case for fourths: a quarter of it lands exactly on .5.
        for width in [1441, 1000, 1367, 1366, 2561, 1919] {
            for left in [0, -width, 2560, -1919] {
                let on = flat(9, left, 37, width, 901);
                let [first, center, last] = [
                    WindowCommand::FirstThird,
                    WindowCommand::CenterThird,
                    WindowCommand::LastThird,
                ]
                .map(|c| frame_on(c, on));
                assert_eq!(
                    first.right, center.left,
                    "{width}@{left}: first/center share an edge"
                );
                assert_eq!(
                    center.right, last.left,
                    "{width}@{left}: center/last share an edge"
                );
                assert_eq!(
                    union(union(first, center), last),
                    on.work,
                    "{width}@{left}: cover"
                );
                assert!(first.width().abs_diff(last.width()) <= 1);

                let left_half = frame_on(WindowCommand::LeftHalf, on);
                let right_half = frame_on(WindowCommand::RightHalf, on);
                assert_eq!(left_half.right, right_half.left);
                assert_eq!(union(left_half, right_half), on.work);
                assert!(left_half.width().abs_diff(right_half.width()) <= 1);

                let top = frame_on(WindowCommand::TopHalf, on);
                assert_eq!(top.bottom, frame_on(WindowCommand::BottomHalf, on).top);

                let a = frame_on(WindowCommand::FirstThreeFourths, on);
                let b = frame_on(WindowCommand::LastThreeFourths, on);
                assert!(a.width().abs_diff(b.width()) <= 1);
                assert!((f64::from(a.width()) - f64::from(width) * 0.75).abs() <= 1.0);
                assert_eq!(union(a, b), on.work);

                // Rounding commutes with translation, so every display gets the same shapes.
                let origin = frame_on(WindowCommand::CenterThird, flat(9, 0, 37, width, 901));
                assert_eq!(center.left - left, origin.left);
                assert_eq!(center.width(), origin.width());
            }
        }
    }

    #[test]
    fn gap_is_full_at_the_screen_edge_and_split_between_tiles() {
        let gapped = |command, screens: &[Screen], gap| {
            with(command, screens, |i| i.gap = gap).unwrap().frame
        };
        let left = gapped(WindowCommand::LeftHalf, &[MAIN], 10);
        let right = gapped(WindowCommand::RightHalf, &[MAIN], 10);
        assert_eq!(left, Rect::new(10, 10, 715, 890));
        assert_eq!(right, Rect::new(725, 10, 1430, 890));
        assert_eq!(
            right.left - left.right,
            10,
            "neighbours leave exactly the gap"
        );

        let thirds = [
            WindowCommand::FirstThird,
            WindowCommand::CenterThird,
            WindowCommand::LastThird,
        ]
        .map(|c| gapped(c, &[MAIN], 7));
        assert_eq!(
            thirds[1].left - thirds[0].right,
            7,
            "odd gaps split cleanly"
        );
        assert_eq!(thirds[2].left - thirds[1].right, 7);
        assert_eq!((thirds[0].left, thirds[2].right), (7, 1433));

        let quarter = gapped(WindowCommand::BottomRightQuarter, &[MAIN], 10);
        assert_eq!(quarter, Rect::new(725, 455, 1430, 890));
        assert_eq!(
            gapped(WindowCommand::Maximize, &[MAIN], 10),
            Rect::new(10, 10, 1430, 890)
        );

        // A logical gap scales with the display: 8 px at 150% is 12 physical pixels.
        let hidpi = screen(2, xywh(0, 0, 2880, 1800), xywh(0, 48, 2880, 1752), 144);
        let l = gapped(WindowCommand::LeftHalf, &[hidpi], 8);
        let r = gapped(WindowCommand::RightHalf, &[hidpi], 8);
        assert_eq!((l.left, l.top, r.right, r.bottom), (12, 60, 2868, 1788));
        assert_eq!(r.left - l.right, 12);

        // Degenerate gaps are capped or ignored rather than producing slivers.
        assert_eq!(
            gapped(WindowCommand::LeftHalf, &[MAIN], -5),
            frame(WindowCommand::LeftHalf)
        );
        let huge = gapped(WindowCommand::Maximize, &[MAIN], 5000);
        assert_eq!(
            huge,
            Rect::new(90, 90, 1350, 810),
            "a gap is capped at a tenth of the short side"
        );
    }

    #[test]
    fn order_named_tiles_follow_a_portrait_monitors_long_side() {
        let portrait = flat(8, 0, 0, 900, 1440);
        let stacked = [
            (WindowCommand::FirstThird, xywh(0, 0, 900, 480)),
            (WindowCommand::CenterThird, xywh(0, 480, 900, 480)),
            (WindowCommand::LastThird, xywh(0, 960, 900, 480)),
            (WindowCommand::FirstTwoThirds, xywh(0, 0, 900, 960)),
            (WindowCommand::LastTwoThirds, xywh(0, 480, 900, 960)),
            (WindowCommand::CenterTwoThirds, xywh(0, 240, 900, 960)),
            (WindowCommand::CenterHalf, xywh(0, 360, 900, 720)),
            (WindowCommand::FirstThreeFourths, xywh(0, 0, 900, 1080)),
            (WindowCommand::LastThreeFourths, xywh(0, 360, 900, 1080)),
        ];
        for (command, expected) in stacked {
            assert_eq!(
                frame_on(command, portrait),
                expected,
                "{command:?} runs top to bottom"
            );
        }
        let last = placement(&input(WindowCommand::LastThird, &[portrait])).unwrap();
        assert_eq!(
            last.anchor,
            anchor(AnchorAxis::Min, AnchorAxis::Max),
            "pins its bottom edge"
        );

        assert_eq!(
            frame_on(WindowCommand::LeftHalf, portrait),
            xywh(0, 0, 450, 1440),
            "sides never turn"
        );
        let centre = |step| {
            with(WindowCommand::CenterHalf, &[portrait], |i| {
                i.step = step;
                i.cycle = CycleMode::Sizes;
            })
            .unwrap()
            .frame
        };
        assert_eq!(centre(1), frame_on(WindowCommand::CenterThird, portrait));
        assert_eq!(
            centre(2),
            frame_on(WindowCommand::CenterTwoThirds, portrait)
        );

        assert_eq!(
            frame_on(WindowCommand::FirstThird, flat(9, 0, 0, 1200, 1200)),
            xywh(0, 0, 400, 1200)
        );
        // The orientation reads rcMonitor, so a side taskbar never flips it.
        let side_bar = screen(10, xywh(0, 0, 1240, 1200), xywh(80, 0, 1160, 1200), 96);
        assert_eq!(frame_on(WindowCommand::FirstThird, side_bar).height(), 1200);
        let bottom_bar = screen(11, xywh(0, 0, 1200, 1240), xywh(0, 0, 1200, 1100), 96);
        assert_eq!(
            frame_on(WindowCommand::FirstThird, bottom_bar).width(),
            1200
        );

        let rotated = flat(2, 1440, 0, 900, 1440);
        let trip = sequence(
            &[
                (WindowCommand::FirstThird, true),
                (WindowCommand::NextDisplay, true),
                (WindowCommand::PreviousDisplay, true),
            ],
            WINDOW,
            &[MAIN, rotated],
        );
        assert_eq!(
            trip[1],
            xywh(1440, 0, 900, 480),
            "a remembered third follows the orientation"
        );
        assert_eq!(
            trip[2], trip[0],
            "a third keeps its shape across a round trip"
        );
    }

    #[test]
    fn make_larger_and_smaller_invert_and_saturate() {
        let at = |command, window: Rect, gap| {
            with(command, &[MAIN], |i| {
                i.window = window;
                i.gap = gap;
            })
            .unwrap()
            .frame
        };
        let start = WINDOW;
        let larger = at(WindowCommand::MakeLarger, start, 0);
        assert!(larger.width() > start.width() && larger.height() > start.height());
        assert_eq!(
            larger,
            Rect::new(64, 77, 736, 523),
            "5% of the screen, even, about the centre"
        );
        assert_eq!(
            at(WindowCommand::MakeSmaller, larger, 0),
            start,
            "larger then smaller is exact"
        );
        let smaller = at(WindowCommand::MakeSmaller, start, 0);
        assert_eq!(
            at(WindowCommand::MakeLarger, smaller, 0),
            start,
            "smaller then larger is exact"
        );

        let mut shrinking = start;
        for _ in 0..40 {
            shrinking = at(WindowCommand::MakeSmaller, shrinking, 0);
        }
        assert_eq!(
            (shrinking.width(), shrinking.height()),
            (216, 150),
            "floors at max(200x150, 15%)"
        );
        assert_eq!(
            at(WindowCommand::MakeSmaller, shrinking, 0),
            shrinking,
            "saturates into a no-op"
        );

        let mut growing = start;
        for _ in 0..40 {
            growing = at(WindowCommand::MakeLarger, growing, 0);
        }
        assert_eq!(
            growing, MAIN.work,
            "growing converges on the maximized frame"
        );
        assert_eq!(
            at(WindowCommand::MakeLarger, growing, 0),
            growing,
            "and saturates"
        );

        let mut gapped = start;
        for _ in 0..40 {
            gapped = at(WindowCommand::MakeLarger, gapped, 12);
        }
        assert_eq!(
            gapped,
            at(WindowCommand::Maximize, start, 12),
            "growing respects the gap"
        );

        // The floor is logical: 200 px at 200% DPI is 400 physical pixels.
        let retina = screen(3, xywh(0, 0, 1600, 1000), xywh(0, 0, 1600, 1000), 192);
        let mut tiny = xywh(100, 100, 600, 400);
        for _ in 0..40 {
            tiny = with(WindowCommand::MakeSmaller, &[retina], |i| i.window = tiny)
                .unwrap()
                .frame;
        }
        assert_eq!((tiny.width(), tiny.height()), (400, 300));
    }

    #[test]
    fn reasonable_size_is_sixty_percent_capped_by_logical_pixels() {
        assert_eq!(
            frame(WindowCommand::ReasonableSize),
            xywh(288, 180, 864, 540)
        );
        let uhd = flat(4, 0, 0, 3840, 2160);
        let capped = frame_on(WindowCommand::ReasonableSize, uhd);
        assert_eq!(
            (capped.width(), capped.height()),
            (1025, 900),
            "a 4K display gets the cap"
        );
        assert_eq!(capped.left + capped.width() / 2, 1920, "centred");

        let uhd_150 = Screen { dpi: 144, ..uhd };
        let scaled_cap = frame_on(WindowCommand::ReasonableSize, uhd_150);
        assert_eq!(
            (scaled_cap.width(), scaled_cap.height()),
            (1538, 1296),
            "the cap scales by DPI"
        );
        assert_eq!(
            with(WindowCommand::ReasonableSize, &[uhd], |i| i.window =
                xywh(5, 5, 50, 50))
            .unwrap()
            .frame,
            capped,
            "it ignores the current size, so it is idempotent"
        );

        let almost = frame(WindowCommand::AlmostMaximize);
        assert_eq!(almost, xywh(72, 45, 1296, 810));
    }

    #[test]
    fn sizing_commands_clamp_back_onto_the_display() {
        let stray = with(WindowCommand::MaximizeHeight, &[MAIN], |i| {
            i.window = xywh(1400, 50, 600, 400)
        })
        .unwrap()
        .frame;
        assert_eq!(stray, xywh(840, 0, 600, 900));
        let wide = with(WindowCommand::MaximizeWidth, &[MAIN], |i| {
            i.window = xywh(50, 800, 600, 400)
        })
        .unwrap()
        .frame;
        assert_eq!(wide, xywh(0, 500, 1440, 400));
        let huge = with(WindowCommand::Center, &[MAIN], |i| {
            i.window = xywh(-50, -50, 3000, 2000)
        })
        .unwrap()
        .frame;
        assert_eq!(
            huge, MAIN.work,
            "Center caps an oversized window to the canvas"
        );
        assert_eq!(frame(WindowCommand::Center), xywh(420, 250, 600, 400));
    }

    #[test]
    fn nudges_and_edges_move_without_resizing() {
        let start = xywh(300, 300, 600, 400);
        let at = |command, window| with(command, &[MAIN], |i| i.window = window).unwrap();
        let left = at(WindowCommand::MoveLeft, start);
        assert!(!left.resizes);
        assert_eq!(
            left.frame,
            xywh(228, 300, 600, 400),
            "5% of the screen width"
        );
        assert_eq!(
            at(WindowCommand::MoveUp, start).frame,
            xywh(300, 255, 600, 400)
        );
        assert_eq!(at(WindowCommand::MoveRight, left.frame).frame, start);
        let mut sliding = start;
        for _ in 0..30 {
            sliding = at(WindowCommand::MoveLeft, sliding).frame;
        }
        assert_eq!(
            sliding,
            xywh(0, 300, 600, 400),
            "nudging stops flush at the edge"
        );

        assert_eq!(
            at(WindowCommand::MoveToLeftEdge, start).frame,
            xywh(0, 300, 600, 400)
        );
        assert_eq!(
            at(WindowCommand::MoveToRightEdge, start).frame,
            xywh(840, 300, 600, 400)
        );
        assert_eq!(
            at(WindowCommand::MoveToTopEdge, start).frame,
            xywh(300, 0, 600, 400)
        );
        assert_eq!(
            at(WindowCommand::MoveToBottomEdge, start).frame,
            xywh(300, 500, 600, 400)
        );
        let edge = at(WindowCommand::MoveToRightEdge, start).frame;
        assert_eq!(
            at(WindowCommand::MoveToRightEdge, edge).frame,
            edge,
            "idempotent"
        );
        assert!(
            with(WindowCommand::MoveLeft, &[MAIN], |i| i.window =
                Rect::default())
            .is_none()
        );

        let wide = at(WindowCommand::MoveLeft, xywh(100, 100, 2000, 400)).frame;
        assert_eq!(
            wide,
            xywh(0, 100, 2000, 400),
            "an oversized window pins its leading edge"
        );
    }

    #[test]
    fn display_moves_keep_tiles_or_proportions() {
        let right = screen(2, xywh(1440, 0, 1920, 1080), xywh(1440, 40, 1920, 1040), 96);
        let both = [right, MAIN];
        let move_from = |command, window: Rect, edit: &dyn Fn(&mut PlacementInput)| {
            with(command, &both, |i| {
                i.window = window;
                edit(i);
            })
        };

        let tile = move_from(
            WindowCommand::NextDisplay,
            frame(WindowCommand::LeftHalf),
            &|i| {
                i.last_tile = Some(WindowCommand::LeftHalf);
            },
        )
        .unwrap();
        assert_eq!(
            tile.frame,
            xywh(1440, 40, 960, 1040),
            "a tile re-derives on the destination"
        );
        assert_eq!(tile.tile, Some(WindowCommand::LeftHalf));
        assert_eq!(tile.screen, 2);

        let scaled = move_from(WindowCommand::NextDisplay, WINDOW, &|_| {}).unwrap();
        assert_eq!(
            scaled.frame,
            Rect::new(1573, 156, 2373, 618),
            "proportional on the canvas"
        );
        assert_eq!(scaled.tile, None);

        let kept = move_from(WindowCommand::NextDisplay, WINDOW, &|i| {
            i.keep_proportions = false
        })
        .unwrap();
        assert_eq!(
            kept.frame,
            xywh(1540, 140, 600, 400),
            "keeps size and offset with proportions off"
        );

        // Off, the logical size survives a DPI change: 600 px at 100% is 900 at 150%.
        let hidpi = Screen { dpi: 144, ..right };
        let across = with(WindowCommand::NextDisplay, &[MAIN, hidpi], |i| {
            i.keep_proportions = false
        })
        .unwrap()
        .frame;
        assert_eq!((across.width(), across.height()), (900, 600));
        assert_eq!((across.left, across.top), (1590, 190));

        // Wrapping, and a single display.
        let wraps = move_from(WindowCommand::PreviousDisplay, WINDOW, &|_| {}).unwrap();
        assert_eq!(
            wraps.screen, 2,
            "previous from the first display wraps to the last"
        );
        assert!(
            move_from(WindowCommand::PreviousDisplay, WINDOW, &|i| i
                .wrap_displays =
                false)
            .is_none()
        );
        assert!(
            placement(&input(WindowCommand::NextDisplay, &[MAIN])).is_none(),
            "one display is a no-op"
        );

        // A round trip of a scaled window, then of a tile with proportions toggled off mid-way.
        let trip = sequence(
            &[
                (WindowCommand::RightHalf, true),
                (WindowCommand::NextDisplay, false),
                (WindowCommand::PreviousDisplay, true),
            ],
            WINDOW,
            &both,
        );
        assert_eq!(
            trip[1],
            xywh(2160, 40, 720, 900),
            "proportions off keeps the pixels"
        );
        assert_ne!(
            trip[2], trip[0],
            "and then the window is no tile any more, so it scales"
        );
    }

    #[test]
    fn negative_coordinate_displays_tile_like_the_primary() {
        let left_of_primary = screen(
            5,
            xywh(-1920, -200, 1920, 1080),
            xywh(-1920, -200, 1920, 1040),
            96,
        );
        let placed = with(WindowCommand::RightHalf, &[MAIN, left_of_primary], |i| {
            i.window = xywh(-1500, 0, 600, 400);
        })
        .unwrap();
        assert_eq!(placed.frame, xywh(-960, -200, 960, 1040));
        assert_eq!(placed.screen, 5);
        let host_wins = with(WindowCommand::LeftHalf, &[MAIN, left_of_primary], |i| {
            i.host = Some(1)
        })
        .unwrap();
        assert_eq!(
            host_wins.screen, 1,
            "MonitorFromWindow's answer is the host"
        );
    }

    #[test]
    fn size_cycle_steps_through_half_third_two_thirds() {
        let widths: Vec<i32> = presses(
            WindowCommand::LeftHalf,
            4,
            WINDOW,
            &[MAIN],
            CycleMode::Sizes,
        )
        .iter()
        .map(|p| p.frame.width())
        .collect();
        assert_eq!(widths, [720, 480, 960, 720]);
        let right = presses(
            WindowCommand::RightHalf,
            3,
            WINDOW,
            &[MAIN],
            CycleMode::Sizes,
        );
        assert!(
            right.iter().all(|p| p.frame.right == 1440),
            "the right edge stays pinned"
        );
        let bottom = presses(
            WindowCommand::BottomHalf,
            3,
            WINDOW,
            &[MAIN],
            CycleMode::Sizes,
        );
        let heights: Vec<i32> = bottom.iter().map(|p| p.frame.height()).collect();
        assert_eq!(
            heights,
            [450, 300, 600],
            "top and bottom cycle through vertical thirds"
        );
        let centre: Vec<Rect> = presses(
            WindowCommand::CenterHalf,
            3,
            WINDOW,
            &[MAIN],
            CycleMode::Sizes,
        )
        .iter()
        .map(|p| p.frame)
        .collect();
        assert_eq!(
            centre,
            [
                frame(WindowCommand::CenterHalf),
                frame(WindowCommand::CenterThird),
                frame(WindowCommand::CenterTwoThirds)
            ]
        );

        let off = presses(WindowCommand::LeftHalf, 3, WINDOW, &[MAIN], CycleMode::Off);
        assert!(
            off.iter()
                .all(|p| p.frame == frame(WindowCommand::LeftHalf)),
            "off is idempotent"
        );
    }

    #[test]
    fn display_cycle_walks_the_strip_of_half_slots() {
        let left = MAIN;
        let right = flat(2, 1440, 0, 1440, 900);
        let both = [right, left];
        assert_eq!(cycle_length(WindowCommand::LeftHalf, 2, CycleMode::Off), 1);
        assert_eq!(
            cycle_length(WindowCommand::LeftHalf, 2, CycleMode::Sizes),
            3
        );
        assert_eq!(
            cycle_length(WindowCommand::LeftHalf, 2, CycleMode::Displays),
            4
        );
        assert_eq!(
            cycle_length(WindowCommand::Maximize, 2, CycleMode::Displays),
            1
        );
        assert_eq!(
            cycle_length(WindowCommand::CenterHalf, 2, CycleMode::Displays),
            1
        );
        assert_eq!(
            cycle_length(WindowCommand::LeftHalf, 1, CycleMode::Displays),
            1
        );

        let step = |command, step: i64| {
            with(command, &both, |i| {
                i.step = step;
                i.cycle = CycleMode::Displays;
            })
            .unwrap()
            .frame
        };
        let expected = [
            frame_on(WindowCommand::LeftHalf, left),
            frame_on(WindowCommand::RightHalf, right),
            frame_on(WindowCommand::LeftHalf, right),
            frame_on(WindowCommand::RightHalf, left),
        ];
        for (index, want) in expected.iter().enumerate() {
            assert_eq!(
                step(WindowCommand::LeftHalf, index as i64),
                *want,
                "left step {index}"
            );
        }
        assert_eq!(step(WindowCommand::LeftHalf, 4), expected[0], "wraps");
        assert_eq!(
            step(WindowCommand::LeftHalf, -1),
            expected[3],
            "a negative step normalises"
        );
        assert_eq!(
            step(WindowCommand::TopHalf, 1),
            frame_on(WindowCommand::BottomHalf, right)
        );
        assert_eq!(
            step(WindowCommand::BottomHalf, 1),
            frame_on(WindowCommand::TopHalf, right)
        );

        // Real presses: from the second one on, the window sits on a display it was moved to.
        let on_right = xywh(1540, 100, 600, 400);
        let walked: Vec<Rect> = presses(
            WindowCommand::LeftHalf,
            5,
            on_right,
            &both,
            CycleMode::Displays,
        )
        .iter()
        .map(|p| p.frame)
        .collect();
        assert_eq!(
            walked,
            [
                frame_on(WindowCommand::LeftHalf, right),
                frame_on(WindowCommand::RightHalf, left),
                frame_on(WindowCommand::LeftHalf, left),
                frame_on(WindowCommand::RightHalf, right),
                frame_on(WindowCommand::LeftHalf, right),
            ]
        );
        for start in [WINDOW, on_right] {
            for command in [WindowCommand::LeftHalf, WindowCommand::RightHalf] {
                let lap = presses(command, 4, start, &both, CycleMode::Displays);
                let frames: HashSet<Rect> = lap.iter().map(|p| p.frame).collect();
                assert_eq!(frames.len(), 4, "{command:?} visits four distinct slots");
                let screens: HashSet<isize> = lap.iter().map(|p| p.screen).collect();
                assert_eq!(screens, HashSet::from([1, 2]));
            }
        }
        let unplugged = with(WindowCommand::LeftHalf, &both, |i| {
            i.step = 1;
            i.cycle = CycleMode::Displays;
            i.origin_screen = Some(99);
        })
        .unwrap();
        assert_eq!(
            unplugged.frame, expected[1],
            "an unplugged origin counts from the host"
        );
        let centred: HashSet<Rect> = (0..4)
            .map(|s| {
                with(WindowCommand::CenterHalf, &both, |i| {
                    i.step = s;
                    i.cycle = CycleMode::Displays;
                })
                .unwrap()
                .frame
            })
            .collect();
        assert_eq!(
            centred,
            HashSet::from([frame_on(WindowCommand::CenterHalf, left)])
        );
    }

    #[test]
    fn restore_returns_to_the_frame_before_the_first_command() {
        let original = xywh(130, 140, 500, 300);
        let trip = sequence(
            &[
                (WindowCommand::LeftHalf, true),
                (WindowCommand::Maximize, true),
                (WindowCommand::TopRightQuarter, true),
                (WindowCommand::Restore, true),
            ],
            original,
            &[MAIN],
        );
        assert_eq!(
            trip[3], original,
            "single-level: intermediate commands never overwrite it"
        );

        let stranded = with(WindowCommand::Restore, &[MAIN], |i| {
            i.restore_frame = Some(xywh(5000, 5000, 400, 300))
        })
        .unwrap()
        .frame;
        assert_eq!(
            stranded,
            xywh(520, 300, 400, 300),
            "a stranded restore point comes back centred"
        );
        assert!(
            placement(&input(WindowCommand::Restore, &[MAIN])).is_none(),
            "nothing to restore"
        );
    }

    #[test]
    fn memory_rules() {
        let mut memory = ActionMemory::new(2);
        let at = |frame, screen| Observation {
            frame,
            screen,
            maximized: false,
        };
        let first = memory.decide(7, Some(WindowCommand::LeftHalf), at(WINDOW, 1), 3, 2);
        assert!(!first.can_restore && first.captured && first.step == 0);
        assert_eq!(first.restore_frame, WINDOW);
        let half = frame(WindowCommand::LeftHalf);
        memory.commit(
            7,
            Some(WindowCommand::LeftHalf),
            Some(WindowCommand::LeftHalf),
            &first,
            at(half, 1),
        );

        let again = memory.decide(7, Some(WindowCommand::LeftHalf), at(half, 1), 3, 2);
        assert_eq!(
            (again.step, again.can_restore, again.captured),
            (1, true, false)
        );
        assert_eq!(again.last_tile, Some(WindowCommand::LeftHalf));
        let jitter = Rect {
            right: half.right + 2,
            ..half
        };
        assert_eq!(
            memory
                .decide(7, Some(WindowCommand::LeftHalf), at(jitter, 1), 3, 2)
                .step,
            1,
            "2 px is noise"
        );

        let dragged = memory.decide(
            7,
            Some(WindowCommand::LeftHalf),
            at(xywh(5, 5, 300, 300), 1),
            3,
            2,
        );
        assert_eq!(
            (dragged.step, dragged.captured),
            (0, true),
            "a drag restarts and refreshes"
        );
        assert_eq!(dragged.restore_frame, xywh(5, 5, 300, 300));
        assert_eq!(dragged.last_tile, None);

        assert_eq!(
            memory
                .decide(7, Some(WindowCommand::RightHalf), at(half, 1), 3, 2)
                .step,
            0
        );
        assert_eq!(
            memory
                .decide(7, Some(WindowCommand::LeftHalf), at(half, 2), 3, 2)
                .step,
            0,
            "other display"
        );
        assert_eq!(
            memory
                .decide(7, Some(WindowCommand::LeftHalf), at(half, 1), 1, 2)
                .step,
            0,
            "no cycle"
        );

        // F11 drift keeps the restore point and breaks the chain.
        memory.expect_drift(7);
        let fullscreen = memory.decide(7, Some(WindowCommand::LeftHalf), at(MAIN.monitor, 1), 3, 2);
        assert_eq!(
            (
                fullscreen.step,
                fullscreen.captured,
                fullscreen.restore_frame
            ),
            (0, false, WINDOW)
        );

        // Maximized state: ours stays untouched, the user's is drift.
        let mut maximized = ActionMemory::new(4);
        let maxed = Observation {
            frame: MAIN.work,
            screen: 1,
            maximized: true,
        };
        let ours = Observation {
            maximized: true,
            ..at(WINDOW, 1)
        };
        maximized.commit(1, Some(WindowCommand::Maximize), None, &first, ours);
        assert!(
            !maximized
                .decide(1, Some(WindowCommand::LeftHalf), maxed, 1, 2)
                .captured
        );
        assert!(
            !maximized
                .decide(1, Some(WindowCommand::LeftHalf), at(WINDOW, 1), 1, 2)
                .captured,
            "un-maximized back onto the frame we left counts as untouched"
        );
        maximized.commit(2, Some(WindowCommand::LeftHalf), None, &first, at(half, 1));
        let user_max = maximized.decide(2, Some(WindowCommand::LeftHalf), maxed, 1, 2);
        assert!(user_max.captured && user_max.restore_maximized);

        // LRU eviction at capacity, and pruning.
        memory.commit(8, None, None, &first, at(WINDOW, 1));
        memory.commit(9, None, None, &first, at(WINDOW, 1));
        assert!(
            !memory.decide(7, None, at(half, 1), 1, 2).can_restore,
            "the oldest record is evicted"
        );
        memory.retain(|key| key != 8);
        assert!(!memory.decide(8, None, maxed, 1, 2).can_restore);
        memory.forget(9);
        assert!(!memory.decide(9, None, at(WINDOW, 1), 1, 2).can_restore);
    }

    #[test]
    fn fuzz_every_command_stays_on_screen_and_is_deterministic() {
        let screens = [
            MAIN,
            screen(
                2,
                xywh(1440, -300, 1080, 1920),
                xywh(1440, -300, 1080, 1880),
                120,
            ),
            screen(
                3,
                xywh(-2560, 0, 2560, 1440),
                xywh(-2560, 48, 2560, 1392),
                144,
            ),
            screen(4, xywh(0, 900, 320, 240), xywh(0, 900, 320, 200), 96),
        ];
        let windows = [
            WINDOW,
            Rect::default(),
            xywh(-5000, -5000, 300, 200),
            xywh(-100, -100, 9000, 9000),
            xywh(1500, 0, 1, 1),
            xywh(2400, 1500, 900, 900),
        ];
        let idempotent = |c: WindowCommand| {
            !matches!(
                c,
                WindowCommand::MakeLarger
                    | WindowCommand::MakeSmaller
                    | WindowCommand::MoveLeft
                    | WindowCommand::MoveRight
                    | WindowCommand::MoveUp
                    | WindowCommand::MoveDown
                    | WindowCommand::NextDisplay
                    | WindowCommand::PreviousDisplay
            )
        };
        for &command in WindowCommand::ALL {
            for gap in [0, 7, 64, 5000] {
                for window in windows {
                    for cycle in CycleMode::ALL.iter().copied() {
                        for step in [-1, 0, 1, 2, 5] {
                            let run = |window: Rect, step: i64| {
                                with(command, &screens, |i| {
                                    i.window = window;
                                    i.gap = gap;
                                    i.cycle = cycle;
                                    i.step = step;
                                    i.restore_frame = Some(window);
                                })
                            };
                            let Some(placed) = run(window, step) else {
                                continue;
                            };
                            assert_eq!(run(window, step), Some(placed), "deterministic");
                            let f = placed.frame;
                            assert!(f.width() >= 0 && f.height() >= 0, "{command:?} {f:?}");
                            let host = screens.iter().find(|s| s.id == placed.screen).unwrap();
                            if command != WindowCommand::Restore && !f.is_empty() {
                                assert!(
                                    host.work.intersection(&f).is_some(),
                                    "{command:?} {window:?} -> {f:?} off-screen"
                                );
                            }
                            if placed.resizes && !f.is_empty() && command != WindowCommand::Restore
                            {
                                assert!(
                                    f.intersection(&host.work) == Some(f),
                                    "{command:?} {f:?} inside {:?}",
                                    host.work
                                );
                            }
                            if step == 0
                                && idempotent(command)
                                && command != WindowCommand::Restore
                                && !f.is_empty()
                            {
                                let repeat = run(f, 0).map(|p| p.frame);
                                assert_eq!(repeat, Some(f), "{command:?} drifts on repeat");
                            }
                        }
                    }
                }
            }
        }
    }
}
