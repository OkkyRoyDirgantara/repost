//! The frame of the window: where every part lies, how big it is, and what of that is kept
//! in the setting `ui.layout`.
//!
//! Owner: the shell author. The other parts only hand in their views through [`Parts`]; none
//! of them knows where it lies.

use std::time::{Duration, Instant};

use api_core::error::AppError;
use api_core::settings::{Layout, ResponsePosition as StoredPosition, RightView, SidebarView};
use api_store::StoreHandle;
use api_ui_kit::focus::area;
use api_ui_kit::layout::Element;
use api_ui_kit::model::shell::{Divider, Frame, ResponsePosition, RightMode, ShellSizes};
use api_ui_kit::tokens::metric;
use api_ui_kit::widget::slots::{Place, Slot, slots};
use api_ui_kit::widget::splitter::{SplitEvent, between_columns, between_rows};
use iced::{Point, Rectangle, Size};

use crate::effect::Step;
use crate::store;

/// The parts that `F6` walks through, in this order (ui-spec section 13). The kit orders
/// the areas by these numbers; an area that is not on the screen is skipped.
pub mod areas {
    use api_ui_kit::focus::AreaId;

    pub const HEADER: AreaId = 0;
    /// The strips above the tab bar, while there are any.
    pub const BANNER: AreaId = 1;
    pub const RAIL: AreaId = 2;
    pub const SIDEBAR: AreaId = 3;
    pub const TABS: AreaId = 4;
    pub const REQUEST: AreaId = 5;
    pub const RESPONSE: AreaId = 6;
    /// The open right panel and the strip of icons next to it.
    pub const RIGHT: AreaId = 7;
    pub const CONSOLE: AreaId = 8;
    pub const FOOTER: AreaId = 9;
}

const GAP: f32 = metric::GAP;
/// A changed layout is written at the latest this long after the change.
pub const SAVE_AFTER: Duration = Duration::from_secs(1);

pub struct State {
    pub sizes: ShellSizes,
    pub window: Size,
    /// The size before the window went to full screen, while it is there. This one is kept:
    /// the next start opens a window, not a full screen.
    before_full_screen: Option<Size>,
    pub sidebar_view: SidebarView,
    pub right_view: Option<RightView>,
    /// The start page lies over the work area.
    pub home: bool,
    /// What the store has. Compared with [`State::layout`] to see what must be written.
    stored: Layout,
    /// When the layout first differed from what is stored.
    changed: Option<Instant>,
    /// Layouts of this window that are on their way to the store.
    writing: u32,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Split(Divider, SplitEvent),
    Resized(Size),
    ToggleSidebar,
    ToggleRight,
    ToggleConsole,
    /// Time has passed: write the layout if it waited long enough.
    Tick(Instant),
    Stored(Result<(), AppError>),
}

/// The size that the window opens with: the one it had when the app ended.
pub fn window_size(stored: &Layout) -> Size {
    let window = stored.clamped().window;
    Size::new(window.width, window.height)
}

impl State {
    pub fn new(stored: &Layout) -> Self {
        let layout = stored.clamped();
        let mut sizes = ShellSizes::default();
        sizes.sidebar_open = layout.sidebar.open;
        sizes.sidebar = layout.sidebar.width;
        sizes.right_open = layout.right.open && layout.right.view.is_some();
        sizes.right = layout.right.width;
        sizes.console_open = layout.console.open;
        sizes.console = layout.console.height;
        sizes.stacked = layout.split.bottom;
        sizes.side = layout.split.right;
        Self {
            sizes,
            window: window_size(stored),
            before_full_screen: None,
            sidebar_view: layout.sidebar.view,
            right_view: layout.right.view,
            home: false,
            stored: layout,
            changed: None,
            writing: 0,
        }
    }

    /// The layout as the settings keep it.
    pub fn layout(&self) -> Layout {
        let mut layout = self.stored;
        layout.sidebar.view = self.sidebar_view;
        layout.sidebar.open = self.sizes.sidebar_open;
        layout.sidebar.width = self.sizes.sidebar;
        layout.right.view = self.right_view;
        layout.right.open = self.sizes.right_open;
        layout.right.width = self.sizes.right;
        layout.console.open = self.sizes.console_open;
        layout.console.height = self.sizes.console;
        layout.split.bottom = self.sizes.stacked;
        layout.split.right = self.sizes.side;
        let window = self.before_full_screen.unwrap_or(self.window);
        layout.window.width = window.width;
        layout.window.height = window.height;
        layout.clamped()
    }

    /// The window goes to full screen or comes back. The system says so before the size
    /// changes.
    pub fn set_full_screen(&mut self, on: bool) {
        self.before_full_screen = match (on, self.before_full_screen) {
            (true, None) => Some(self.window),
            (true, before) => before,
            (false, _) => None,
        };
    }

    pub fn set_position(&mut self, position: StoredPosition) {
        self.sizes.position = match position {
            StoredPosition::Bottom => ResponsePosition::Bottom,
            StoredPosition::Right => ResponsePosition::Right,
        };
    }

    /// Where the user wants the response panel.
    pub fn position(&self) -> StoredPosition {
        match self.sizes.position {
            ResponsePosition::Bottom => StoredPosition::Bottom,
            ResponsePosition::Right => StoredPosition::Right,
        }
    }

    /// True if the response lies at the right of the request in the window as the app
    /// knows it. A window that is too narrow for that shows it below (ui-spec section 2).
    pub fn response_at_right(&self) -> bool {
        self.frame(0.0).position == ResponsePosition::Right
    }

    /// Where the parts lie in the window as the app knows it. `banners` is the height of
    /// the strips above the tab bar, with their gaps.
    pub fn frame(&self, banners: f32) -> Frame {
        self.sizes
            .resolve_with_banners(self.window.width, self.window.height, banners)
    }

    /// Opens the sidebar with this view. Unlike a button of the rail it never closes it.
    pub fn open_sidebar(&mut self, view: SidebarView, now: Instant) {
        self.sidebar_view = view;
        self.sizes.sidebar_open = true;
        self.touch(now);
    }

    /// The button of the footer: closes the right panel, or opens it with the view it
    /// showed last. `first` is the view for a panel that never showed one.
    pub fn toggle_right(&mut self, first: Option<RightView>, now: Instant) {
        if self.sizes.right_open {
            self.sizes.right_open = false;
        } else if let Some(view) = self.right_view.or(first) {
            self.right_view = Some(view);
            self.sizes.right_open = true;
        }
        self.touch(now);
    }

    /// Shows this view of the right panel, or closes the panel if it shows it already.
    pub fn show_right(&mut self, view: RightView, now: Instant) {
        if self.sizes.right_open && self.right_view == Some(view) {
            self.sizes.right_open = false;
        } else {
            self.right_view = Some(view);
            self.sizes.right_open = true;
        }
        self.touch(now);
    }

    /// The layout as it is stored now, read after it was written. What this window wrote
    /// itself changes nothing here. A layout from another place is taken, unless this
    /// window has a change of its own that waits to be written. The size of the window is
    /// never taken: the system owns it.
    pub fn adopt(&mut self, stored: &Layout) {
        let mut stored = stored.clamped();
        stored.window = self.stored.window;
        let own = self.changed.is_some() || self.writing > 0 || self.sizes.dragging().is_some();
        if own || stored == self.stored {
            return;
        }
        let mut next = Self::new(&stored);
        next.window = self.window;
        next.before_full_screen = self.before_full_screen;
        next.home = self.home;
        next.sizes.position = self.sizes.position;
        *self = next;
    }

    /// A button of the rail: shows its view, or closes the sidebar if it shows it already.
    pub fn show_sidebar(&mut self, view: SidebarView, now: Instant) {
        if self.sizes.sidebar_open && self.sidebar_view == view {
            self.sizes.sidebar_open = false;
        } else {
            self.sidebar_view = view;
            self.sizes.sidebar_open = true;
        }
        self.touch(now);
    }

    /// True while a changed layout waits to be written.
    pub fn waits(&self) -> bool {
        self.changed.is_some()
    }

    fn touch(&mut self, now: Instant) {
        if self.layout() == self.stored {
            self.changed = None;
        } else if self.changed.is_none() {
            self.changed = Some(now);
        }
    }

    /// Writes the layout if it differs from what the store has.
    pub fn save(&mut self, store: &StoreHandle) -> iced::Task<Msg> {
        self.changed = None;
        let layout = self.layout();
        if layout == self.stored {
            return iced::Task::none();
        }
        self.stored = layout;
        self.writing = self.writing.saturating_add(1);
        store::ask(store.set_layout(layout), |answer| {
            Msg::Stored(answer.map(|_| ()))
        })
    }
}

pub fn update(state: &mut State, msg: Msg, store: &StoreHandle, now: Instant) -> Step<Msg> {
    let Size { width, height } = state.window;
    match msg {
        Msg::Split(divider, event) => {
            match event {
                SplitEvent::Start => state.sizes.start(divider, width, height),
                SplitEvent::Drag(delta) => state.sizes.drag(delta, width, height),
                SplitEvent::End => state.sizes.end(),
                SplitEvent::Reset => state.sizes.reset(divider),
            }
            // A drag is written when it ends, not for every step of the mouse.
            if matches!(event, SplitEvent::End | SplitEvent::Reset) {
                return Step::task(state.save(store));
            }
        }
        Msg::Resized(size) => {
            state.window = size;
            state.touch(now);
        }
        Msg::ToggleSidebar => {
            state.sizes.sidebar_open = !state.sizes.sidebar_open;
            return Step::task(state.save(store));
        }
        Msg::ToggleRight => {
            state.toggle_right(crate::right_panel::views().first().copied(), now);
            return Step::task(state.save(store));
        }
        Msg::ToggleConsole => {
            state.sizes.console_open = !state.sizes.console_open;
            return Step::task(state.save(store));
        }
        Msg::Tick(now) => {
            if state
                .changed
                .is_some_and(|since| now.saturating_duration_since(since) >= SAVE_AFTER)
            {
                return Step::task(state.save(store));
            }
        }
        Msg::Stored(answer) => {
            state.writing = state.writing.saturating_sub(1);
            if let Err(error) = answer {
                return Step::effect(crate::effect::Effect::Failed(error));
            }
        }
    }
    Step::none()
}

/// The views of the parts, for [`view`] to lay out.
pub struct Parts<'a, Message> {
    pub header: Element<'a, Message>,
    pub rail: Element<'a, Message>,
    pub sidebar: Element<'a, Message>,
    pub tab_bar: Element<'a, Message>,
    /// The strips above the tab bar with their height, for example "Changes can't be saved
    /// right now". The height is without the gap to the tab bar.
    pub banners: Option<(Element<'a, Message>, f32)>,
    /// The page of the active tab, or the start page.
    pub page: Element<'a, Message>,
    /// Set while the response lies at the right: `page` holds only the top rows of the
    /// page, this is what the page shows below them, and the number is the height of the
    /// top rows. The response then lies next to this part.
    pub page_below: Option<(Element<'a, Message>, f32)>,
    /// The response of the active tab. Without it the page takes the whole height.
    pub response: Option<Element<'a, Message>>,
    /// The open view of the right panel. It gets `true` when it lies over the work area.
    pub right: Option<Box<dyn FnOnce(bool) -> Element<'a, Message> + 'a>>,
    pub strip: Element<'a, Message>,
    /// The Console, while it is open.
    pub console: Option<Element<'a, Message>>,
    pub footer: Element<'a, Message>,
}

/// The slots of the frame, in the order of [`view`].
mod slot {
    pub const HEADER: usize = 0;
    pub const BANNERS: usize = 1;
    pub const RAIL: usize = 2;
    pub const SIDEBAR: usize = 3;
    pub const SIDEBAR_SPLIT: usize = 4;
    pub const TABS: usize = 5;
    pub const PAGE: usize = 6;
    pub const PAGE_BELOW: usize = 7;
    pub const RESPONSE_SPLIT: usize = 8;
    pub const RESPONSE: usize = 9;
    pub const RIGHT: usize = 10;
    pub const RIGHT_SPLIT: usize = 11;
    pub const STRIP: usize = 12;
    pub const FOOTER: usize = 13;
    pub const CONSOLE_SPLIT: usize = 14;
    pub const CONSOLE: usize = 15;
    pub const COUNT: usize = 16;
}

/// What the frame needs to know to place its parts in a window of any size.
#[derive(Debug, Clone)]
struct Plan {
    /// The sizes, with the position of the response that the view was built for.
    sizes: ShellSizes,
    /// Height of the strips above the tab bar, without the gap below them.
    banners: Option<f32>,
    response: bool,
    /// The page came in two parts for a response at the right: the height of its top rows.
    top: Option<f32>,
}

impl Plan {
    /// Whether the right panel lies over the work area in a window of this size.
    fn right_floats(&self, window: Size) -> bool {
        let frame = self.frame(window);
        frame
            .right
            .is_some_and(|(_, mode)| mode == RightMode::Overlay)
    }

    fn frame(&self, window: Size) -> Frame {
        let banners = self.banners.map_or(0.0, |height| height + GAP);
        self.sizes
            .resolve_with_banners(window.width, window.height, banners)
    }

    /// The widths of the lower part of the page and of the response next to it.
    fn side_widths(&self, frame: &Frame) -> (f32, f32) {
        if frame.position == ResponsePosition::Right {
            return (frame.request, frame.response);
        }
        // The window is narrower than the one the view was built for. For the one frame
        // until the app hears of it, the two panels share what is there.
        let total = (frame.work - GAP).max(0.0);
        let share = if self.sizes.side.is_finite() {
            self.sizes.side.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let left = (total * share).round();
        (left, total - left)
    }

    /// The place of every slot. The small-window rules of ui-spec section 2 are the
    /// kit's (`model::shell`); this only turns its answer into rectangles.
    fn places(&self, window: Size) -> Vec<Place> {
        let Size { width, height } = window;
        let frame = self.frame(window);
        let rect = |x: f32, y: f32, width: f32, height: f32| {
            Some(Rectangle::new(
                Point::new(x, y),
                Size::new(width.max(0.0), height.max(0.0)),
            ))
        };
        let top = metric::HEADER;
        let rail_x = GAP;
        let side_x = rail_x + metric::RAIL + GAP;
        let work_x = side_x + frame.sidebar.map_or(0.0, |w| w + GAP);
        let strip_x = width - GAP - metric::STRIP;
        let tabs_y = top + self.banners.map_or(0.0, |height| height + GAP);
        let pane_y = tabs_y + metric::TAB + GAP;
        let work_bottom = top + frame.body;
        let side = self.top.filter(|_| self.response);
        let page_height = match (self.response, side) {
            (_, Some(top_rows)) => top_rows,
            (true, None) => frame.request,
            (false, None) => work_bottom - pane_y,
        };
        // A panel that lies over the work area starts below the tab bar, so the tabs stay
        // in reach. One that pushes the work area aside takes the full height.
        let right = frame.right.map(|(w, mode)| {
            let floating = mode == RightMode::Overlay;
            let y = if floating { pane_y } else { top };
            (strip_x - GAP - w, y, w, work_bottom - y, floating)
        });
        let floating = right.is_some_and(|(.., floating)| floating);

        let mut places = vec![Place::default(); slot::COUNT];
        let mut put = |index: usize, at: Option<Rectangle>, floating: bool| {
            if let Some(place) = places.get_mut(index) {
                *place = Place { at, floating };
            }
        };
        put(slot::HEADER, rect(0.0, 0.0, width, metric::HEADER), false);
        put(
            slot::BANNERS,
            self.banners
                .and_then(|banners| rect(work_x, top, frame.work, banners)),
            false,
        );
        put(
            slot::RAIL,
            rect(rail_x, top, metric::RAIL, frame.body),
            false,
        );
        put(
            slot::SIDEBAR,
            frame.sidebar.and_then(|w| rect(side_x, top, w, frame.body)),
            false,
        );
        put(
            slot::SIDEBAR_SPLIT,
            frame
                .sidebar
                .and_then(|w| rect(side_x + w, top, GAP, frame.body)),
            false,
        );
        put(
            slot::TABS,
            rect(work_x, tabs_y, frame.work, metric::TAB),
            false,
        );
        put(
            slot::PAGE,
            rect(work_x, pane_y, frame.work, page_height),
            false,
        );
        if let Some(top_rows) = side {
            // Three panels: the top rows over the whole width, below them the rest of the
            // page at the left and the response at the right.
            let (left, right) = self.side_widths(&frame);
            let y = pane_y + top_rows + GAP;
            let height = work_bottom - y;
            put(slot::PAGE_BELOW, rect(work_x, y, left, height), false);
            put(
                slot::RESPONSE_SPLIT,
                rect(work_x + left, y, GAP, height),
                false,
            );
            put(
                slot::RESPONSE,
                rect(work_x + left + GAP, y, right, height),
                false,
            );
        } else if self.response {
            put(
                slot::RESPONSE_SPLIT,
                rect(work_x, pane_y + frame.request, frame.work, GAP),
                false,
            );
            put(
                slot::RESPONSE,
                rect(
                    work_x,
                    pane_y + frame.request + GAP,
                    frame.work,
                    frame.response,
                ),
                false,
            );
        }
        put(
            slot::RIGHT,
            right.and_then(|(x, y, w, h, _)| rect(x, y, w, h)),
            floating,
        );
        put(
            slot::RIGHT_SPLIT,
            right.and_then(|(x, y, _, h, _)| rect(x - GAP, y, GAP, h)),
            floating,
        );
        put(
            slot::STRIP,
            rect(strip_x, top, metric::STRIP, frame.body),
            false,
        );
        if let Some(console) = frame.console {
            // Over the whole width, between everything else and the footer.
            let y = height - metric::FOOTER - console;
            let wide = width - 2.0 * GAP;
            put(slot::CONSOLE_SPLIT, rect(GAP, y - GAP, wide, GAP), false);
            put(slot::CONSOLE, rect(GAP, y, wide, console), false);
        }
        put(
            slot::FOOTER,
            rect(0.0, height - metric::FOOTER, width, metric::FOOTER),
            false,
        );
        places
    }
}

pub fn view<'a, Message: 'a>(
    state: &State,
    parts: Parts<'a, Message>,
    wrap: impl Fn(Msg) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let empty = || -> Element<'a, Message> { api_ui_kit::layout::gap(0.0, 0.0).into() };
    let split = move |divider| move |event| wrap(Msg::Split(divider, event));
    let (banners, banners_height) = match parts.banners {
        Some((content, height)) => (Some(content), Some(height)),
        None => (None, None),
    };
    let (below, top) = match parts.page_below {
        Some((content, top)) if parts.response.is_some() => (Some(content), Some(top)),
        _ => (None, None),
    };
    // The frame is resolved for the layout that the view was built for. A page in one part
    // has its response below, whatever the setting says.
    let mut sizes = state.sizes.clone();
    sizes.position = if top.is_some() {
        ResponsePosition::Right
    } else {
        ResponsePosition::Bottom
    };
    let plan = Plan {
        sizes,
        banners: banners_height,
        response: parts.response.is_some(),
        top,
    };
    // The look of the right panel (its edge and shadow) follows the size that the app
    // knows. Its place follows the real size, see `arrange` below.
    let right_content = match parts.right {
        Some(content) if state.sizes.right_open => Some(content(plan.right_floats(state.window))),
        _ => None,
    };

    // A slot without content stays hidden whatever the size of the window is; the others
    // get their place from `plan` when the frame is laid out.
    let mut contents: Vec<Option<Element<'a, Message>>> = Vec::with_capacity(slot::COUNT);
    contents.resize_with(slot::COUNT, || None);
    let mut fill = |index: usize, content: Element<'a, Message>| {
        if let Some(slot) = contents.get_mut(index) {
            *slot = Some(content);
        }
    };
    fill(slot::HEADER, area(areas::HEADER, parts.header).into());
    if let Some(banners) = banners {
        fill(slot::BANNERS, area(areas::BANNER, banners).into());
    }
    fill(slot::RAIL, area(areas::RAIL, parts.rail).into());
    if state.sizes.sidebar_open {
        fill(slot::SIDEBAR, area(areas::SIDEBAR, parts.sidebar).into());
        fill(
            slot::SIDEBAR_SPLIT,
            between_columns(split(Divider::Sidebar)).into(),
        );
    }
    fill(slot::TABS, area(areas::TABS, parts.tab_bar).into());
    fill(slot::PAGE, area(areas::REQUEST, parts.page).into());
    let side = below.is_some();
    if let Some(below) = below {
        fill(slot::PAGE_BELOW, area(areas::REQUEST, below).into());
    }
    if let Some(response) = parts.response {
        let divider = if side {
            between_columns(split(Divider::Response)).into()
        } else {
            between_rows(split(Divider::Response)).into()
        };
        fill(slot::RESPONSE_SPLIT, divider);
        fill(slot::RESPONSE, area(areas::RESPONSE, response).into());
    }
    if let Some(content) = right_content {
        fill(slot::RIGHT, area(areas::RIGHT, content).into());
        fill(
            slot::RIGHT_SPLIT,
            between_columns(split(Divider::Right)).into(),
        );
    }
    fill(slot::STRIP, area(areas::RIGHT, parts.strip).into());
    if let Some(console) = parts.console.filter(|_| state.sizes.console_open) {
        let divider = between_rows(split(Divider::Console)).into();
        fill(slot::CONSOLE_SPLIT, divider);
        fill(slot::CONSOLE, area(areas::CONSOLE, console).into());
    }
    fill(slot::FOOTER, area(areas::FOOTER, parts.footer).into());

    let known = plan.places(state.window);
    let list = contents.into_iter().zip(known).map(|(content, place)| {
        let shown = content.is_some();
        Slot {
            // A part that the known size hides may be shown at the real size: it gets an
            // empty place here, which `arrange` replaces.
            at: shown.then(|| place.at.unwrap_or_default()),
            floating: place.floating,
            content: content.unwrap_or_else(empty),
        }
    });
    // The window is laid out at its new size before the app hears of it. The places come
    // from the size of that layout, so a right panel covers the work area in the very frame
    // in which the window became too narrow to push it (ui-spec section 2).
    slots(list).arrange(move |size| plan.places(size)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_read_from_the_settings_goes_back_unchanged() {
        let mut layout = Layout::default();
        layout.sidebar.width = 300.0;
        layout.sidebar.open = false;
        layout.right.view = Some(RightView::Info);
        layout.right.open = true;
        layout.window.width = 1_100.0;
        let state = State::new(&layout);
        assert_eq!(state.layout(), layout.clamped());
        assert!(!state.waits());
    }

    #[test]
    fn a_change_waits_and_a_change_back_does_not() {
        let now = Instant::now();
        let mut state = State::new(&Layout::default());
        state.window = Size::new(1_000.0, 700.0);
        state.touch(now);
        assert!(state.waits());
        state.window = Size::new(1_280.0, 800.0);
        state.touch(now);
        assert!(!state.waits());
    }

    fn plan(position: ResponsePosition, top: Option<f32>) -> Plan {
        let mut sizes = ShellSizes::default();
        sizes.position = position;
        Plan {
            sizes,
            banners: None,
            response: true,
            top,
        }
    }

    fn at(places: &[Place], slot: usize) -> Rectangle {
        places[slot].at.unwrap_or_default()
    }

    #[test]
    fn a_response_at_the_bottom_lies_below_the_page_over_the_whole_width() {
        let places = plan(ResponsePosition::Bottom, None).places(Size::new(1_280.0, 800.0));
        let (page, response) = (at(&places, slot::PAGE), at(&places, slot::RESPONSE));
        assert_eq!(page.width, response.width);
        assert_eq!(page.x, response.x);
        assert_eq!(response.y, page.y + page.height + GAP);
        assert!(places[slot::PAGE_BELOW].at.is_none());
        let divider = at(&places, slot::RESPONSE_SPLIT);
        assert_eq!((divider.y, divider.height), (page.y + page.height, GAP));
    }

    #[test]
    fn a_response_at_the_right_makes_three_panels() {
        let places = plan(ResponsePosition::Right, Some(100.0)).places(Size::new(1_280.0, 800.0));
        let page = at(&places, slot::PAGE);
        let below = at(&places, slot::PAGE_BELOW);
        let response = at(&places, slot::RESPONSE);
        let divider = at(&places, slot::RESPONSE_SPLIT);
        // The top rows span the work area.
        assert_eq!(page.height, 100.0);
        assert_eq!(page.width, below.width + GAP + response.width);
        // Below them: the rest of the page, the divider, the response, side by side.
        assert_eq!(below.y, page.y + page.height + GAP);
        assert_eq!(
            (below.x, response.y, response.height),
            (page.x, below.y, below.height)
        );
        assert_eq!(divider.x, below.x + below.width);
        assert_eq!(response.x, divider.x + GAP);
        assert_eq!(divider.width, GAP);
        // Both keep the smallest width of ui-spec section 2.
        assert!(below.width >= 320.0 && response.width >= 320.0);
        let footer = at(&places, slot::FOOTER);
        assert!(response.y + response.height <= footer.y);
    }

    #[test]
    fn three_panels_stay_inside_a_window_that_just_got_too_narrow_for_them() {
        // The view was built for a wide window; the first frame after a resize is laid
        // out before the app hears of the new size.
        let places = plan(ResponsePosition::Right, Some(100.0)).places(Size::new(960.0, 600.0));
        let page = at(&places, slot::PAGE);
        let below = at(&places, slot::PAGE_BELOW);
        let response = at(&places, slot::RESPONSE);
        assert_eq!(page.width, below.width + GAP + response.width);
        assert!(response.x + response.width <= 960.0);
        assert!(below.width > 0.0 && response.width > 0.0);
    }

    #[test]
    fn a_narrow_window_shows_the_response_below_whatever_was_chosen() {
        let mut state = State::new(&Layout::default());
        state.set_position(StoredPosition::Right);
        state.window = Size::new(1_280.0, 800.0);
        assert!(state.response_at_right());
        state.window = Size::new(960.0, 600.0);
        assert!(!state.response_at_right());
        assert_eq!(state.position(), StoredPosition::Right, "the choice stays");
    }

    #[test]
    fn the_strip_opens_a_view_and_closes_the_one_that_is_shown() {
        let now = Instant::now();
        let mut state = State::new(&Layout::default());
        state.show_right(RightView::Info, now);
        assert!(state.sizes.right_open);
        assert_eq!(state.layout().right.view, Some(RightView::Info));
        state.show_right(RightView::Info, now);
        assert!(!state.sizes.right_open);
    }
}
