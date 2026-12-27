//! Dragging uses desktop coordinates. Save only the final center, so a wider
//! credit tile or a different monitor scale doesn't shift the widget's anchor.
use super::{anchor, Dock, Options, Widget, DRAG_TIMER};
use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowRect, KillTimer, SetTimer, ShowWindow, SM_CXDRAG,
    SM_CXSCREEN, SM_CYDRAG, SW_HIDE,
};

#[derive(Clone, Copy)]
pub(super) struct Drag {
    start: (i32, i32),
    threshold: (i32, i32),
    grab: (f32, f32),
    pub moving: bool,
}

impl Drag {
    fn crossed_threshold(self, point: (i32, i32)) -> bool {
        (point.0 - self.start.0).abs() >= self.threshold.0
            || (point.1 - self.start.1).abs() >= self.threshold.1
    }
}

fn origin(point: i32, grab: f32, size: i32, min: i32, max: i32, fit: bool) -> i32 {
    let start = point.saturating_sub((grab * size as f32).round() as i32);
    if fit {
        start.clamp(min, (max - size).max(min))
    } else {
        start
    }
}

fn monitor_info(point: (i32, i32)) -> Option<(MONITORINFO, u32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut native = 96;
    // SAFETY: the monitor is queried only, with correctly sized local buffers.
    unsafe {
        let monitor = MonitorFromPoint(
            POINT {
                x: point.0,
                y: point.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let mut dpi_y = 96;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut native, &mut dpi_y);
    }
    Some((info, native))
}

pub(super) fn locate(
    point: (i32, i32),
    grab: (f32, f32),
    logical_width: f32,
    options: Options,
    fit: bool,
) -> Option<Dock> {
    let (info, native) = monitor_info(point)?;
    // SAFETY: read-only queries for the primary display.
    let primary_width = unsafe {
        GetSystemMetrics(SM_CXSCREEN).max(1) as f32 * 96. / GetDpiForSystem().max(96) as f32
    };
    let dpi = (native * options.scale + 50) / 100;
    let width = (logical_width * dpi as f32 / 96.).round() as i32;
    let height = (36. * dpi as f32 / 96.).round() as i32;
    let work = info.rcWork;
    Some(Dock {
        parent: null_mut(),
        topmost: options.always_on_top,
        x: origin(point.0, grab.0, width, work.left, work.right, fit),
        y: origin(point.1, grab.1, height, work.top, work.bottom, fit),
        width,
        height,
        dpi,
        popup_dpi: anchor::popup_dpi(
            native,
            info.rcMonitor.right - info.rcMonitor.left,
            primary_width,
        ),
    })
}

// The primary desktop contains (0, 0) even when Explorer has no taskbar.
// Leave space for custom bars that do not reserve a Windows work area.
pub(super) fn fallback(width: f32, options: Options) -> Option<Dock> {
    let (info, dpi) = monitor_info((0, 0))?;
    let margin = (dpi / 6) as i32;
    let (x, grip) = if options.left {
        (info.rcWork.left + margin, 0.)
    } else {
        (info.rcWork.right - margin, 1.)
    };
    let y = (info.rcWork.bottom - margin).min(info.rcMonitor.bottom - 4 * margin);
    locate((x, y), (grip, 1.), width, options, true)
}

impl Dock {
    fn center(self) -> (i32, i32) {
        (
            self.x + (self.width + 1) / 2,
            self.y + (self.height + 1) / 2,
        )
    }
}

pub(super) fn popup_y(anchor: RECT, work: RECT, height: i32, gap: i32) -> i32 {
    let above = work.bottom.min(anchor.top) - height - gap;
    let below = anchor.bottom.max(work.top) + gap;
    if above >= work.top {
        above
    } else if below + height <= work.bottom {
        below
    } else if anchor.top - work.top > work.bottom - anchor.bottom {
        work.top
    } else {
        (work.bottom - height).max(work.top)
    }
}

impl Widget {
    pub(super) fn temporarily_floating(&self) -> bool {
        self.options.floating.is_none()
            && self
                .bars
                .first()
                .is_some_and(|bar| bar.dock.parent.is_null())
    }

    pub(super) unsafe fn force_floating(&mut self) {
        let layout = super::render::layout(&self.feed, self.options);
        let width = layout.last().map_or(70., |(_, r)| r.right());
        if let Some(dock) = fallback(width, self.options) {
            self.apply(Options {
                floating: Some(dock.center()),
                ..self.options
            });
        }
    }

    pub(super) unsafe fn detach(&mut self) {
        if self.temporarily_floating() {
            self.apply(Options {
                floating: Some(self.bars[0].dock.center()),
                ..self.options
            });
            return;
        }
        let mut rect = RECT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if self.options.floating.is_none()
            && GetWindowRect(self.active, &mut rect) != 0
            && GetMonitorInfoW(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST), &mut info) != 0
        {
            let offset = (rect.bottom - rect.top) / 2 + 12;
            let work = info.rcWork;
            let y = if rect.top < (work.top + work.bottom) / 2 {
                work.top + offset
            } else {
                work.bottom - offset
            };
            self.apply(Options {
                floating: Some(((rect.left + rect.right) / 2, y)),
                ..self.options
            });
        }
    }

    pub(super) unsafe fn begin_drag(&mut self, hwnd: HWND) {
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        if GetCursorPos(&mut cursor) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        // A non-activating window can lose mouse messages outside its client
        // area. Poll only while pressed so a fast cross-monitor drag still ends.
        if SetTimer(self.host, DRAG_TIMER, 16, None) == 0 {
            return;
        }
        self.active = hwnd;
        self.drag = Some(Drag {
            start: (cursor.x, cursor.y),
            threshold: (
                GetSystemMetricsForDpi(SM_CXDRAG, dpi).max(3),
                GetSystemMetricsForDpi(SM_CYDRAG, dpi).max(3),
            ),
            grab: (
                (cursor.x - rect.left) as f32 / (rect.right - rect.left).max(1) as f32,
                (cursor.y - rect.top) as f32 / (rect.bottom - rect.top).max(1) as f32,
            ),
            moving: false,
        });
        SetCapture(hwnd);
    }

    unsafe fn release_drag(&mut self) {
        self.drag = None;
        KillTimer(self.host, DRAG_TIMER);
        if GetCapture() == self.active {
            ReleaseCapture();
        }
    }

    pub(super) unsafe fn cancel_drag(&mut self) {
        self.release_drag();
        self.tick(false, true);
    }

    /// Returns true if the gesture consumed the click.
    pub(super) unsafe fn track_drag(&mut self, released: bool) -> bool {
        let Some(mut drag) = self.drag else {
            return false;
        };
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor) == 0 || GetAsyncKeyState(VK_ESCAPE.into()) < 0 {
            self.cancel_drag();
            return true;
        }
        let point = (cursor.x, cursor.y);
        if !drag.moving {
            if !drag.crossed_threshold(point) {
                if released {
                    self.release_drag();
                }
                return false;
            }
            if self.options.floating.is_none()
                && !self.temporarily_floating()
                && anchor::taskbar_at(point.0, point.1).is_some()
            {
                if released {
                    self.release_drag();
                }
                return true;
            }
            drag.moving = true;
            self.drag = Some(drag);
            self.dismiss();
            self.hover = None;
            ShowWindow(self.tip, SW_HIDE);
            self.docking.release();
        }
        let width = self.layout.last().map_or(70., |(_, r)| r.right());
        let Some(dock) = locate(point, drag.grab, width, self.options, released) else {
            self.cancel_drag();
            return true;
        };
        if released {
            self.release_drag();
            if let Some(monitor) = anchor::taskbar_at(cursor.x, cursor.y) {
                self.options.floating = None;
                if self.options.monitor != 0 {
                    self.options.monitor = monitor;
                }
            } else {
                self.options.floating = Some(dock.center());
            }
            if self.options.save().is_err() {
                self.status = Some("Couldn’t save position");
            }
            self.tick(false, true);
        } else if self.place_bars(vec![dock], false) {
            if self.active.is_null() {
                self.cancel_drag();
                return true;
            }
            if GetCapture() != self.active {
                SetCapture(self.active);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_pointer_wobble_still_counts_as_a_click() {
        let drag = Drag {
            start: (-1200, 340),
            threshold: (5, 5),
            grab: (0.5, 0.5),
            moving: false,
        };
        assert!(!drag.crossed_threshold((-1196, 337)));
        assert!(drag.crossed_threshold((-1205, 340)));
        assert!(drag.crossed_threshold((-1200, 345)));
    }

    #[test]
    fn the_grab_point_tracks_dpi_and_the_saved_center_does_not_drift() {
        assert_eq!(origin(800, 0.25, 100, 0, 2560, false), 775);
        assert_eq!(origin(-400, 0.25, 80, -1920, 0, false), -420);
        for width in [60, 79, 99, 146, 205] {
            let x = origin(-450, 0.5, width, -1920, 0, true);
            assert_eq!(x + (width + 1) / 2, -450);
        }
    }

    #[test]
    fn a_missing_monitor_or_resized_desktop_keeps_the_tiles_reachable() {
        assert_eq!(origin(-920, 0.5, 79, 0, 1920, true), 0);
        assert_eq!(origin(3900, 0.5, 100, 0, 1920, true), 1820);
        assert_eq!(origin(1080, 0.5, 36, 0, 1032, true), 996);
        assert_eq!(origin(i32::MIN, 0.5, 150, -800, 0, true), -800);
        assert_eq!(origin(200, 0.5, 150, 0, 120, true), 0);
    }

    #[test]
    fn popups_flip_below_a_high_widget_and_stay_inside_the_work_area() {
        let work = RECT {
            top: 163,
            bottom: 1195,
            ..RECT::default()
        };
        let at = |top| RECT {
            top,
            bottom: top + 36,
            ..RECT::default()
        };
        assert_eq!(popup_y(at(170), work, 436, 8), 214);
        assert_eq!(popup_y(at(1159), work, 436, 8), 715);
        assert_eq!(popup_y(at(1201), work, 436, 8), 751);
        for top in [163, 250, 520, 700, 1000, 1159] {
            let y = popup_y(at(top), work, 660, 8);
            assert!(y >= work.top && y + 660 <= work.bottom);
        }
    }
}
