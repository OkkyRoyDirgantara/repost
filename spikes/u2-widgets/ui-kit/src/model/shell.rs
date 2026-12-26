//! Sizes of the panels in the main window (ui-spec section 2).
//!
//! Saved sizes are what the user chose. `resolve` turns them into the sizes
//! for the current window and never changes what is saved.

use crate::tokens::metric::{FOOTER, GAP, HEADER, RAIL, STRIP, TAB};

pub const SIDEBAR: Limits = Limits { initial: 264.0, min: 220.0, max: 480.0 };
pub const RIGHT: Limits = Limits { initial: 300.0, min: 280.0, max: 560.0 };
pub const CONSOLE_INITIAL: f32 = 240.0;
pub const CONSOLE_MIN: f32 = 120.0;
pub const WORK_MIN: f32 = 480.0;
pub const REQUEST_MIN: f32 = 200.0;
pub const RESPONSE_MIN: f32 = 120.0;
pub const SIDE_MIN: f32 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub initial: f32,
    pub min: f32,
    pub max: f32,
}

impl Limits {
    fn clamp(self, value: f32, max: f32) -> f32 {
        value.min(self.max).min(max).max(self.min)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponsePosition {
    Bottom,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightMode {
    /// The panel takes space from the work area.
    Push,
    /// The panel covers the work area.
    Overlay,
}

/// The splitters of the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Divider {
    Sidebar,
    Right,
    Response,
    Console,
}

/// Sizes chosen by the user. This is what gets saved.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellSizes {
    pub sidebar_open: bool,
    pub sidebar: f32,
    pub right_open: bool,
    pub right: f32,
    pub console_open: bool,
    pub console: f32,
    pub position: ResponsePosition,
    /// Share of the request, response at the bottom.
    pub stacked: f32,
    /// Share of the request, response at the right.
    pub side: f32,
    drag: Option<Drag>,
}

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    divider: Divider,
    /// Size of the panel when the drag started.
    from: f32,
    /// The mode does not change during a drag, so nothing jumps under the mouse.
    mode: Option<RightMode>,
}

/// Sizes for one window size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub sidebar: Option<f32>,
    pub work: f32,
    pub right: Option<(f32, RightMode)>,
    /// Height of the area with sidebar and work area, without the console.
    pub body: f32,
    pub console: Option<f32>,
    /// The position that is shown. `Right` falls back when it does not fit.
    pub position: ResponsePosition,
    /// Height or width of the request and the response.
    pub request: f32,
    pub response: f32,
}

impl Default for ShellSizes {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar: SIDEBAR.initial,
            right_open: false,
            right: RIGHT.initial,
            console_open: false,
            console: CONSOLE_INITIAL,
            position: ResponsePosition::Bottom,
            stacked: 0.6,
            side: 0.5,
            drag: None,
        }
    }
}

/// Width left for sidebar, work area and right panel, without their gaps.
fn content_width(window: f32) -> f32 {
    window - 2.0 * GAP - RAIL - GAP - STRIP - GAP
}

impl ShellSizes {
    pub fn resolve(&self, width: f32, height: f32) -> Frame {
        let content = content_width(width);
        // The sidebar shrinks as if the right panel were closed.
        let sidebar = self
            .sidebar_open
            .then(|| SIDEBAR.clamp(self.sidebar, content - GAP - WORK_MIN));
        let without_right = content - sidebar.map_or(0.0, |w| w + GAP);

        let right = self.right_open.then(|| {
            let saved = RIGHT.clamp(self.right, f32::INFINITY);
            let fits = without_right - saved - GAP >= WORK_MIN;
            let locked = self.drag.as_ref().and_then(|d| d.mode);
            match locked.unwrap_or(if fits { RightMode::Push } else { RightMode::Overlay }) {
                RightMode::Push => (saved, RightMode::Push),
                RightMode::Overlay => (saved.min(without_right - GAP), RightMode::Overlay),
            }
        });
        let work = match right {
            Some((w, RightMode::Push)) => without_right - w - GAP,
            _ => without_right,
        };

        let console = self.console_open.then(|| {
            let max = (height - 456.0).max(CONSOLE_MIN);
            self.console.clamp(CONSOLE_MIN, max)
        });
        let body = height - HEADER - FOOTER - console.map_or(0.0, |h| h + GAP);

        let position = match self.position {
            ResponsePosition::Right if work >= 2.0 * SIDE_MIN + GAP => ResponsePosition::Right,
            _ => ResponsePosition::Bottom,
        };
        let (request, response) = match position {
            ResponsePosition::Bottom => {
                split(body - TAB - 2.0 * GAP, self.stacked, REQUEST_MIN, RESPONSE_MIN)
            }
            ResponsePosition::Right => split(work - GAP, self.side, SIDE_MIN, SIDE_MIN),
        };
        Frame { sidebar, work, right, body, console, position, request, response }
    }

    /// Starts dragging a divider.
    pub fn start(&mut self, divider: Divider, width: f32, height: f32) {
        let frame = self.resolve(width, height);
        let from = match divider {
            Divider::Sidebar => frame.sidebar.unwrap_or(self.sidebar),
            Divider::Right => frame.right.map_or(self.right, |(w, _)| w),
            Divider::Console => frame.console.unwrap_or(self.console),
            Divider::Response => frame.request,
        };
        self.drag = Some(Drag { divider, from, mode: frame.right.map(|(_, mode)| mode) });
    }

    /// Moves the dragged divider by `delta` px from where the drag started.
    /// Positive is right or down.
    pub fn drag(&mut self, delta: f32, width: f32, height: f32) {
        let Some(Drag { divider, from, mode }) = self.drag.clone() else { return };
        let frame = self.resolve(width, height);
        let content = content_width(width);
        match divider {
            Divider::Sidebar => {
                let right = match frame.right {
                    Some((w, RightMode::Push)) => w + GAP,
                    _ => 0.0,
                };
                self.sidebar = SIDEBAR.clamp(from + delta, content - GAP - right - WORK_MIN);
            }
            Divider::Right => {
                let free = content - frame.sidebar.map_or(0.0, |w| w + GAP);
                let max = match mode {
                    Some(RightMode::Overlay) => free - GAP,
                    _ => free - GAP - WORK_MIN,
                };
                self.right = RIGHT.clamp(from - delta, max);
            }
            Divider::Console => {
                let max = (height - 456.0).max(CONSOLE_MIN);
                self.console = (from - delta).clamp(CONSOLE_MIN, max);
            }
            Divider::Response => {
                let total = frame.request + frame.response;
                let (min_a, min_b) = match frame.position {
                    ResponsePosition::Bottom => (REQUEST_MIN, RESPONSE_MIN),
                    ResponsePosition::Right => (SIDE_MIN, SIDE_MIN),
                };
                let share = (from + delta).min(total - min_b).max(min_a) / total.max(1.0);
                match frame.position {
                    ResponsePosition::Bottom => self.stacked = share,
                    ResponsePosition::Right => self.side = share,
                }
            }
        }
    }

    pub fn end(&mut self) {
        self.drag = None;
    }

    pub fn dragging(&self) -> Option<Divider> {
        self.drag.as_ref().map(|d| d.divider)
    }

    /// Back to the initial size after a double click.
    pub fn reset(&mut self, divider: Divider) {
        let initial = Self::default();
        match divider {
            Divider::Sidebar => self.sidebar = initial.sidebar,
            Divider::Right => self.right = initial.right,
            Divider::Console => self.console = initial.console,
            Divider::Response => match self.position {
                ResponsePosition::Bottom => self.stacked = initial.stacked,
                ResponsePosition::Right => self.side = initial.side,
            },
        }
        self.drag = None;
    }
}

/// Splits `total` px by a ratio with a minimum on both sides.
/// When both minimums do not fit, the first one wins.
fn split(total: f32, share: f32, min_a: f32, min_b: f32) -> (f32, f32) {
    let first = (total * share).round().min(total - min_b).max(min_a).min(total.max(0.0));
    (first, (total - first).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_right() -> ShellSizes {
        ShellSizes { right_open: true, ..ShellSizes::default() }
    }

    #[test]
    fn work_area_widths_from_the_spec() {
        let s = ShellSizes::default();
        for (window, work) in [(960.0, 552.0), (1_280.0, 872.0), (1_440.0, 1_032.0)] {
            assert_eq!(s.resolve(window, 800.0).work, work);
            let closed = ShellSizes { sidebar_open: false, ..s.clone() };
            assert_eq!(closed.resolve(window, 800.0).work, work + 272.0);
        }
    }

    #[test]
    fn right_panel_pushes_from_1196_px() {
        let s = open_right();
        let at = |w: f32| s.resolve(w, 800.0);
        assert_eq!(at(1_196.0).right, Some((300.0, RightMode::Push)));
        assert_eq!(at(1_196.0).work, 480.0);
        assert_eq!(at(1_195.0).right, Some((300.0, RightMode::Overlay)));
        assert_eq!(at(1_195.0).work, 787.0);
        // Resizing back and forth never changes the saved size.
        assert_eq!(s, open_right());
    }

    #[test]
    fn dragging_never_makes_the_work_area_too_small() {
        let mut s = open_right();
        s.start(Divider::Sidebar, 1_280.0, 800.0);
        s.drag(500.0, 1_280.0, 800.0);
        let f = s.resolve(1_280.0, 800.0);
        assert_eq!((f.sidebar, f.work), (Some(348.0), 480.0));
        s.drag(-500.0, 1_280.0, 800.0);
        assert_eq!(s.resolve(1_280.0, 800.0).sidebar, Some(220.0));
        s.end();
        s.start(Divider::Right, 1_280.0, 800.0);
        s.drag(-500.0, 1_280.0, 800.0);
        let f = s.resolve(1_280.0, 800.0);
        assert_eq!((f.right, f.work), (Some((428.0, RightMode::Push)), 480.0));
    }

    #[test]
    fn overlay_width_and_mode_during_a_drag() {
        let mut s = open_right();
        s.start(Divider::Right, 1_000.0, 800.0);
        s.drag(-900.0, 1_000.0, 800.0);
        assert_eq!(s.resolve(1_000.0, 800.0).right, Some((560.0, RightMode::Overlay)));
        // A small window limits it to the work area minus the gap.
        s.sidebar = 336.0;
        assert_eq!(s.resolve(960.0, 800.0).right, Some((472.0, RightMode::Overlay)));
        // Narrow enough to push, but the mode only changes after the drag.
        let mut s = ShellSizes { right: 320.0, ..open_right() };
        s.start(Divider::Right, 1_200.0, 800.0);
        s.drag(40.0, 1_200.0, 800.0);
        assert_eq!(s.resolve(1_200.0, 800.0).right, Some((280.0, RightMode::Overlay)));
        s.end();
        assert_eq!(s.resolve(1_200.0, 800.0).right, Some((280.0, RightMode::Push)));
    }

    #[test]
    fn small_window_narrows_only_the_sidebar() {
        let s = ShellSizes { sidebar: 480.0, ..open_right() };
        let f = s.resolve(960.0, 800.0);
        assert_eq!((f.sidebar, f.work), (Some(336.0), 480.0));
        assert_eq!(s.sidebar, 480.0);
        assert_eq!(s.resolve(1_440.0, 800.0).sidebar, Some(480.0));
    }

    #[test]
    fn stacked_split_and_console() {
        let s = ShellSizes { console_open: true, ..ShellSizes::default() };
        // 600 px high: the console shrinks until request and response keep their minimum.
        let f = s.resolve(960.0, 600.0);
        assert_eq!(f.console, Some(144.0));
        assert_eq!((f.request, f.response), (200.0, 120.0));
        let f = ShellSizes::default().resolve(1_440.0, 900.0);
        assert_eq!((f.request, f.response), (463.0, 309.0));
    }

    #[test]
    fn side_by_side_falls_back_and_keeps_the_choice() {
        let s = ShellSizes { position: ResponsePosition::Right, ..ShellSizes::default() };
        assert_eq!(s.resolve(1_056.0, 800.0).position, ResponsePosition::Right);
        assert_eq!(s.resolve(1_055.0, 800.0).position, ResponsePosition::Bottom);
        assert_eq!(s.position, ResponsePosition::Right);
    }

    #[test]
    fn response_drag_and_reset() {
        let mut s = ShellSizes::default();
        s.start(Divider::Response, 1_440.0, 900.0);
        s.drag(1_000.0, 1_440.0, 900.0);
        assert_eq!(s.resolve(1_440.0, 900.0).response, 120.0);
        s.drag(-1_000.0, 1_440.0, 900.0);
        assert_eq!(s.resolve(1_440.0, 900.0).request, 200.0);
        s.reset(Divider::Response);
        assert_eq!(s, ShellSizes::default());
    }
}
