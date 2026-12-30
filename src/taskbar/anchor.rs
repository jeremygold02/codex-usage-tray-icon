//! Use the shared taskbar layout on the right edge. Fall back to visible
//! window bounds if registration is unavailable or the user chose the left.
mod shared;

use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::core::PCWSTR;
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    CreateRectRgn, DeleteObject, GetWindowRgn, MonitorFromPoint, PtInRegion, MONITOR_DEFAULTTONULL,
    RGN_ERROR,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClientRect, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, PostMessageW, EVENT_OBJECT_LOCATIONCHANGE, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dock {
    /// A null parent denotes a floating, top-level tile window.
    pub parent: HWND,
    pub topmost: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub popup_dpi: u32,
}

impl Dock {
    pub fn scale(self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn fits_taskbar(self, bar: RECT) -> bool {
        let mut client = RECT::default();
        let mut cloaked = 0u32;
        // SAFETY: only query the candidate parent, which may have gone away.
        unsafe {
            if GetClientRect(self.parent, &mut client) == 0
                || self.x < 0
                || self.y < 0
                || self.x + self.width > client.right
                || self.y + self.height > client.bottom
            {
                return false;
            }
            DwmGetWindowAttribute(
                self.parent,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            let center = POINT {
                x: bar.left + self.x + self.width / 2,
                y: bar.top + self.y + self.height / 2,
            };
            if cloaked != 0 || MonitorFromPoint(center, MONITOR_DEFAULTTONULL).is_null() {
                return false;
            }
            // Rounded and segmented shells can report a full-width rectangle
            // but clip child windows to a much smaller region.
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_null() {
                return true;
            }
            let fits = GetWindowRgn(self.parent, region) == RGN_ERROR
                || [self.width / 4, self.width / 2, 3 * self.width / 4]
                    .into_iter()
                    .all(|dx| PtInRegion(region, self.x + dx, self.y + self.height / 2) != 0);
            DeleteObject(region);
            fits
        }
    }
}

fn auto_hidden(bar: RECT) -> bool {
    let center = POINT {
        x: bar.left + (bar.right - bar.left) / 2,
        y: bar.top + (bar.bottom - bar.top) / 2,
    };
    // An expanded custom bar can be unusable even with auto-hide enabled.
    // Only exempt a collapsed strip or a bar that has slid off screen.
    if bar.bottom - bar.top >= 16
        && bar.right - bar.left >= 16
        && !unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONULL) }.is_null()
    {
        return false;
    }
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only state query with a correctly sized buffer.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) as u32 & ABS_AUTOHIDE != 0 }
}

// Keep the popup's share of a narrower desktop close to the primary's.
// Limit the adjustment so an ultrawide primary can't shrink text indefinitely.
pub(super) fn popup_dpi(native: u32, width: i32, primary_logical_width: f32) -> u32 {
    let proportional = width as f32 * 96. / primary_logical_width;
    (proportional.round() as u32).clamp((native * 9).div_ceil(10), native)
}

fn visible_rect(window: HWND) -> Option<RECT> {
    let mut bounds = RECT::default();
    // SAFETY: these calls only query the handle, which may have just gone away.
    unsafe {
        (!window.is_null()
            && IsWindowVisible(window) != 0
            && GetWindowRect(window, &mut bounds) != 0
            && bounds.right > bounds.left
            && bounds.bottom > bounds.top)
            .then_some(bounds)
    }
}

fn child(parent: HWND, class: PCWSTR, bar: RECT) -> Option<RECT> {
    // SAFETY: class is a static null-terminated name. Reject stale or off-screen
    // bounds while Explorer or BatTray is rebuilding its widgets.
    child_bounds(
        unsafe { FindWindowExW(parent, null_mut(), class, null()) },
        bar,
    )
}

fn child_bounds(hwnd: HWND, bar: RECT) -> Option<RECT> {
    visible_rect(hwnd).filter(|r| {
        r.top < bar.bottom && r.bottom > bar.top && r.left < bar.right && r.right > bar.left
    })
}

/// Primary first. Secondary taskbars are ordered by position, not by Z order,
/// which can change as the user switches between applications.
fn taskbars() -> Vec<(HWND, RECT)> {
    let mut bars = Vec::new();
    // SAFETY: class names are static and every result is checked before use.
    unsafe {
        let primary = FindWindowW(w!("Shell_TrayWnd"), null());
        if let Some(rect) = visible_rect(primary) {
            bars.push((primary, rect));
        }
        let start = bars.len();
        let mut previous = null_mut();
        loop {
            let hwnd = FindWindowExW(null_mut(), previous, w!("Shell_SecondaryTrayWnd"), null());
            if hwnd.is_null() || hwnd == previous {
                break;
            }
            if let Some(rect) = visible_rect(hwnd) {
                bars.push((hwnd, rect));
            }
            previous = hwnd;
        }
        bars[start..].sort_by_key(|(_, r)| (r.left, r.top));
    }
    bars
}

pub fn monitor_count() -> usize {
    taskbars().len()
}

pub(super) fn taskbar_at(x: i32, y: i32) -> Option<usize> {
    taskbars()
        .iter()
        .position(|(_, r)| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
        .map(|i| i + 1)
}

fn selected_monitor(monitor: usize, count: usize) -> usize {
    if monitor > count {
        1
    } else {
        monitor
    }
}

fn left_aligned() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: value and size are a DWORD buffer, both names are static strings.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("TaskbarAl"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    status == 0 && value == 0
}

/// Fit inside the available interval. Prefer the requested edge and only make
/// room for BatTray when it would actually intersect this placement.
fn position(
    start: i32,
    end: i32,
    battery: Option<RECT>,
    width: i32,
    gap: i32,
    left: bool,
    inset: i32,
) -> Option<i32> {
    let fit = |lo: i32, hi: i32| {
        let first = lo + gap;
        let last = hi - gap - width;
        (first <= last).then(|| {
            if left {
                (first + inset).min(last)
            } else {
                (last - inset).max(first)
            }
        })
    };
    let x = fit(start, end)?;
    let Some(bat) =
        battery.filter(|r| r.left < r.right && r.left < x + width + gap && r.right > x - gap)
    else {
        return Some(x);
    };
    let before = fit(start, bat.left);
    let after = fit(bat.right, end);
    if left {
        after.or(before)
    } else {
        before.or(after)
    }
}

struct TrayWatch {
    source: HWND,
    hook: HWINEVENTHOOK,
}

impl TrayWatch {
    fn install(source: HWND) -> Option<Self> {
        if source.is_null() {
            return None;
        }
        // SAFETY: the callback runs on the installing message-loop thread.
        // Never use thread zero, which would watch the entire desktop.
        unsafe {
            let thread = GetWindowThreadProcessId(source, null_mut());
            if thread == 0 {
                return None;
            }
            let hook = SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                null_mut(),
                Some(tray_changed),
                0,
                thread,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            (!hook.is_null()).then(|| Self { source, hook })
        }
    }
}

impl Drop for TrayWatch {
    fn drop(&mut self) {
        // SAFETY: this thread owns the hook for its entire lifetime.
        unsafe { UnhookWinEvent(self.hook) };
    }
}

unsafe extern "system" fn tray_changed(
    hook: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW || child != 0 {
        return;
    }
    super::APP.with(|cell| {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        let Some(app) = state.as_mut() else { return };
        let dock = &mut app.docking;
        if !dock.tray_move_pending
            && dock
                .watch
                .as_ref()
                .is_some_and(|w| w.hook == hook && w.source == hwnd)
        {
            // Defer layout until Explorer has finished the current burst of changes.
            dock.tray_move_pending = PostMessageW(app.host, super::WM_TRAY_MOVED, 0, 0) != 0;
        }
    });
}

pub struct Docking {
    shared: shared::Layout,
    watch: Option<TrayWatch>,
    pub(super) tray_move_pending: bool,
    missing_since: Option<Instant>,
    retracted: bool,
}

impl Docking {
    pub fn new() -> Self {
        Self {
            shared: shared::Layout::new(),
            watch: None,
            tray_move_pending: false,
            missing_since: None,
            retracted: false,
        }
    }

    pub fn release(&mut self) {
        self.watch = None;
        self.missing_since = None;
        self.shared.receive();
        self.shared.request(Vec::new());
    }

    // Let Explorer rebuild its windows without flashing a second widget.
    // A single usable dock is enough, even with "All" monitors selected.
    pub fn should_float(&mut self, no_tiles: bool) -> bool {
        self.fallback_due(
            no_tiles && !self.shared.hidden() && !self.retracted,
            Instant::now(),
        )
    }

    fn fallback_due(&mut self, unavailable: bool, now: Instant) -> bool {
        if !unavailable {
            self.missing_since = None;
            return false;
        }
        now.duration_since(*self.missing_since.get_or_insert(now)) >= Duration::from_secs(2)
    }

    pub fn locate(
        &mut self,
        width: f32,
        scale_percent: u32,
        left: bool,
        monitor: usize,
        inset: i32,
    ) -> Vec<Dock> {
        self.shared.receive();
        self.retracted = false;
        let mut requested = Vec::new();
        let bars = taskbars();
        let Some(&(primary, bounds)) = bars.first() else {
            self.watch = None;
            self.shared.request(requested);
            return vec![];
        };
        let primary_dpi = unsafe { GetDpiForWindow(primary) }.max(96);
        let primary_width = (bounds.right - bounds.left) as f32 * 96. / primary_dpi as f32;
        // Secondary XAML taskbars can mirror the whole notification area without
        // exposing TrayNotifyWnd. Use its measured logical width on the primary.
        // Rebind after Explorer restarts. If no hook is available, the
        // ordinary placement tick still measures the tray as before.
        let source = unsafe { FindWindowExW(primary, null_mut(), w!("TrayNotifyWnd"), null()) };
        if self.watch.as_ref().map_or(null_mut(), |watch| watch.source) != source {
            self.watch = TrayWatch::install(source);
        }
        let primary_tray = child_bounds(source, bounds);
        let tray_width = primary_tray
            .map(|tray| (bounds.right - tray.left) as f32 * 96. / primary_dpi as f32)
            .unwrap_or(84.);
        let apps_on_left = left && left_aligned();
        let selected = selected_monitor(monitor, bars.len());
        let docks = bars
            .into_iter()
            .enumerate()
            .filter_map(|(index, (parent, bar))| {
                if selected != 0 && selected != index + 1 {
                    return None;
                }
                let available = bar.bottom - bar.top;
                let retracted = auto_hidden(bar);
                self.retracted |= retracted;
                if available < 16 || bar.right - bar.left < available {
                    return None;
                }
                let native = unsafe { GetDpiForWindow(parent) }.max(96);
                let px = |logical: f32| (logical * native as f32 / 96.).round() as i32;
                let dpi = ((native * scale_percent + 50) / 100).min((available * 96 / 36) as u32);
                let width = (width * dpi as f32 / 96.).round() as i32;
                let height = (36. * dpi as f32 / 96.).round() as i32;
                let tray = child(parent, w!("TrayNotifyWnd"), bar)
                    .or_else(|| child(parent, w!("ClockButton"), bar))
                    .or_else(|| child(parent, w!("TrayClockWClass"), bar));
                let end = tray.map_or_else(|| bar.right - px(tray_width), |r| r.left);
                let mut start = bar.left;
                if left {
                    // Explorer's XAML buttons need not have individual HWNDs. Allow
                    // room for the app strip on a left-aligned bar, or Widgets on a
                    // centered one. A compact native toolbar can extend farther.
                    let reserve = if apps_on_left {
                        (bar.right - bar.left) / 3
                    } else {
                        px(160.)
                    };
                    start += reserve;
                    for class in [w!("Start"), w!("ReBarWindow32")] {
                        if let Some(r) =
                            child(parent, class, bar).filter(|r| r.right < (bar.left + end) / 2)
                        {
                            start = start.max(r.right);
                        }
                    }
                }
                let inset = inset.clamp(0, 100);
                let shared = if left {
                    None
                } else {
                    let want = shared::logical_width(width, native, inset);
                    // Pair a secondary UIA measurement with the DPI-scaled
                    // primary edge that prompted it, even if it returns late.
                    let mirror =
                        (index != 0 && tray.is_none() && primary_tray.is_some()).then_some(end);
                    requested.push((parent as isize, want, mirror));
                    self.shared
                        .right_edge(parent as isize, native, tray.map(|r| r.left), end)
                };
                let x = match shared {
                    Some(shared::Edge::Hidden) => return None,
                    Some(shared::Edge::Right(right)) => right - px(inset as f32) - width,
                    None => position(
                        start,
                        end,
                        child(parent, w!("BatTrayTaskbarWidgetClass"), bar),
                        width,
                        px(4.),
                        left,
                        px(inset as f32),
                    )?,
                };
                let dock = Dock {
                    parent,
                    topmost: false,
                    x: x - bar.left,
                    y: (available - height) / 2,
                    width,
                    height,
                    dpi,
                    popup_dpi: popup_dpi(native, bar.right - bar.left, primary_width),
                };
                // Keep a child attached during ordinary Explorer auto-hide.
                (retracted || dock.fits_taskbar(bar)).then_some(dock)
            })
            .collect();
        self.shared.request(requested);
        docks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_window_region_can_clip_an_otherwise_valid_slot() {
        use windows_sys::Win32::Graphics::Gdi::SetWindowRgn;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };
        // SAFETY: the hidden test window belongs to this thread. Windows takes
        // ownership of its region when SetWindowRgn succeeds.
        unsafe {
            let parent = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                400,
                48,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!parent.is_null());
            let bar = RECT {
                right: 400,
                bottom: 48,
                ..RECT::default()
            };
            let dock = Dock {
                parent,
                topmost: false,
                x: 200,
                y: 6,
                width: 146,
                height: 36,
                dpi: 96,
                popup_dpi: 96,
            };
            assert!(dock.fits_taskbar(bar));
            assert!(!Dock { x: -5, ..dock }.fits_taskbar(bar));
            assert!(!Dock { x: 300, ..dock }.fits_taskbar(bar));
            assert_ne!(SetWindowRgn(parent, CreateRectRgn(0, 0, 290, 48), 0), 0);
            assert!(!dock.fits_taskbar(bar));
            assert!(Dock { x: 20, ..dock }.fits_taskbar(bar));
            assert_ne!(DestroyWindow(parent), 0);
        }
    }

    #[test]
    fn fallback_waits_for_explorer_and_clears_after_recovery_or_detach() {
        let mut docking = Docking::new();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(!docking.fallback_due(true, start));
        assert!(!docking.fallback_due(true, at(1)));
        assert!(!docking.fallback_due(false, at(2)));
        assert!(!docking.fallback_due(true, at(3)));
        assert!(docking.fallback_due(true, at(5)));
        assert!(docking.fallback_due(true, at(50)));
        docking.retracted = true;
        assert!(!docking.should_float(true));
        assert!(docking.missing_since.is_none());
        docking.retracted = false;
        assert!(!docking.fallback_due(false, at(51)));
        assert!(!docking.fallback_due(true, at(60)));
        docking.release();
        assert!(!docking.fallback_due(true, at(70)));
    }

    #[test]
    fn popup_matches_the_primary_proportion_with_bounded_dpi_adjustment() {
        let primary_width = 2560. / 1.25;
        assert_eq!(popup_dpi(120, 2560, primary_width), 120);
        assert_eq!(popup_dpi(96, 1920, primary_width), 90);
        assert_eq!(popup_dpi(96, 1920, 1920.), 96);
        assert_eq!(popup_dpi(144, 3840, primary_width), 144);
        assert_eq!(popup_dpi(120, 1280, 5120.), 108);
        assert_eq!(popup_dpi(96, 1280, 5120.), 87);
    }

    #[test]
    fn follows_real_battery_width_and_reclaims_the_gap_when_hidden() {
        let rect = |left, right| RECT {
            left,
            right,
            top: 1380,
            bottom: 1440,
        };
        let edge = |bat| position(0, 2035, bat, 260, 5, false, 0).unwrap() + 260;
        assert_eq!(edge(None), 2030);
        assert_eq!(edge(Some(rect(1724, 2030))), 1719);
        assert_eq!(edge(Some(rect(1820, 2030))), 1815);
        assert_eq!(edge(Some(rect(1700, 1700))), 2030);
        assert_eq!(edge(Some(rect(100, 400))), 2030);
        assert_eq!(position(0, 2069, None, 260, 5, false, 0), Some(1804));
    }

    #[test]
    fn inset_and_side_respect_battery_and_screen_origin() {
        let battery = RECT {
            left: -1200,
            right: -980,
            ..RECT::default()
        };
        let place = |left| position(-1200, -100, Some(battery), 140, 4, left, 10);
        assert_eq!(place(true), Some(-966));
        assert_eq!(place(false), Some(-254));
        assert_eq!(position(-1200, -100, None, 140, 4, true, 10), Some(-1186));
        assert_eq!(position(-1200, -850, Some(battery), 140, 4, true, 0), None);
    }

    #[test]
    fn selecting_a_disconnected_monitor_falls_back_to_primary_without_changing_all() {
        assert_eq!(selected_monitor(0, 2), 0);
        assert_eq!(selected_monitor(1, 2), 1);
        assert_eq!(selected_monitor(2, 2), 2);
        assert_eq!(selected_monitor(2, 1), 1);
    }
}
