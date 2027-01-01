//! A hidden host survives Explorer restarts. Docked tiles follow taskbar
//! auto-hide. A detached widget uses one top-level window on the desktop.
mod accounts;
mod alerts;
mod anchor;
mod banked;
mod data;
mod dialog;
mod floating;
mod glass;
mod history;
mod local;
mod options;
mod render;
mod updates;

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use crate::gfx::Rect;
use crate::ipc::WM_HISTORY_EVENT;
use crate::settings::ThemeChoice;
use crate::{startup, update};
use options::{Animations, Options};
use render::{Palette, Tab};
use std::time::Instant;
use windows_sys::core::PCWSTR;
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, TrackMouseEvent, UnregisterHotKey, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetAncestor,
    GetCursorPos, GetMessageW, GetWindowRect, IsWindow, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetParent, SetTimer,
    SetWindowLongW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage, GA_PARENT,
    GWL_STYLE, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG,
    SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_APP,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::gfx::{paint_layer, GdiPlus};
use crate::timefmt::now_unix;
use anchor::Dock;
use data::{Feed, Provider};
use render::{Action, Page};

const HOST: PCWSTR = w!("UsageTaskbar.Host");
const TILES: PCWSTR = w!("UsageTaskbar.Tiles");
const TIP: PCWSTR = w!("UsageTaskbar.Tip");
const PANEL: PCWSTR = w!("UsageTaskbar.Panel");
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_FLOAT: u32 = WM_APP + 0x40;
const WM_TRAY_MOVED: u32 = WM_APP + 0x41;
const TICK_MS: u32 = 400;
const SPINNER_TIMER: usize = 2;
const DRAG_TIMER: usize = 3;
const HOVER_SECONDS: f32 = 0.15;

thread_local! {
    static APP: RefCell<Option<Widget>> = const {RefCell::new(None)};
}

struct Bar {
    hwnd: HWND,
    dock: Dock,
}

impl Drop for Bar {
    fn drop(&mut self) {
        // Only destroy our own window, even if Explorer has since restarted.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

impl Bar {
    unsafe fn attach(dock: Dock) -> Option<Self> {
        let hwnd = create(
            TILES,
            WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY,
        );
        if hwnd.is_null() {
            return None;
        }
        if dock.parent.is_null() {
            return Some(Self { hwnd, dock });
        }
        SetWindowLongW(hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as i32);
        SetParent(hwnd, dock.parent);
        let bar = Self { hwnd, dock };
        (GetAncestor(hwnd, GA_PARENT) == dock.parent).then_some(bar)
    }
}

struct Widget {
    host: HWND,
    tip: HWND,
    panel: HWND,
    bars: Vec<Bar>,
    docking: anchor::Docking,
    active: HWND,
    drag: Option<floating::Drag>,
    layout: Vec<(Provider, Rect)>,
    hover: Option<Provider>,
    page: Option<Page>,
    backdrop: Option<glass::Backdrop>,
    hot: Option<Action>,
    hits: render::Hits,
    options: Options,
    feed: Feed,
    spinner: Option<Instant>,
    refresh_hover: Option<(Instant, f32)>,
    accounts: accounts::Accounts,
    history: history::History,
    expanded: Option<Provider>,
    credit_history: Option<bool>,
    updates: updates::Updates,
    staged: Option<update::StagedUpdate>,
    alerts: alerts::Alerts,
    pending_alerts: alerts::Pending,
    status: Option<&'static str>,
    startup: bool,
    dark: bool,
    minute: i64,
}

fn request(message: u32) {
    // SAFETY: the distinct host class keeps widget exits separate from tray exits.
    unsafe {
        let host = FindWindowW(HOST, null());
        if !host.is_null() {
            PostMessageW(host, message, 0, 0);
        }
    }
}

pub fn request_exit() {
    request(WM_CLOSE);
}

pub fn request_floating() {
    request(WM_FLOAT);
}

pub fn run(startup: update::Startup, floating: bool) -> Option<update::StagedUpdate> {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};
    let _graphics = GdiPlus::start()?;
    // SAFETY: keep the toast apartment alive for the UI message loop and
    // balance successful initializations on the same thread.
    unsafe {
        let initialized = RoInitialize(RO_INIT_SINGLETHREADED).is_ok();
        let staged = run_windows(startup, floating);
        if initialized {
            RoUninitialize();
        }
        staged
    }
}

unsafe fn create(class: PCWSTR, style: u32) -> HWND {
    CreateWindowExW(
        style | WS_EX_TOOLWINDOW,
        class,
        w!("Usage taskbar"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe fn run_windows(startup: update::Startup, floating: bool) -> Option<update::StagedUpdate> {
    for name in [HOST, TILES, TIP, PANEL] {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpszClassName: name,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(null_mut(), if name == TILES { IDC_HAND } else { IDC_ARROW }),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return None;
        }
    }
    let host = create(HOST, WS_EX_NOACTIVATE);
    let tip = create(TIP, WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT);
    let panel = create(PANEL, WS_EX_LAYERED);
    if host.is_null() || tip.is_null() || panel.is_null() {
        return None;
    }

    let mut app = Widget {
        host,
        tip,
        panel,
        bars: Vec::new(),
        docking: anchor::Docking::new(),
        active: null_mut(),
        drag: None,
        layout: vec![],
        hover: None,
        page: None,
        backdrop: None,
        hot: None,
        hits: vec![],
        options: Options::load(),
        feed: Feed::new(),
        spinner: None,
        refresh_hover: None,
        accounts: accounts::Accounts::default(),
        history: history::History::new(),
        expanded: None,
        credit_history: None,
        updates: updates::Updates::new(&startup),
        staged: None,
        alerts: alerts::Alerts::default(),
        pending_alerts: alerts::Pending::default(),
        status: None,
        startup: std::env::current_exe().is_ok_and(|path| startup::is_enabled(&path)),
        dark: ThemeChoice::System.resolve_dark(),
        minute: 0,
    };
    if app.options.hotkey && !register_hotkey(host) {
        app.options.hotkey = false;
        app.status = Some("Shortcut in use");
    }
    if floating {
        app.force_floating();
    } else {
        app.tick(false, true);
    }
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    // Explorer may be restarting. The live host and its timer can reattach
    // the tiles independently of the updater's confirmation deadline.
    if SetTimer(host, 1, TICK_MS, None) != 0 {
        if let update::Startup::Updated(confirmation) = startup {
            confirmation.confirm();
        }
    } else {
        PostQuitMessage(1);
    }
    let mut message = MSG::default();
    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    let staged = APP
        .with(|cell| cell.borrow_mut().take())
        .and_then(|mut app| {
            if app.options.hotkey {
                UnregisterHotKey(host, 1);
            }
            app.staged.take()
        });
    for hwnd in [tip, panel, host] {
        DestroyWindow(hwnd);
    }
    staged
}

unsafe fn register_hotkey(host: HWND) -> bool {
    RegisterHotKey(
        host,
        1,
        MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
        u32::from(b'U'),
    ) != 0
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(
        msg,
        WM_TIMER
            | WM_FLOAT
            | WM_TRAY_MOVED
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_RBUTTONUP
            | WM_MBUTTONUP
            | WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_KEYDOWN
            | WM_ACTIVATE
            | WM_CLOSE
            | WM_HOTKEY
            | alerts::WM_NOTIFICATION
            | WM_HISTORY_EVENT
    ) {
        // SetWindowPos and ShowWindow can synchronously reenter the procedure.
        let handled = APP.with(|cell| {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(app) = state.as_mut() else {
                return false;
            };
            let on_bar = app.bars.iter().any(|bar| bar.hwnd == hwnd);
            match msg {
                WM_TRAY_MOVED if hwnd == app.host => {
                    app.docking.tray_move_pending = false;
                    if app.options.floating.is_none() {
                        app.position_bars(false, false);
                    }
                }
                WM_TIMER if hwnd == app.host && wp == DRAG_TIMER => {
                    app.track_drag(GetAsyncKeyState(VK_LBUTTON.into()) >= 0);
                }
                WM_TIMER if hwnd == app.host && wp == SPINNER_TIMER => {
                    if app.spinner.is_some() || app.refresh_hover.is_some() {
                        if app.refresh_hover.is_some_and(|(start, _)| {
                            start.elapsed().as_secs_f32() >= HOVER_SECONDS
                        }) {
                            app.refresh_hover = None;
                            app.update_spinner();
                        }
                        app.draw_popup();
                    }
                }
                WM_TIMER if hwnd == app.host => app.tick(false, false),
                WM_TIMER if wp == glass::TIMER && (hwnd == app.panel || hwnd == app.tip) => {
                    if let Some((width, height, scale)) =
                        app.backdrop.as_mut().and_then(|b| b.tick(hwnd))
                    {
                        app.paint_popup(hwnd, width, height, scale);
                    }
                }
                WM_HISTORY_EVENT if hwnd == app.host => {
                    app.history.event(hwnd, wp, lp);
                    if app.page == Some(Page::Usage) || app.hover.is_some() {
                        app.draw_popup();
                    }
                }
                WM_HOTKEY if hwnd == app.host => app.toggle(Page::Usage),
                WM_FLOAT if hwnd == app.host => app.force_floating(),
                alerts::WM_NOTIFICATION if hwnd == app.host => {
                    if wp != 0 {
                        app.invoke(Action::ClaudeUsage);
                    } else {
                        app.open(Page::Usage);
                    }
                }
                WM_CLOSE if hwnd == app.host => PostQuitMessage(0),
                WM_CLOSE if hwnd == app.panel => app.dismiss(),
                WM_ACTIVATE if hwnd == app.panel && wp & 0xffff == 0 => app.dismiss(),
                WM_KEYDOWN if hwnd == app.panel && wp == 0x1B => app.dismiss(),
                WM_KEYDOWN if hwnd == app.panel && wp == 0x74 => app.tick(true, false),
                WM_MBUTTONUP if on_bar => app.tick(true, false),
                WM_LBUTTONDOWN if on_bar => app.begin_drag(hwnd),
                WM_CANCELMODE | WM_CAPTURECHANGED if on_bar && app.drag.is_some() => {
                    app.cancel_drag();
                }
                WM_LBUTTONUP | WM_RBUTTONUP if on_bar => {
                    if msg == WM_LBUTTONUP && app.track_drag(true) {
                        return true;
                    }
                    app.active = hwnd;
                    app.toggle(if msg == WM_LBUTTONUP {
                        Page::Usage
                    } else {
                        Page::Settings(Tab::Appearance)
                    });
                }
                WM_LBUTTONUP if hwnd == app.panel => {
                    if let Some(action) = app.action(lp) {
                        app.invoke(action);
                    }
                }
                WM_MOUSEMOVE | WM_MOUSELEAVE if on_bar && app.drag.is_some() => {}
                WM_MOUSEMOVE | WM_MOUSELEAVE if on_bar || hwnd == app.panel => {
                    app.hover_at(hwnd, (msg == WM_MOUSEMOVE).then_some(lp));
                }
                _ => return false,
            }
            true
        });
        if handled {
            return 0;
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

impl Widget {
    fn palette(&self) -> Palette {
        Palette::new(self.options, self.dark)
    }

    fn refresh_hover_amount(&self) -> f32 {
        let target = if self.hot == Some(Action::Refresh) {
            1.
        } else {
            0.
        };
        if let Some((start, from)) = self.refresh_hover {
            let t = (start.elapsed().as_secs_f32() / HOVER_SECONDS).min(1.);
            return target + (from - target) * (1. - t).powi(3);
        }
        target
    }

    unsafe fn animations_enabled(&self) -> bool {
        match self.options.animations {
            Animations::On => return true,
            Animations::Off => return false,
            Animations::System => {}
        }
        let mut animate = 1i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::addr_of_mut!(animate).cast(),
            0,
        );
        animate != 0
    }

    unsafe fn update_spinner(&mut self) {
        let visible = self.page == Some(Page::Usage) && self.animations_enabled();
        if !visible {
            self.refresh_hover = None;
        }
        if visible && self.feed.refreshing() {
            self.spinner.get_or_insert_with(Instant::now);
        } else {
            self.spinner = None;
        }
        if self.refresh_hover.is_some() {
            SetTimer(self.host, SPINNER_TIMER, 16, None);
        } else if self.spinner.is_some() {
            SetTimer(self.host, SPINNER_TIMER, 33, None);
        } else {
            KillTimer(self.host, SPINNER_TIMER);
        }
    }

    unsafe fn tick(&mut self, manual: bool, force: bool) {
        let pending = self.feed.refreshing();
        if manual && pending {
            return;
        }
        let changed = self.feed.tick(manual, self.options);
        if self.feed.sync_active(&mut self.options) && self.options.save().is_err() {
            self.status = Some("Couldn’t save active provider");
        }
        let opts = self.options;
        if pending != self.feed.refreshing() {
            self.update_spinner();
        }
        let now = now_unix();
        let minute = now / 60;
        let time_changed = minute != self.minute;
        let mut redraw = force || changed || manual;
        if time_changed {
            self.minute = minute;
            let dark = ThemeChoice::System.resolve_dark();
            redraw |= self.dark != dark && opts.theme == options::Theme::Auto;
            self.dark = dark;
        }
        let visible = self.feed.visible(opts.providers);
        let mut refresh_popup = self.accounts.sync(opts.emails, &visible, manual);
        refresh_popup |= self.updates.tick(
            opts.auto_check,
            opts.auto_install,
            false,
            self.page.is_some(),
        );
        if redraw || time_changed {
            if let Some(notice) = self.alerts.observe(&mut self.feed, opts, now) {
                self.pending_alerts.push(now, &notice);
            }
        }
        // A fullscreen app can lose focus between provider refreshes.
        let delivered = self.pending_alerts.deliver(self.host, opts, now);
        if opts
            .claude_reminder
            .is_some_and(|r| r.complete(now, || delivered))
        {
            self.options.claude_reminder = None;
            if self.options.save().is_err() {
                self.status = Some("Couldn’t clear reminder");
            }
            redraw = true;
        }
        if !self.feed.banked.running() {
            if let Some(staged) = self.updates.take_ready() {
                self.staged = Some(staged);
                PostQuitMessage(0);
                return;
            }
        }
        if redraw || time_changed {
            self.history.sync(
                self.host,
                &self.feed,
                &visible,
                !self.palette().light,
                opts.method,
                opts.quiet_hours,
            );
        }
        let layout = render::layout(&self.feed, opts);
        redraw |= layout != self.layout;
        self.layout = layout;
        self.position_bars(redraw, refresh_popup || time_changed);
    }

    // Explorer can resize its notification area between ticks. Reuse the
    // rendered layout without polling accounts, history or updates.
    unsafe fn position_bars(&mut self, redraw: bool, refresh_popup: bool) {
        let opts = self.options;
        let width = self.layout.last().map_or(70., |(_, r)| r.right());
        if self.drag.is_some_and(|drag| drag.moving) {
            // The drag timer positions the window until the button is released.
            return;
        }
        let docks = if let Some(center) = opts.floating {
            self.docking.release();
            let Some(dock) = floating::locate(center, (0.5, 0.5), width, opts, true) else {
                return;
            };
            vec![dock]
        } else {
            self.docking
                .locate(width, opts.scale, opts.left, opts.monitor, opts.inset)
        };
        let moved = self.place_bars(docks, redraw);
        if self.bars.is_empty() {
            self.dismiss();
            ShowWindow(self.tip, SW_HIDE);
            return;
        }
        if self.page.is_some() && outside_click(self.panel, self.active) {
            self.dismiss();
        }
        if moved || redraw || refresh_popup {
            self.draw_popup();
        }
    }

    unsafe fn place_bars(&mut self, mut docks: Vec<Dock>, redraw: bool) -> bool {
        let old_count = self.bars.len();
        self.bars.retain(|b| {
            IsWindow(b.hwnd) != 0
                && (b.dock.parent.is_null() || GetAncestor(b.hwnd, GA_PARENT) == b.dock.parent)
        });
        let mut moved = false;
        // Keep a working floating window until a real child has been shown.
        // Failed retries must not replace the window under the user's cursor.
        docks.retain(|dock| self.show_bar(*dock, redraw, &mut moved));
        if self.options.floating.is_none()
            && !self.drag.is_some_and(|drag| drag.moving)
            && self.docking.should_float(docks.is_empty())
        {
            let width = self.layout.last().map_or(70., |(_, r)| r.right());
            if let Some(dock) = floating::fallback(width, self.options) {
                if self.show_bar(dock, redraw, &mut moved) {
                    docks.push(dock);
                }
            }
        }
        self.bars.retain(|bar| docks.contains(&bar.dock));
        moved |= old_count != self.bars.len();
        if !self.bars.iter().any(|b| b.hwnd == self.active) {
            self.active = self.bars.first().map_or(null_mut(), |b| b.hwnd);
        }
        if moved {
            self.hover = None;
        }
        moved
    }

    unsafe fn show_bar(&mut self, dock: Dock, redraw: bool, moved: &mut bool) -> bool {
        let index = self.bars.iter().position(|b| b.dock.parent == dock.parent);
        let changed = index.is_none_or(|i| self.bars[i].dock != dock);
        // A layered window keeps its pixels across a move. Only rebuild the
        // bitmap for new content, a size/DPI change or a departing highlight.
        let repaint = redraw
            || (changed && self.hover.is_some())
            || index.is_none_or(|i| {
                let old = self.bars[i].dock;
                (old.width, old.height, old.dpi) != (dock.width, dock.height, dock.dpi)
            });
        let i = if let Some(i) = index {
            self.bars[i].dock = dock;
            i
        } else {
            let Some(bar) = Bar::attach(dock) else {
                return false;
            };
            self.bars.push(bar);
            self.bars.len() - 1
        };
        let bar = &self.bars[i];
        if changed {
            let after = if !dock.parent.is_null() {
                HWND_TOP
            } else if dock.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            if SetWindowPos(
                bar.hwnd,
                after,
                dock.x,
                dock.y,
                dock.width,
                dock.height,
                SWP_NOACTIVATE,
            ) == 0
            {
                return false;
            }
        }
        if repaint && !self.paint_bar(bar, !changed) {
            return false;
        }
        if IsWindowVisible(bar.hwnd) == 0 {
            return false;
        }
        *moved |= changed;
        true
    }

    unsafe fn paint_bar(&self, bar: &Bar, allow_hover: bool) -> bool {
        let dock = bar.dock;
        let hover = self
            .hover
            .filter(|_| allow_hover && bar.hwnd == self.active);
        if !paint_layer(bar.hwnd, dock.width, dock.height, dock.scale(), |g| {
            render::tiles(g, self, hover)
        }) {
            return false;
        }
        ShowWindow(bar.hwnd, SW_SHOWNOACTIVATE);
        true
    }

    fn panel_scale(&self) -> f32 {
        self.bars
            .iter()
            .find(|bar| bar.hwnd == self.active)
            .map_or(1., |bar| bar.dock.popup_dpi as f32 / 96.)
    }

    unsafe fn draw_popup(&mut self) {
        let Some(bar) = self.bars.iter().find(|b| b.hwnd == self.active) else {
            return;
        };
        let scale = self.panel_scale();
        let mut anchor = RECT::default();
        if GetWindowRect(self.active, &mut anchor) == 0 {
            return;
        }
        let (window, width, height, scale) = if let Some(page) = self.page {
            (self.panel, render::WIDTH, render::height(self, page), scale)
        } else if let Some(p) = self.hover.filter(|_| self.options.tips) {
            if let Some((_, r)) = self.layout.iter().find(|(provider, _)| *provider == p) {
                anchor.left += (r.x * bar.dock.scale()).round() as i32;
                anchor.right = anchor.left + (r.w * bar.dock.scale()).round() as i32;
            }
            (
                self.tip,
                render::TIP_WIDTH,
                render::tip_height(self, p),
                render::tip_scale(scale),
            )
        } else {
            self.backdrop = None;
            ShowWindow(self.tip, SW_HIDE);
            return;
        };
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) == 0
        {
            return;
        }
        let work = monitor.rcWork;
        let width = (width * scale).round() as i32;
        let height = (height * scale).round() as i32;
        let margin = if self.page.is_some() {
            (8. * scale).round() as i32
        } else {
            2
        };
        let x = ((anchor.left + anchor.right - width) / 2)
            .min(work.right - width - margin)
            .max(work.left + margin);
        let y = floating::popup_y(anchor, work, height, margin);
        if self.options.theme == options::Theme::LiquidGlass {
            glass::Backdrop::prepare(&mut self.backdrop, window, [x, y, width, height], scale);
        } else {
            self.backdrop = None;
        }
        SetWindowPos(window, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
        if self.paint_popup(window, width, height, scale) {
            ShowWindow(window, SW_SHOWNOACTIVATE);
        } else {
            self.backdrop = None;
        }
    }

    fn paint_popup(&mut self, window: HWND, width: i32, height: i32, scale: f32) -> bool {
        let mut hits = vec![];
        if paint_layer(window, width, height, scale, |g| {
            if let Some(page) = self.page {
                hits = render::flyout(g, self, page);
            } else if let Some(p) = self.hover.filter(|_| self.options.tips) {
                render::tip(g, self, p);
            }
        }) {
            self.hits = hits;
            true
        } else {
            false
        }
    }

    unsafe fn toggle(&mut self, page: Page) {
        if self.page == Some(page) {
            self.dismiss()
        } else {
            self.open(page)
        }
    }

    unsafe fn open(&mut self, page: Page) {
        self.page = Some(page);
        self.hot = None;
        self.refresh_hover = None;
        self.update_spinner();
        ShowWindow(self.tip, SW_HIDE);
        self.draw_popup();
        SetForegroundWindow(self.panel);
    }

    unsafe fn dismiss(&mut self) {
        self.page = None;
        self.backdrop = None;
        self.update_spinner();
        self.expanded = None;
        self.hot = None;
        self.hits.clear();
        ShowWindow(self.panel, SW_HIDE);
    }

    unsafe fn action(&self, lp: LPARAM) -> Option<Action> {
        let scale = self.panel_scale();
        let x = lp as i16 as f32 / scale;
        let y = (lp >> 16) as i16 as f32 / scale;
        self.hits
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(a, _)| *a)
    }

    unsafe fn hover_at(&mut self, hwnd: HWND, point: Option<LPARAM>) {
        if point.is_some() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
        }
        if hwnd == self.panel {
            let hot = point.and_then(|lp| self.action(lp));
            if hot != self.hot {
                if hot == Some(Action::Refresh) || self.hot == Some(Action::Refresh) {
                    self.refresh_hover = Some((Instant::now(), self.refresh_hover_amount()));
                    self.update_spinner();
                }
                self.hot = hot;
                self.draw_popup();
            }
            return;
        }
        let Some(bar) = self.bars.iter().find(|b| b.hwnd == hwnd) else {
            return;
        };
        if self.active != hwnd && point.is_none() {
            return;
        }
        let scale = bar.dock.scale();
        let hover = point.and_then(|lp| {
            let x = lp as i16 as f32 / scale;
            let y = (lp >> 16) as i16 as f32 / scale;
            self.layout
                .iter()
                .find(|(_, r)| r.contains(x, y))
                .map(|(p, _)| *p)
        });
        if self.hover != hover || self.active != hwnd {
            if self.page.is_none() {
                self.active = hwnd;
            }
            self.hover = hover;
            for bar in &self.bars {
                self.paint_bar(bar, true);
            }
            if self.page.is_none() {
                self.draw_popup();
            }
        }
    }

    unsafe fn apply(&mut self, mut options: Options) {
        if self.options.hotkey != options.hotkey {
            if !options.hotkey {
                UnregisterHotKey(self.host, 1);
            } else if !register_hotkey(self.host) {
                options.hotkey = false;
                self.status = Some("Shortcut in use");
            }
        }
        // The forced tick updates each baseline without forgetting a pending
        // redemption when a setting changes between the two readings.
        if options.save().is_err() {
            self.status = Some("Couldn’t save settings");
            // Never enable an irreversible action when the opt-in was not saved.
            options.auto_use = false;
        }
        self.options = options;
        self.hot = None;
        self.tick(false, true);
    }

    unsafe fn invoke(&mut self, action: Action) {
        self.status = None;
        match action {
            Action::Open(page) => self.open(page),
            Action::Refresh => self.tick(true, true),
            Action::SaveReminder(reminder) => {
                let next = Options {
                    claude_reminder: reminder,
                    ..self.options
                };
                if reminder.is_some_and(|r| r.at() <= now_unix()) {
                    self.status = Some("Choose a later time");
                    self.draw_popup();
                } else if next.save().is_err() {
                    self.status = Some("Couldn’t save reminder");
                    self.draw_popup();
                } else {
                    self.options = next;
                    self.open(Page::Settings(Tab::Resets));
                }
            }
            Action::ClaudeUsage => {
                let result = ShellExecuteW(
                    self.panel,
                    w!("open"),
                    w!("https://claude.ai/settings/usage"),
                    null(),
                    null(),
                    1,
                );
                if result as isize <= 32 {
                    self.status = Some("Couldn’t open Claude");
                    self.draw_popup();
                } else {
                    self.dismiss();
                }
            }
            Action::Expand(p) => {
                self.expanded = (self.expanded != Some(p)).then_some(p);
                self.credit_history = None;
                self.hot = None;
                self.draw_popup();
            }
            Action::CreditHistory(credits) => {
                self.credit_history = Some(credits);
                self.draw_popup();
            }
            Action::Day(p, _) | Action::History(p) => {
                self.dismiss();
                self.history.open(self.host, p);
            }
            Action::Set(options) => self.apply(options),
            Action::Float => self.detach(),
            Action::Defaults => self.apply(Options::defaults()),
            Action::Startup => {
                if !std::env::current_exe()
                    .is_ok_and(|path| startup::set_enabled(&path, !self.startup).is_ok())
                {
                    self.status = Some("Startup change failed");
                }
                self.startup = std::env::current_exe().is_ok_and(|path| startup::is_enabled(&path));
                self.draw_popup();
            }
            Action::Check => {
                self.updates.tick(
                    self.options.auto_check,
                    self.options.auto_install,
                    true,
                    true,
                );
                self.draw_popup();
            }
            Action::Preview => {
                if alerts::preview(self.host, self.options) {
                    self.dismiss();
                    self.hover = None;
                } else {
                    self.status = Some("Notification unavailable");
                    self.draw_popup();
                }
            }
            Action::Exit => PostQuitMessage(0),
        }
    }
}

unsafe fn outside_click(panel: HWND, tiles: HWND) -> bool {
    if GetAsyncKeyState(VK_LBUTTON.into()) >= 0 && GetAsyncKeyState(VK_RBUTTON.into()) >= 0 {
        return false;
    }
    let mut cursor = POINT::default();
    if GetCursorPos(&mut cursor) == 0 {
        return false;
    }
    [panel, tiles].into_iter().all(|hwnd| {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r) != 0
            && (cursor.x < r.left
                || cursor.x >= r.right
                || cursor.y < r.top
                || cursor.y >= r.bottom)
    })
}
