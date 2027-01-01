//! Refresh only the visible Liquid Glass popup, independently of usage polling.
use crate::gfx::{Graphics, Rect};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, KillTimer, SetTimer, SetWindowDisplayAffinity, SetWindowPos, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

pub(super) const TIMER: usize = 4;
const FRAME_MS: u32 = 40;

pub(super) fn radius(width: f32) -> f32 {
    if width <= super::render::TIP_WIDTH {
        14.
    } else {
        22.
    }
}

pub(super) struct Backdrop {
    window: HWND,
    live: bool,
    bounds: [i32; 4],
    scale: f32,
    columns: usize,
    rows: usize,
    source: Vec<u32>,
    pixels: Vec<u32>,
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        // SAFETY: the UI thread owns both the popup and its backdrop.
        if self.live {
            unsafe {
                KillTimer(self.window, TIMER);
                SetWindowDisplayAffinity(self.window, WDA_NONE);
            }
        }
    }
}

impl Backdrop {
    #[cfg(test)]
    pub fn solid(color: u32) -> Self {
        let columns = (super::render::WIDTH / 2.) as usize;
        let rows = (super::render::SETTINGS_HEIGHT / 2.).round() as usize;
        Self {
            window: null_mut(),
            live: false,
            bounds: [0; 4],
            scale: 1.,
            columns,
            rows,
            source: Vec::new(),
            pixels: refract(vec![color; columns * rows], columns),
        }
    }

    pub fn prepare(slot: &mut Option<Self>, window: HWND, bounds: [i32; 4], scale: f32) {
        if slot
            .as_ref()
            .is_some_and(|b| b.window == window && b.bounds == bounds && b.scale == scale)
        {
            return;
        }
        let replacing = slot.is_some();
        *slot = None;
        // The desktop DC includes layered windows. Exclude this popup so its
        // text never feeds back into subsequent frames. If unavailable, keep
        // the original single capture with the old layer temporarily resized.
        // SAFETY: window is the widget's own popup on the current UI thread.
        let live = unsafe {
            let visible = IsWindowVisible(window) != 0;
            let excluded = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) != 0;
            let live = excluded && SetTimer(window, TIMER, FRAME_MS, None) != 0;
            if excluded && !live {
                SetWindowDisplayAffinity(window, WDA_NONE);
            }
            if visible && !live {
                SetWindowPos(
                    window,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
                );
            }
            if visible || replacing {
                DwmFlush();
            }
            live
        };
        let [_, _, width, height] = bounds;
        // One texel per two logical pixels, independent of monitor scale.
        let size = |n: i32| (n as f32 / (2. * scale)).round().clamp(1., 1024.) as usize;
        let columns = size(width);
        let rows = size(height);
        let mut backdrop = Self {
            window,
            live,
            bounds,
            scale,
            columns,
            rows,
            source: Vec::new(),
            pixels: Vec::new(),
        };
        backdrop.refresh();
        *slot = Some(backdrop);
    }

    pub fn tick(&mut self, window: HWND) -> Option<(i32, i32, f32)> {
        // A queued timer can outlive the popup that started it.
        if !self.live || self.window != window || unsafe { IsWindowVisible(window) } == 0 {
            return None;
        }
        let [_, _, width, height] = self.bounds;
        self.refresh().then_some((width, height, self.scale))
    }

    fn refresh(&mut self) -> bool {
        let Some(source) = sample(self.bounds, self.columns, self.rows) else {
            return false;
        };
        self.update(source)
    }

    fn update(&mut self, source: Vec<u32>) -> bool {
        if self.source == source {
            return false;
        }
        self.source = source;
        self.pixels = refract(self.source.clone(), self.columns);
        true
    }

    pub fn paint(&self, g: &Graphics, rect: Rect, radius: f32) -> bool {
        g.backdrop(rect, radius, self.columns, &self.pixels)
    }
}

/// Reduce just the popup rectangle directly into a small DIB. No full-size
/// screen image, capture session, worker thread, or files are needed.
fn sample([x, y, w, h]: [i32; 4], columns: usize, rows: usize) -> Option<Vec<u32>> {
    let (width, height) = (columns as i32, rows as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: Every DC and bitmap is released in this call. The top-down
    // 32-bit DIB has no row padding. Flush queued writes before reading it.
    unsafe {
        let desktop = GetDC(null_mut());
        if desktop.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(desktop);
        if dc.is_null() {
            ReleaseDC(null_mut(), desktop);
            return None;
        }
        let mut bits = null_mut();
        let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut result = None;
        if !dib.is_null() && !bits.is_null() {
            let old = SelectObject(dc, dib);
            if !old.is_null()
                && SetStretchBltMode(dc, HALFTONE) != 0
                && SetBrushOrgEx(dc, 0, 0, null_mut()) != 0
                && StretchBlt(dc, 0, 0, width, height, desktop, x, y, w, h, SRCCOPY) != 0
                && GdiFlush() != 0
            {
                result = Some(std::slice::from_raw_parts(bits.cast(), columns * rows).to_vec());
            }
            SelectObject(dc, old);
        }
        if !dib.is_null() {
            DeleteObject(dib);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), desktop);
        result
    }
}

// A short separable filter suppresses small print without hiding the shapes
// being refracted. The packed red/blue channels cannot carry into each other.
fn smooth(a: u32, b: u32, c: u32) -> u32 {
    let channel = |mask| ((a & mask) + 2 * (b & mask) + (c & mask)) >> 2 & mask;
    channel(0x00ff_00ff) | channel(0x0000_ff00)
}

fn refract(mut source: Vec<u32>, width: usize) -> Vec<u32> {
    let height = source.len() / width;
    let mut result = vec![0; source.len()];
    for _ in 0..2 {
        for (i, pixel) in result.iter_mut().enumerate() {
            let x = i % width;
            let left = if x == 0 { i } else { i - 1 };
            let right = if x + 1 == width { i } else { i + 1 };
            *pixel = smooth(source[left], source[i], source[right]);
        }
        for (i, pixel) in source.iter_mut().enumerate() {
            let above = if i < width { i } else { i - width };
            let below = if i + width >= result.len() {
                i
            } else {
                i + width
            };
            *pixel = smooth(result[above], result[i], result[below]);
        }
    }
    let cx = (width - 1) as f32 / 2.;
    let cy = (height - 1) as f32 / 2.;
    let radius = (radius(width as f32 * 2.) / 2.).min(cx).min(cy).max(1.);
    for (i, pixel) in result.iter_mut().enumerate() {
        let dx = (i % width) as f32 - cx;
        let dy = (i / width) as f32 - cy;
        // Distance inside the rounded boundary. Rays at the curved edge
        // bend back towards the center much more sharply than at the face.
        let nx = (dx.abs() - cx + radius).max(0.);
        let ny = (dy.abs() - cy + radius).max(0.);
        let bend = ((nx * nx + ny * ny) / (radius * radius)).min(1.);
        let zoom = 0.985 - 0.12 * bend;
        let sx = cx + dx * zoom - 0.45 * nx * dx.signum() * bend;
        let sy = cy + dy * zoom - 0.45 * ny * dy.signum() * bend;
        let sample = |x: f32, y: f32| {
            let i =
                (y.round() as usize).min(height - 1) * width + (x.round() as usize).min(width - 1);
            source[i]
        };
        let mut color = sample(sx, sy);
        // A fine spectral fringe only at the strongly curved perimeter.
        if bend > 0.25 {
            let (rx, ry) = (bend * dx / cx.max(1.), bend * dy / cy.max(1.));
            color = (sample(sx + rx, sy + ry) & 0xff0000)
                | (color & 0xff00)
                | (sample(sx - rx, sy - ry) & 0xff);
        }
        *pixel = transmit(color, bend);
    }
    result
}

fn transmit(color: u32, bend: f32) -> u32 {
    let r = ((color >> 16) & 255) as f32;
    let g = ((color >> 8) & 255) as f32;
    let b = (color & 255) as f32;
    // Keep the desktop's hue and dark detail. Compress bright backgrounds
    // under the text and let the curved rim catch more light.
    let light = 0.22 * r * r + 0.70 * g * g + 0.08 * b * b;
    let gain = (1. + bend * bend * 0.85) / (1. + light / 6000.).sqrt();
    let channel = |v: f32| (v * gain).min(255.) as u32;
    0xfb00_0000 | (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stationary_popup_updates_only_when_background_changes() {
        let mut glass = Backdrop::solid(0);
        let frame = vec![0x002010; glass.columns * glass.rows];
        assert!(glass.update(frame.clone()));
        let first = glass.pixels.clone();
        assert!(!glass.update(frame));
        assert!(glass.update(vec![0x100020; glass.columns * glass.rows]));
        assert_ne!(first, glass.pixels);
    }

    #[test]
    fn clear_glass_preserves_neutral_grays_and_dark_detail() {
        for gray in [0, 32, 128, 255] {
            let face = transmit(gray * 0x010101, 0.);
            let value = face & 255;
            assert_eq!(face & 0xffffff, value * 0x010101);
            if gray <= 32 {
                assert!(gray.abs_diff(value) <= 3);
            }
        }
    }

    #[test]
    fn liquid_glass_bends_a_straight_line_near_the_rim() {
        let width = 184;
        let mut grid = vec![0; width * 100];
        for row in grid.chunks_exact_mut(width) {
            row[34..37].fill(0xffffff);
        }
        let lens = refract(grid, width);
        let peak = |row: usize| {
            (10..60)
                .max_by_key(|x| lens[row * width + x] & 255)
                .unwrap()
        };
        assert!((33..=36).contains(&peak(50)));
        assert!(peak(1) + 4 < peak(50));
        assert_eq!(peak(1), peak(98));
    }
}
