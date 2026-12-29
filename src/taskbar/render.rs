//! BatTray-style tiles and details. The layered surface handles DPI scaling.
use super::data::{Feed, Provider, Reading};
use super::glass;
use super::options::{Background, Options, Style, Theme, ACCENTS};
use super::{dialog, Widget};
use crate::controls::mix as blend;
use crate::gfx::{Align, Font, Graphics, Rect};
use crate::model::Credits;
use crate::timefmt::{format_clock, format_date_time, format_duration, now_unix};

pub(super) const FONTS: &[&str] = &["Segoe UI Variable Text", "Segoe UI", "Arial"];
pub const WIDTH: f32 = 368.;
pub const TIP_WIDTH: f32 = 300.;
pub const SETTINGS_HEIGHT: f32 = 465.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Appearance,
    Usage,
    UsageExpanded,
    Alerts,
    Resets,
    ClaudeReminder(super::options::ClaudeReminder),
    System,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Usage,
    Settings(Tab),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Open(Page),
    History(Provider),
    Expand(Provider),
    CreditHistory(bool),
    Day(Provider, usize),
    Set(Options),
    Float,
    Startup,
    Preview,
    ClaudeUsage,
    SaveReminder(Option<super::options::ClaudeReminder>),
    Check,
    Defaults,
    Exit,
}
pub type Hits = Vec<(Action, Rect)>;

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: u32,
    pub edge: u32,
    pub line: u32,
    pub ink: u32,
    pub muted: u32,
    pub track: u32,
    pub hover: u32,
    pub control: u32,
    pub accent: u32,
    pub light: bool,
    pub glass: bool,
}
impl Palette {
    pub fn new(opts: Options, dark: bool) -> Self {
        let accent = ACCENTS[opts.accent];
        match opts.theme {
            Theme::LiquidGlass => Self {
                // Keep text and solid swatches opaque. Only the material
                // behind them is composited with the desktop.
                paper: 0xFF0C_1422,
                edge: 0x55D9_EBFF,
                line: 0x26E1_EEFF,
                ink: 0xFFFF_FFFF,
                muted: 0xFFEB_F3FF,
                track: 0x8072_849D,
                hover: 0xC048_5C78,
                control: 0x6811_1B2F,
                accent,
                light: false,
                glass: true,
            },
            Theme::Light | Theme::Auto if opts.theme == Theme::Light || !dark => Self {
                paper: 0xFFF9_F9FA,
                edge: 0xFFC2_C4CC,
                line: 0xFFDC_DDE1,
                ink: 0xFF19_191C,
                muted: 0xFF53_5660,
                track: 0xFFDD_DDE2,
                hover: 0xFFE5_E6EB,
                control: 0xFFEF_EFF2,
                accent,
                light: true,
                glass: false,
            },
            _ => Self {
                paper: if opts.theme == Theme::Oled {
                    0xFF00_0000
                } else {
                    0xFF10_1012
                },
                edge: 0xFF3D_3F46,
                line: 0xFF2C_2D32,
                ink: 0xFFF7_F7F8,
                muted: 0xFFAD_AEB6,
                track: 0xFF30_3035,
                hover: 0xFF22_2225,
                control: 0xFF19_191D,
                accent,
                light: false,
                glass: false,
            },
        }
    }

    fn color(self, p: Provider, r: &Reading, opts: Options) -> u32 {
        if r.stale {
            return self.muted;
        }
        if self.glass {
            return if !opts.brand {
                blend(self.accent, self.ink, 0.72)
            } else {
                match p {
                    Provider::Codex => 0xFF81_E1FF,
                    Provider::Claude => 0xFFFF_BD9D,
                }
            };
        }
        if !opts.brand {
            return self.accent;
        }
        match (p, self.light) {
            (Provider::Codex, false) => 0xFF40_BDF5,
            (Provider::Codex, true) => 0xFF00_71A7,
            (Provider::Claude, false) => 0xFFF0_916E,
            (Provider::Claude, true) => 0xFFB5_421C,
        }
    }

    fn symbol_color(self, provider: Provider, accent: u32) -> u32 {
        match provider {
            Provider::Codex if self.light => 0xff00_0000,
            Provider::Codex => 0xffff_ffff,
            Provider::Claude => accent,
        }
    }

    fn surface(self, g: &Graphics, rect: Rect, backdrop: Option<&glass::Backdrop>) {
        if !self.glass {
            let radius = if rect.w == TIP_WIDTH { 4. } else { 8. };
            panel(g, rect, self.paper, self.edge, radius);
            return;
        }
        let radius = glass::radius(rect.w);
        let tint = blend(0xFF0D_1625, self.accent, 0.10) & 0x00FF_FFFF;
        let fill = if backdrop.is_some_and(|b| b.paint(g, rect, radius)) {
            [
                0x3069_87AB,
                0x2400_0000 | tint,
                0x150B_1226,
                0x1C00_0000 | tint,
                0x345B_7D9C,
            ]
        } else {
            // Preserve contrast if Windows cannot supply a backdrop.
            [
                0xDD30_3F55,
                0xE400_0000 | tint,
                0xE90D_1423,
                0xE414_1D30,
                0xDB00_0000 | tint,
            ]
        };
        g.gradient_panel(
            rect,
            radius,
            fill,
            [
                0xDEFF_FFFF,
                0x75E0_EFFF,
                0x38AC_C7E3,
                0x91C9_E5FF,
                0xD9FF_FFFF,
            ],
        );
        g.stroke_round_rect(0x26FF_FFFF, rect.inflate(-1.), radius - 1.);
    }
}

pub fn label(g: &Graphics, text: &str, font: &Font, color: u32, rect: Rect, align: Align) {
    g.set_clip(rect);
    g.text(text, font, color, rect, align, Align::Center);
    g.reset_clip();
}

pub fn panel(g: &Graphics, rect: Rect, fill: u32, edge: u32, radius: f32) {
    g.fill_round_rect(fill, rect, radius);
    g.stroke_round_rect(edge, rect, radius);
}

fn segments(g: &Graphics, r: Rect, count: i32, percent: Option<i32>, color: u32, track: u32) {
    let gap = if r.h < 5. { 1.3 } else { 2. };
    let pitch = (r.w + gap) / count as f32;
    let filled = (percent.unwrap_or(0) * count + 50) / 100;
    for i in 0..count {
        let cell = Rect::new(r.x + pitch * i as f32, r.y, pitch - gap, r.h);
        g.fill_rect(if i < filled { color } else { track }, cell);
    }
}

pub(super) fn symbol(g: &Graphics, provider: Provider, x: f32, y: f32, size: f32, ink: u32) {
    let s = size / 16.;
    let point = |a: f32, b: f32| (x + a * s, y + b * s);
    match provider {
        Provider::Codex => {
            // The 64px alpha plane from ChatGPT for Windows' chatgpt-tray-dark.ico.
            g.monochrome_icon(
                include_bytes!("chatgpt.alpha"),
                ink,
                Rect::new(x, y, size, size),
            );
        }
        Provider::Claude => {
            for i in 0..12 {
                let angle = (i as f32 + 0.15) * std::f32::consts::TAU / 12.;
                let radial = |radius: f32, offset: f32| {
                    let (dy, dx) = (angle + offset).sin_cos();
                    point(8. + radius * dx, 8. + radius * dy)
                };
                let length = [7.7, 7.1, 7.9, 7.3][i % 4];
                g.fill_polygon(
                    ink,
                    &[
                        point(8., 8.),
                        radial(2.8, -0.35),
                        radial(length, -0.087),
                        radial(length, 0.092),
                        radial(2.8, 0.35),
                    ],
                );
            }
            g.fill_ellipse(ink, Rect::new(x + 5.7 * s, y + 5.7 * s, 4.6 * s, 4.6 * s));
        }
    }
}

fn coins(g: &Graphics, x: f32, y: f32, color: u32) {
    g.stroke_ellipse(color, Rect::new(x, y, 10., 4.), 1.1);
    for offset in [3., 6.] {
        g.arc(color, Rect::new(x, y + offset, 10., 4.), 0., 180., 1.1);
    }
    for dx in [0., 10.] {
        g.line(color, (x + dx, y + 2.), (x + dx, y + 8.), 1.1);
    }
}

fn credits(reading: &Reading, opts: Options) -> Option<Credits> {
    if !opts.credits || reading.stale {
        return None;
    }
    reading.usage.as_ref()?.exhausted_credits(now_unix())
}

fn value(
    reading: &Reading,
    provider: Provider,
    opts: Options,
    compact: bool,
) -> (Option<i32>, String) {
    if let Some(balance) = credits(reading, opts) {
        return (None, balance.label(compact));
    }
    let percent = reading
        .window(opts.metric(provider))
        .map(|(w, _)| w.remaining_percent());
    let text = match percent {
        Some(value) => format!("{value}%"),
        None if reading.busy => "…".into(),
        None => "—".into(),
    };
    (percent, text)
}

pub fn layout(feed: &Feed, opts: Options) -> Vec<(Provider, Rect)> {
    let mut visible = feed.visible(opts.providers);
    if opts.claude_first {
        visible.reverse();
    }
    let mut x = 0.;
    visible
        .into_iter()
        .map(|p| {
            let width = if credits(feed.reading(p), opts).is_some() {
                91.
            } else {
                match opts.style {
                    Style::Full => 70.,
                    Style::Compact => 60.,
                    Style::Text => 63.,
                    Style::Ring => 79.,
                }
            };
            let r = Rect::new(x, 0., width, 36.);
            x += width + 6.;
            (p, r)
        })
        .collect()
}

fn tile_font() -> Option<Font> {
    // BatTray uses the same Segoe UI Bold face in full and compact tiles.
    // GDI+ needs a fraction more height to match its GDI digits at 125% DPI.
    Font::new(&["Segoe UI", "Segoe UI Variable Text", "Arial"], 13.1, true)
}

pub fn tiles(g: &Graphics, app: &Widget, hover: Option<Provider>) {
    let opts = app.options;
    let mut pal = app.palette();
    // Tile opacity is controlled independently by the Background setting.
    if opts.background == Background::Black || pal.glass {
        pal = Palette::new(
            Options {
                theme: if opts.background == Background::Black {
                    Theme::Oled
                } else {
                    Theme::Dark
                },
                ..opts
            },
            true,
        );
    }
    let compact = opts.style == Style::Compact;
    let Some(font) = tile_font() else {
        return;
    };
    for &(p, r) in &app.layout {
        let reading = app.feed.reading(p);
        let (percent, text) = value(reading, p, opts, true);
        let balance = credits(reading, opts).is_some();
        let color = pal.color(p, reading, opts);
        let hot = hover == Some(p);
        let (fill, edge) = match opts.background {
            // Nonzero alpha keeps the entire transparent tile clickable.
            Background::Clear => (if hot { 0x205F_6570 } else { 0x0100_0000 }, 0x0100_0000),
            Background::Tint => (
                (pal.paper & 0x00FF_FFFF) | if hot { 0xDA00_0000 } else { 0x9900_0000 },
                (pal.edge & 0x00FF_FFFF) | 0x6600_0000,
            ),
            Background::Black => (if hot { 0xFF11_1111 } else { 0xFF00_0000 }, 0xFF00_0000),
            Background::Solid => (
                if hot { pal.hover } else { pal.paper },
                if hot { pal.edge } else { pal.line },
            ),
        };
        panel(g, r, fill, edge, 4.);
        let bar = !balance && matches!(opts.style, Style::Full | Style::Compact);
        let cy = if bar { 15.5 } else { 18. };
        let ink = if reading.stale { pal.muted } else { pal.ink };
        if balance {
            symbol(g, p, r.x + 5.5, cy - 8., 16., pal.symbol_color(p, color));
            coins(g, r.x + 26., cy - 5., color);
            label(
                g,
                &text,
                &font,
                ink,
                Rect::new(r.x + 38., 5., r.w - 41., 26.),
                Align::Center,
            );
            continue;
        }
        let ring = opts.style == Style::Ring;
        let size = if compact {
            13.
        } else if p == Provider::Codex {
            16.
        } else {
            15.
        };
        let cx = r.x
            + if ring {
                20.
            } else if compact {
                12.
            } else {
                15.
            };
        let bar_ink = if percent.is_some_and(|n| n <= 10) && !reading.stale {
            0xFFF5_5866
        } else {
            color
        };
        if ring {
            let ring = Rect::new(cx - 12.5, cy - 12.5, 25., 25.);
            g.stroke_ellipse(pal.track, ring, 2.4);
            if let Some(n) = percent.filter(|n| *n > 0) {
                g.arc(bar_ink, ring, -90., 3.6 * n as f32, 2.4);
            }
        }
        symbol(
            g,
            p,
            cx - size / 2.,
            cy - size / 2.,
            size,
            pal.symbol_color(p, color),
        );
        let x = cx + if ring { 15. } else { size / 2. + 1. };
        label(
            g,
            &text,
            &font,
            ink,
            Rect::new(x, cy.round() - 12., r.right() - x - 3., 24.),
            Align::Center,
        );
        if bar {
            segments(
                g,
                Rect::new(r.x + 6., 29., r.w - 12., 3.2),
                8,
                percent,
                bar_ink,
                pal.track,
            );
        }
    }
}

fn window_name(weekly: bool) -> &'static str {
    if weekly {
        "Weekly"
    } else {
        "5-hour"
    }
}

fn missing(provider: Provider, reading: &Reading) -> &'static str {
    if reading.busy {
        "Checking limits…"
    } else if reading.usage.is_some() {
        "Waiting for new limits"
    } else if provider == Provider::Claude {
        "No reading · Check Claude CLI sign-in"
    } else {
        "No reading · Check Codex CLI sign-in"
    }
}

fn account(app: &Widget, p: Provider) -> Option<&str> {
    app.options.emails.then(|| app.accounts.email(p)).flatten()
}

fn email_line(g: &Graphics, email: &str, r: Rect, ink: u32, preferred: f32) {
    for size in [preferred, 11., 10., 9., 8.5] {
        if let Some(font) = Font::new(FONTS, size, false) {
            if g.measure(email, &font).0 <= r.w || size == 8.5 {
                label(g, email, &font, ink, r, Align::Near);
                break;
            }
        }
    }
}

fn detail(app: &Widget, p: Provider, short: bool) -> String {
    let r = app.feed.reading(p);
    let opts = app.options;
    if let Some(c) = credits(r, opts) {
        return if short {
            format!("{} credits remaining", c.label(false))
        } else {
            "Codex credits remaining".into()
        };
    }
    let Some((w, weekly)) = r.window(opts.metric(p)) else {
        return missing(p, r).into();
    };
    let mut text = window_name(weekly).to_owned();
    if let Some(reset) = w.resets_at.filter(|_| opts.resets) {
        let now = now_unix();
        let eta = format_duration(reset - now);
        text.push_str(&if short {
            format!(" · Resets in {eta}")
        } else {
            format!(" · Resets {} ({eta})", format_date_time(reset, now))
        });
    } else {
        text.push_str(" allowance remaining");
    }
    text
}

fn estimate(app: &Widget, p: Provider) -> &str {
    let r = app.feed.reading(p);
    if !app.options.estimates || credits(r, app.options).is_some() {
        return "";
    }
    r.window(app.options.metric(p))
        .map(|(_, weekly)| app.history.forecast(p, weekly))
        .unwrap_or("")
}

/// A hover card can be smaller than a menu with clickable controls.
/// Only shrink on a secondary display already adjusted for less work space.
pub fn tip_scale(panel_scale: f32) -> f32 {
    if panel_scale < 1. {
        panel_scale * 8. / 9.
    } else {
        panel_scale
    }
}

pub fn tip_height(app: &Widget, p: Provider) -> f32 {
    60. + if account(app, p).is_some() { 17. } else { 0. }
        + if estimate(app, p).is_empty() { 0. } else { 17. }
}

pub fn tip(g: &Graphics, app: &Widget, p: Provider) {
    let scale = tip_scale(app.panel_scale());
    let compact = scale < 1.;
    let title_px = if compact { 13. } else { 14. };
    let body_px = if compact { 11.75 } else { 13. };
    let email_px = if compact { body_px } else { 12.5 };
    let Some(bold) = Font::new(FONTS, 12.5_f32.max(title_px / scale), true) else {
        return;
    };
    let Some(small) = Font::new(FONTS, 11.7_f32.max(body_px / scale), false) else {
        return;
    };
    let pal = app.palette();
    let r = app.feed.reading(p);
    let color = pal.color(p, r, app.options);
    let (percent, mut text) = value(r, p, app.options, false);
    let h = tip_height(app, p);
    pal.surface(g, Rect::new(0., 0., TIP_WIDTH, h), app.backdrop.as_ref());
    g.fill_rect(color, Rect::new(6., 8., 1.6, h - 16.));
    let title = if r.stale && r.usage.is_some() {
        format!("{} · Last known", p.name())
    } else {
        p.name().into()
    };
    if credits(r, app.options).is_some() {
        text = "Credits".into();
    }
    label(
        g,
        &title,
        &bold,
        pal.ink,
        Rect::new(15., 6., 189., 18.),
        Align::Near,
    );
    label(
        g,
        &text,
        &bold,
        color,
        Rect::new(TIP_WIDTH - 91., 6., 78., 18.),
        Align::Far,
    );
    let row = |y| Rect::new(15., y, TIP_WIDTH - 28., 17.);
    let mut y = 24.;
    if let Some(email) = account(app, p) {
        email_line(g, email, row(y), pal.muted, 11.5_f32.max(email_px / scale));
        y += 17.;
    }
    label(
        g,
        &detail(app, p, true),
        &small,
        pal.muted,
        row(y),
        Align::Near,
    );
    label(
        g,
        estimate(app, p),
        &small,
        pal.muted,
        row(y + 17.),
        Align::Near,
    );
    if percent.is_some() {
        segments(
            g,
            Rect::new(15., h - 14., TIP_WIDTH - 28., 5.),
            12,
            percent,
            color,
            pal.track,
        );
    }
}

fn other_window(app: &Widget, p: Provider) -> Option<(&crate::model::LimitWindow, bool)> {
    let reading = app.feed.reading(p);
    if credits(reading, app.options).is_some() {
        return None;
    }
    let usage = reading.usage.as_ref()?;
    let (_, weekly) = reading.window(app.options.metric(p))?;
    Some((
        if weekly {
            usage.five_hour.as_ref()?
        } else {
            usage.weekly.as_ref()?
        },
        !weekly,
    ))
}

fn banked(app: &Widget, p: Provider) -> Option<String> {
    if p != Provider::Codex {
        return None;
    }
    let usage = app.feed.banked.latest()?;
    let n = usage.reset_count.unwrap_or(0).max(usage.resets.len());
    if n == 0 {
        return None;
    }
    let mut text = format!("{n} {} available", if n == 1 { "reset" } else { "resets" });
    if let Some(end) = usage.resets.first().and_then(|reset| reset.expires_at) {
        text.push_str(&format!(
            " · Next expires {}",
            format_date_time(end, now_unix())
        ));
    }
    Some(text)
}

const DAILY_HEIGHT: f32 = 115.;

fn daily_available(app: &Widget, p: Provider) -> bool {
    app.options.history
        && (app
            .feed
            .reading(p)
            .usage
            .as_ref()
            .is_some_and(|u| u.weekly.is_some())
            || has_credit_history(app, p))
}

fn has_credit_history(app: &Widget, p: Provider) -> bool {
    p == Provider::Codex
        && (app.history.credits().iter().flatten().any(|v| *v > 0.)
            || credits(&app.feed.codex, app.options).is_some())
}

fn row_height(app: &Widget, p: Provider) -> f32 {
    let mut h = 91.;
    if account(app, p).is_some() {
        h += 17.;
    }
    if !estimate(app, p).is_empty() {
        h += 18.;
    }
    if other_window(app, p).is_some() {
        h += if app.options.estimates { 36. } else { 18. };
    }
    if daily_available(app, p) && app.expanded == Some(p) {
        h += DAILY_HEIGHT;
    }
    if banked(app, p).is_some() {
        h += 18.;
    }
    h
}

pub fn height(app: &Widget, page: Page) -> f32 {
    match page {
        Page::Settings(_) => SETTINGS_HEIGHT,
        Page::Usage => {
            48. + app
                .layout
                .iter()
                .map(|(p, _)| row_height(app, *p))
                .sum::<f32>()
        }
    }
}

fn daily(
    g: &Graphics,
    app: &Widget,
    p: Provider,
    y: f32,
    color: u32,
    small: &Font,
    hits: &mut Hits,
) {
    let pal = app.palette();
    let show_credits = has_credit_history(app, p)
        && app.credit_history.unwrap_or_else(|| {
            credits(&app.feed.codex, app.options).is_some()
                || app.history.credits()[6].is_some_and(|v| v > 0.)
        });
    if has_credit_history(app, p) {
        for (i, name) in ["Weekly", "Credits"].into_iter().enumerate() {
            let action = Action::CreditHistory(i == 1);
            let r = Rect::new(95. + i as f32 * 56., y - 26., 54., 21.);
            let selected = show_credits == (i == 1);
            if selected || app.hot == Some(action) {
                g.fill_round_rect(pal.hover, r, 4.);
            }
            label(
                g,
                name,
                small,
                if selected { color } else { pal.muted },
                r,
                Align::Center,
            );
            hits.push((action, r));
        }
    }
    let days = if show_credits {
        app.history.credits()
    } else {
        app.history.daily(p)
    };
    let peak = days.iter().flatten().copied().fold(0.001f64, f64::max);
    let mut detail = if show_credits {
        "Credits used · Last 7 days"
    } else {
        "Weekly allowance used · Last 7 days"
    };
    for dy in [37., 58., 79.] {
        g.fill_rect(pal.line, Rect::new(16., y + dy, WIDTH - 32., 0.8));
    }
    for (i, day) in days.iter().enumerate() {
        let action = Action::Day(p, i);
        let area = Rect::new(16. + i as f32 * 48., y + 20., 48., 81.);
        hits.push((action, area));
        let hot = app.hot == Some(action);
        if hot {
            detail = app.history.day_detail(p, i, show_credits);
        }
        let h = (day.unwrap_or(0.) / peak * 42.).max(1.5) as f32;
        let fill = if hot {
            pal.ink
        } else if day.is_none() {
            pal.track
        } else {
            color
        };
        g.fill_round_rect(fill, Rect::new(area.x + 10., y + 80. - h, 28., h), 1.);
        let value = match day {
            None => "—".to_string(),
            Some(n) if show_credits => Credits::Balance(*n).label(*n >= 1000.),
            Some(n) if *n > 0. && *n < 0.1 => "<0.1%".to_string(),
            Some(n) if n.fract().abs() > 0.001 => format!("{n:.1}%"),
            Some(n) => format!("{n:.0}%"),
        };
        label(
            g,
            &value,
            small,
            if hot { pal.ink } else { pal.muted },
            Rect::new(area.x, y + 61. - h, 48., 18.),
            Align::Center,
        );
        label(
            g,
            app.history.day_label(p, i),
            small,
            if hot { color } else { pal.muted },
            Rect::new(area.x, y + 83., 48., 18.),
            Align::Center,
        );
    }
    label(
        g,
        detail,
        small,
        pal.muted,
        Rect::new(16., y, 336., 18.),
        Align::Near,
    );
}

fn usage(g: &Graphics, app: &Widget, title: &Font, small: &Font, hits: &mut Hits) {
    let Some(large) = Font::new(FONTS, 18., true) else {
        return;
    };
    let opts = app.options;
    let pal = app.palette();
    label(
        g,
        "Usage remaining",
        title,
        pal.ink,
        Rect::new(16., 0., 245., 45.),
        Align::Near,
    );
    let mut y = 46.;
    for &(p, _) in &app.layout {
        let end = y + row_height(app, p);
        let r = app.feed.reading(p);
        let color = pal.color(p, r, opts);
        let (percent, text) = value(r, p, opts, false);
        let mut name = p.name().to_string();
        if r.stale && r.usage.is_some() {
            name.push_str(" · Last known");
        }
        // The icon belongs to the title line. Details share the bar's margin.
        symbol(g, p, 16., y + 11., 14., pal.symbol_color(p, color));
        label(
            g,
            &name,
            title,
            pal.ink,
            Rect::new(36., y + 7., 174., 22.),
            Align::Near,
        );
        let chart = Rect::new(322., y + 6., 30., 28.);
        hits.push((Action::History(p), chart));
        let hot = app.hot == Some(Action::History(p));
        if hot {
            g.fill_round_rect(pal.hover, chart, 4.);
        }
        for (dx, h) in [(0., 6.), (5., 10.), (10., 14.)] {
            let x = chart.x + 10. + dx;
            g.line(
                if hot { color } else { pal.muted },
                (x, y + 26. - h),
                (x, y + 26.),
                2.4,
            );
        }
        let amount = Rect::new(210., y + 5., 104., 27.);
        let showing_credits = credits(r, opts).is_some();
        if showing_credits {
            let left = amount.right() - g.measure(&text, &large).0.min(amount.w);
            coins(g, left - 16., y + 13.5, color);
        }
        label(g, &text, &large, color, amount, Align::Far);
        let row = |y| Rect::new(16., y, WIDTH - 32., 18.);
        let can_expand = daily_available(app, p);
        let expanded = can_expand && app.expanded == Some(p);
        let footer = end - if expanded { DAILY_HEIGHT } else { 0. };
        if let Some(usage) = &r.usage {
            if opts.updated {
                let updated = format!("Updated {}", format_clock(usage.updated_at));
                label(g, &updated, small, pal.muted, row(footer - 25.), Align::Far);
            }
        }
        let action = if can_expand {
            Action::Expand(p)
        } else {
            Action::History(p)
        };
        let target = Rect::new(14., footer - 28., if can_expand { 78. } else { 105. }, 24.);
        let ink = if app.hot == Some(action) {
            pal.ink
        } else {
            pal.muted
        };
        if can_expand {
            let mid = target.y + 12.;
            let d = if expanded { -2. } else { 2. };
            g.polyline(ink, &[(17., mid - d), (21., mid + d), (25., mid - d)], 1.35);
        }
        label(
            g,
            if can_expand {
                "History"
            } else {
                "Open history"
            },
            small,
            ink,
            Rect::new(if can_expand { 31. } else { 16. }, target.y, 85., 24.),
            Align::Near,
        );
        hits.push((action, target));
        y += 28.;
        if let Some(email) = account(app, p) {
            email_line(
                g,
                email,
                Rect::new(16., y, WIDTH - 32., 17.),
                pal.muted,
                11.5_f32.max(12.5 / app.panel_scale()),
            );
            y += 17.;
        }
        label(
            g,
            &detail(app, p, false),
            small,
            pal.muted,
            row(y),
            Align::Near,
        );
        y += 22.;
        if !showing_credits {
            segments(
                g,
                Rect::new(16., y, WIDTH - 32., 7.),
                20,
                percent,
                color,
                pal.track,
            );
        }
        y += 10.;
        let forecast = estimate(app, p);
        if !forecast.is_empty() {
            label(g, forecast, small, pal.ink, row(y), Align::Near);
            y += 18.;
        }
        if let Some((window, weekly)) = other_window(app, p) {
            let mut other = format!(
                "{} · {}% remaining",
                window_name(weekly),
                window.remaining_percent()
            );
            if let Some(reset) = window.resets_at.filter(|_| opts.resets) {
                other.push_str(&format!(
                    " · Resets in {}",
                    format_duration(reset - now_unix())
                ));
            }
            label(g, &other, small, pal.muted, row(y), Align::Near);
            y += 18.;
            if opts.estimates {
                label(
                    g,
                    app.history.forecast(p, weekly),
                    small,
                    pal.ink,
                    row(y),
                    Align::Near,
                );
                y += 18.;
            }
        }
        if let Some(resets) = banked(app, p) {
            label(g, &resets, small, pal.muted, row(y), Align::Near);
        }
        if expanded {
            daily(g, app, p, footer, color, small, hits);
        }
        y = end;
        g.fill_rect(pal.line, Rect::new(16., y - 1., WIDTH - 32., 0.9));
    }
}

fn refresh_icon(g: &Graphics, app: &Widget, pal: Palette, ink: u32, cx: f32, cy: f32) {
    let radius = 5.5;
    let circle = Rect::new(cx - radius, cy - radius, radius * 2., radius * 2.);
    if app.feed.refreshing() {
        let phase = app
            .spinner
            .map_or(0., |start| (start.elapsed().as_secs_f32() / 0.9).fract());
        let accent = blend(pal.accent, pal.ink, 0.25);
        g.stroke_ellipse(blend(pal.paper, accent, 0.25), circle, 1.8);
        g.arc(accent, circle, (phase - 0.25) * 360., 360. * 0.36, 1.8);
        return;
    }
    // Follow the tangent at 315 degrees into the tip of the arrow.
    g.arc(ink, circle, 22.5, 292.5, 1.35);
    let d = radius * std::f32::consts::FRAC_1_SQRT_2;
    let tip = (cx + d + 2., cy - d + 2.);
    g.line(ink, (cx + d, cy - d), tip, 1.35);
    g.line(ink, (tip.0 - 4., tip.1), tip, 1.35);
    g.line(ink, (tip.0, tip.1 - 4.), tip, 1.35);
}

pub fn flyout(g: &Graphics, app: &Widget, page: Page) -> Hits {
    let mut hits = vec![];
    let Some(title) = Font::new(FONTS, 15., true) else {
        return hits;
    };
    let Some(small) = Font::new(FONTS, 12_f32.max(12.5 / app.panel_scale()), false) else {
        return hits;
    };
    let pal = app.palette();
    pal.surface(
        g,
        Rect::new(0., 0., WIDTH, height(app, page)),
        app.backdrop.as_ref(),
    );
    g.fill_rect(pal.edge, Rect::new(1., 45., WIDTH - 2., 0.85));
    if let Page::Settings(tab) = page {
        return dialog::draw(g, app, tab);
    }
    usage(g, app, &title, &small, &mut hits);
    for (action, x) in [
        (Action::Refresh, WIDTH - 74.),
        (Action::Open(Page::Settings(Tab::Appearance)), WIDTH - 44.),
    ] {
        let r = Rect::new(x, 9., 28., 28.);
        hits.push((action, r));
        let hover = if action == Action::Refresh {
            app.refresh_hover_amount()
        } else if app.hot == Some(action) {
            1.
        } else {
            0.
        };
        let ink = blend(pal.muted, pal.ink, hover);
        if hover > 0. {
            let (base, radius) = if pal.glass {
                (pal.hover & 0x00FF_FFFF, 14.)
            } else {
                (pal.paper, 3.)
            };
            g.fill_round_rect(blend(base, pal.hover, hover), r, radius);
        }
        let (cx, cy) = (x + 14., r.y + 14.);
        if action == Action::Refresh {
            refresh_icon(g, app, pal, ink, cx, cy);
        } else {
            for (x, y) in [(cx + 2., cy - 2.9), (cx - 2., cy + 2.9)] {
                g.line(ink, (cx - 5.5, y), (x - 1.9, y), 1.35);
                g.line(ink, (x + 1.9, y), (cx + 5.5, y), 1.35);
                g.stroke_ellipse(ink, Rect::new(x - 1.9, y - 1.9, 3.8, 3.8), 1.35);
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LimitWindow, Usage, FIVE_HOUR_MINUTES, WEEKLY_MINUTES};
    use crate::settings::IconMetric;
    use crate::taskbar::data::Providers;

    #[test]
    fn taskbar_values_fit_the_narrowest_tiles() {
        use crate::gfx::{tests::Canvas, GdiPlus};

        let _gdi = GdiPlus::start().unwrap();
        let canvas = Canvas::new(100, 36);
        let g = canvas.graphics();
        let font = tile_font().unwrap();
        // Text style leaves 36 logical pixels beside the Codex icon.
        let (width, height) = g.measure("100%", &font);
        assert!(width <= 36. && height <= 24.);
        for balance in [0.001, 99_999., 100_000.] {
            let label = Credits::Balance(balance).label(true);
            assert!(g.measure(&label, &font).0 <= 50., "{label}");
        }
    }

    #[test]
    fn compact_hover_cards_preserve_primary_size_and_fit_long_estimates() {
        use crate::gfx::{tests::Canvas, GdiPlus};
        let _gdi = GdiPlus::start().unwrap();
        let canvas = Canvas::new(250, 78);
        let scale = tip_scale(90. / 96.);
        assert_eq!((TIP_WIDTH * scale).round(), 250.);
        assert_eq!((94. * scale).round(), 78.);
        assert_eq!(tip_scale(1.), 1.);
        assert_eq!((TIP_WIDTH * tip_scale(1.25)).round(), 375.);
        let font = Font::new(FONTS, 11.75 / scale, false).unwrap();
        assert!(
            canvas
                .graphics()
                .measure("Estimated: 2027-01-02, 11:59 PM (5d 17h)", &font)
                .0
                <= TIP_WIDTH - 28.
        );
    }

    #[test]
    fn liquid_glass_keeps_text_legible_on_bright_desktops() {
        use crate::gfx::{tests::Canvas, GdiPlus};
        use crate::settings_view::contrast_ratio;

        let _gdi = GdiPlus::start().unwrap();
        let canvas = Canvas::new(WIDTH as i32, SETTINGS_HEIGHT as i32);
        let rect = Rect::new(0., 0., WIDTH, SETTINGS_HEIGHT);
        let white = glass::Backdrop::solid(0xffffff);
        for accent in 0..ACCENTS.len() {
            let opts = Options {
                theme: Theme::LiquidGlass,
                accent,
                ..Options::defaults()
            };
            let pal = Palette::new(opts, false);
            let reading = Reading::default();
            let colors = [
                pal.ink,
                pal.muted,
                pal.color(Provider::Codex, &reading, opts),
                pal.color(Provider::Claude, &reading, opts),
                pal.color(
                    Provider::Codex,
                    &reading,
                    Options {
                        brand: false,
                        ..opts
                    },
                ),
            ];
            for backdrop in [Some(&white), None] {
                {
                    let g = canvas.graphics();
                    g.clear(0xffffffff);
                    pal.surface(&g, rect, backdrop);
                }
                for y in 14..SETTINGS_HEIGHT as i32 - 14 {
                    let background = canvas.pixel(184, y);
                    for ink in colors {
                        assert_eq!(ink >> 24, 255);
                        let ratio = contrast_ratio(ink, background);
                        assert!(ratio >= 4.5, "{ink:x} on {background:x} at {y}: {ratio}");
                    }
                }
            }
        }
        canvas.graphics().clear(0);
        Palette::new(
            Options {
                theme: Theme::LiquidGlass,
                ..Options::defaults()
            },
            true,
        )
        .surface(&canvas.graphics(), rect, Some(&white));
        assert_eq!(canvas.pixel(0, 0) >> 24, 0);
        assert!((1..255).contains(&(canvas.pixel(184, 230) >> 24)));
    }

    #[test]
    fn five_hour_exhaustion_shows_credits_even_with_weekly_allowance_left() {
        let now = now_unix();
        let window = |used_percent, window_minutes| {
            Some(LimitWindow {
                used_percent,
                window_minutes,
                resets_at: Some(now + 3600),
            })
        };
        let mut usage = Usage::from_windows(
            now,
            window(100., FIVE_HOUR_MINUTES),
            window(24., WEEKLY_MINUTES),
        );
        usage.credits = Some(Credits::Balance(23.5));
        let mut feed = Feed::new();
        feed.codex.usage = Some(usage);
        let mut opts = Options {
            providers: Providers::Active,
            credits: true,
            ..Options::defaults()
        };
        for metric in [IconMetric::Auto, IconMetric::Weekly, IconMetric::FiveHour] {
            opts.codex = metric;
            assert_eq!(
                value(&feed.codex, Provider::Codex, opts, true),
                (None, "23".into())
            );
            assert_eq!(
                value(&feed.codex, Provider::Codex, opts, false),
                (None, "23.50".into())
            );
            assert_eq!(layout(&feed, opts)[0].1.w, 91.);
        }
        opts.credits = false;
        assert_eq!(value(&feed.codex, Provider::Codex, opts, true).0, Some(0));
        opts.credits = true;
        feed.codex.usage.as_mut().unwrap().five_hour = window(0., FIVE_HOUR_MINUTES);
        assert_eq!(value(&feed.codex, Provider::Codex, opts, true).0, Some(100));
    }
}
