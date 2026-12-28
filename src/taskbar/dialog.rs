//! Drawing and hit targets are generated together so a change in the number
//! of monitors or selected provider never leaves stale buttons behind.
use super::data::Providers;
use super::options::Chime;
use super::options::{
    Animations, Background, ClaudeReminder, Options, Style, Theme, ACCENTS, CRITICAL_LEVELS,
    INTERVALS, LOW_LEVELS, SCALES,
};
use super::render::{label, panel, Action, Hits, Page, Palette, Tab, WIDTH};
use super::{anchor, Widget};
use crate::gfx::{Align, Font, Graphics, Rect};
use crate::settings::{ForecastMethod, IconMetric, QuietHoursMode};
use crate::timefmt::{format_date_time, now_unix};
use crate::version;

struct Form<'a> {
    g: &'a Graphics,
    pal: Palette,
    body: Font,
    bold: Font,
    hot: Option<Action>,
    hits: Hits,
    y: f32,
}

impl Form<'_> {
    fn row(&mut self, name: &str) -> f32 {
        let y = self.y;
        label(
            self.g,
            name,
            &self.body,
            self.pal.ink,
            Rect::new(16., y, WIDTH - 32., 34.),
            Align::Near,
        );
        self.y += 34.;
        self.g
            .fill_rect(self.pal.line, Rect::new(16., self.y, WIDTH - 32., 0.8));
        y
    }
    fn button(&mut self, text: &str, rect: Rect, action: Action, selected: bool) {
        let p = self.pal;
        let hot = self.hot == Some(action);
        let (bg, fg, border) = if selected {
            (p.ink, p.paper, p.ink)
        } else if hot {
            (p.hover, p.ink, p.muted)
        } else {
            (p.control, p.ink, p.edge)
        };
        panel(self.g, rect, bg, border, 3.);
        label(self.g, text, &self.bold, fg, rect, Align::Center);
        self.hits.push((action, rect));
    }
    fn toggle(&mut self, name: &str, on: bool, action: Action) {
        let y = self.row(name);
        let r = Rect::new(316., y + 8., 36., 18.);
        let fill = if on { self.pal.accent } else { self.pal.track };
        self.g.fill_round_rect(fill, r, 3.);
        if self.hot == Some(action) {
            self.g.stroke_round_rect(self.pal.muted, r, 3.);
        }
        self.g.fill_round_rect(
            if on { 0xFFFF_FFFF } else { self.pal.muted },
            Rect::new(if on { 336.5 } else { 318.5 }, y + 10.5, 13., 13.),
            2.,
        );
        self.hits.push((action, Rect::new(16., y + 1., 336., 32.)));
    }
    fn choices<T: Copy + PartialEq>(
        &mut self,
        name: &str,
        values: &[T],
        names: &[&str],
        current: T,
        width: f32,
        change: impl Fn(T) -> Action,
    ) {
        let y = self.row(name);
        let x = WIDTH - 16. - (width + 4.) * values.len() as f32 + 4.;
        for (i, (&v, text)) in values.iter().zip(names).enumerate() {
            self.button(
                text,
                Rect::new(x + i as f32 * (width + 4.), y + 5., width, 24.),
                change(v),
                current == v,
            );
        }
    }
    fn text(&self, text: &str, y: f32) {
        self.g.text_wrapped(
            text,
            &self.body,
            self.pal.muted,
            Rect::new(16., y, 336., 51.),
        );
    }
}

pub fn draw(g: &Graphics, app: &Widget, tab: Tab) -> Hits {
    let font = |size, bold| Font::new(super::render::FONTS, size, bold);
    let (Some(body), Some(bold), Some(title)) = (
        font(12., false),
        Font::new(
            &[
                "Segoe UI Variable Text Semibold",
                "Segoe UI Semibold",
                "Segoe UI",
            ],
            11.5,
            false,
        ),
        font(15., true),
    ) else {
        return vec![];
    };
    let o = app.options;
    let p = app.palette();
    let mut f = Form {
        g,
        pal: p,
        body,
        bold,
        hot: app.hot,
        hits: vec![],
        y: 80.,
    };
    let editing = matches!(tab, Tab::ClaudeReminder(_));
    let back = Action::Open(if editing {
        Page::Settings(Tab::Resets)
    } else {
        Page::Usage
    });
    f.hits.push((back, Rect::new(8., 6., 32., 32.)));
    if app.hot == Some(back) {
        g.fill_round_rect(p.hover, f.hits[0].1, 4.);
    }
    g.line(p.muted, (18., 22.), (30., 22.), 1.3);
    g.polyline(p.muted, &[(23., 17.), (18., 22.), (23., 27.)], 1.3);
    label(
        g,
        "Settings",
        &title,
        p.ink,
        Rect::new(46., 0., 155., 45.),
        Align::Near,
    );
    let heading = if app.temporarily_floating() {
        "Waiting for taskbar".to_owned()
    } else {
        version::display(&version::current())
    };
    label(
        g,
        &heading,
        &f.bold,
        p.muted,
        Rect::new(198., 0., 154., 45.),
        Align::Far,
    );
    let mut x = 0.;
    for (t, name, width) in [
        (Tab::Appearance, "Appearance", 92.),
        (Tab::Usage, "Usage", 68.),
        (Tab::Alerts, "Alerts", 66.),
        (Tab::Resets, "Resets", 68.),
        (Tab::System, "System", 74.),
    ] {
        let r = Rect::new(x, 46., width, 33.);
        let action = Action::Open(Page::Settings(t));
        let selected = t == tab || (editing && t == Tab::Resets);
        if selected {
            g.fill_rect(p.accent, Rect::new(x + 6., 77., width - 12., 2.));
        }
        label(
            g,
            name,
            &f.bold,
            if selected || app.hot == Some(action) {
                p.ink
            } else {
                p.muted
            },
            r,
            Align::Center,
        );
        f.hits.push((action, r));
        x += width;
    }
    g.fill_rect(p.line, Rect::new(1., 79., 366., 0.8));
    // These controls carry the complete next value, including untouched fields.
    let change = |opts| Action::Set(opts);
    match tab {
        Tab::Appearance => {
            f.choices(
                "Theme",
                &[Theme::Auto, Theme::Dark, Theme::Light, Theme::Oled],
                &["Auto", "Dark", "Light", "OLED"],
                o.theme,
                49.,
                |theme| change(Options { theme, ..o }),
            );
            let y = f.row("Accent");
            for (i, c) in ACCENTS.iter().enumerate() {
                let x = 202. + i as f32 * 28.;
                let r = Rect::new(x - 8., y + 9., 16., 16.);
                let act = change(Options { accent: i, ..o });
                g.fill_ellipse(*c, r);
                if i == o.accent || app.hot == Some(act) {
                    g.stroke_ellipse(p.ink, r.inflate(2.5), 1.);
                }
                f.hits.push((act, r.inflate(5.)));
            }
            f.choices(
                "Background",
                &[
                    Background::Clear,
                    Background::Tint,
                    Background::Solid,
                    Background::Black,
                ],
                &["Clear", "Tint", "Solid", "Black"],
                o.background,
                51.,
                |background| change(Options { background, ..o }),
            );
            f.choices(
                "Style",
                &[Style::Full, Style::Compact, Style::Text, Style::Ring],
                &["Full", "Compact", "Text", "Ring"],
                o.style,
                59.,
                |style| change(Options { style, ..o }),
            );
            f.choices(
                "Scale",
                &SCALES,
                &["Small", "Normal", "Large"],
                o.scale,
                57.,
                |scale| change(Options { scale, ..o }),
            );
            f.choices(
                "Position",
                &[Some(true), Some(false), None],
                &["Dock left", "Dock right", "Floating"],
                o.floating.is_none().then_some(o.left),
                76.,
                |side| match side {
                    Some(left) => change(Options {
                        left,
                        floating: None,
                        ..o
                    }),
                    None => Action::Float,
                },
            );
            if o.floating.is_some() {
                f.toggle(
                    "Always on top",
                    o.always_on_top,
                    change(Options {
                        always_on_top: !o.always_on_top,
                        ..o
                    }),
                );
                f.row("Drag to move. Drop on a taskbar to dock.");
            } else {
                let count = anchor::monitor_count().max(1);
                let y = f.row("Monitor");
                let selected = if o.monitor > count { 1 } else { o.monitor };
                let extra = (count - 1).min(4);
                let x = WIDTH - 16. - 123. - (extra as f32 * 40.);
                for (i, text, w, dx) in [(0, "All", 50., 0.), (1, "Primary", 69., 54.)] {
                    f.button(
                        text,
                        Rect::new(x + dx, y + 5., w, 24.),
                        change(Options { monitor: i, ..o }),
                        selected == i,
                    );
                }
                for i in 0..extra {
                    let n = 2 + i;
                    f.button(
                        &n.to_string(),
                        Rect::new(x + 127. + 40. * i as f32, y + 5., 36., 24.),
                        change(Options { monitor: n, ..o }),
                        selected == n,
                    );
                }
                let y = f.row("Edge offset");
                f.button(
                    "−",
                    Rect::new(222., y + 5., 32., 24.),
                    change(Options {
                        inset: (o.inset - 5).max(0),
                        ..o
                    }),
                    false,
                );
                label(
                    g,
                    &format!("{} px", o.inset),
                    &f.body,
                    p.ink,
                    Rect::new(254., y, 66., 34.),
                    Align::Center,
                );
                f.button(
                    "+",
                    Rect::new(320., y + 5., 32., 24.),
                    change(Options {
                        inset: (o.inset + 5).min(100),
                        ..o
                    }),
                    false,
                );
            }
            f.toggle(
                "Provider colors",
                o.brand,
                change(Options {
                    brand: !o.brand,
                    ..o
                }),
            );
            f.toggle(
                "Show hover details",
                o.tips,
                change(Options { tips: !o.tips, ..o }),
            );
        }
        Tab::Usage => {
            f.choices(
                "Providers",
                &[
                    Providers::Both,
                    Providers::Codex,
                    Providers::Claude,
                    Providers::Active,
                ],
                &["Both", "Codex", "Claude", "Active"],
                o.providers,
                55.,
                |providers| change(Options { providers, ..o }),
            );
            f.choices(
                "First tile",
                &[false, true],
                &["Codex", "Claude"],
                o.claude_first,
                64.,
                |claude_first| change(Options { claude_first, ..o }),
            );
            let metrics = [IconMetric::Auto, IconMetric::Weekly, IconMetric::FiveHour];
            let names = ["Auto", "Weekly", "5-hour"];
            f.choices("Codex limit", &metrics, &names, o.codex, 61., |codex| {
                change(Options { codex, ..o })
            });
            f.choices("Claude limit", &metrics, &names, o.claude, 61., |claude| {
                change(Options { claude, ..o })
            });
            f.toggle(
                "Switch to Codex credits at 0%",
                o.credits,
                change(Options {
                    credits: !o.credits,
                    ..o
                }),
            );
            f.toggle(
                "Show account emails in details",
                o.emails,
                change(Options {
                    emails: !o.emails,
                    ..o
                }),
            );
            f.toggle(
                "Show seven-day history",
                o.history,
                change(Options {
                    history: !o.history,
                    ..o
                }),
            );
            f.toggle(
                "Show depletion estimates",
                o.estimates,
                change(Options {
                    estimates: !o.estimates,
                    ..o
                }),
            );
            f.choices(
                "Forecast",
                &[ForecastMethod::LearnedRoutine, ForecastMethod::RecentPace],
                &["Learned routine", "Recent pace"],
                o.method,
                101.,
                |method| change(Options { method, ..o }),
            );
            f.toggle(
                "Learn quiet hours",
                o.quiet_hours == QuietHoursMode::Automatic,
                change(Options {
                    quiet_hours: if o.quiet_hours == QuietHoursMode::Automatic {
                        QuietHoursMode::Off
                    } else {
                        QuietHoursMode::Automatic
                    },
                    ..o
                }),
            );
        }
        Tab::Alerts => {
            f.choices(
                "Low warning",
                &LOW_LEVELS,
                &["Off", "5%", "10%", "15%", "20%", "25%"],
                o.low,
                36.,
                |low| change(o.with_low(low)),
            );
            f.choices(
                "Critical warning",
                &CRITICAL_LEVELS,
                &["Off", "1%", "3%", "5%", "10%", "15%"],
                o.critical,
                36.,
                |critical| change(o.with_critical(critical)),
            );
            f.toggle(
                "Limit reached",
                o.exhausted,
                change(Options {
                    exhausted: !o.exhausted,
                    ..o
                }),
            );
            f.toggle(
                "Allowance restored",
                o.reset_alert,
                change(Options {
                    reset_alert: !o.reset_alert,
                    ..o
                }),
            );
            f.toggle(
                "New Codex banked reset",
                o.banked_alert,
                change(Options {
                    banked_alert: !o.banked_alert,
                    ..o
                }),
            );
            f.toggle(
                "Codex credits added",
                o.credit_alert,
                change(Options {
                    credit_alert: !o.credit_alert,
                    ..o
                }),
            );
            f.toggle(
                "Quiet in fullscreen and presentations",
                o.quiet,
                change(Options {
                    quiet: !o.quiet,
                    ..o
                }),
            );
            f.toggle(
                "Play sound for usage alerts",
                o.sound,
                change(Options {
                    sound: !o.sound,
                    ..o
                }),
            );
            f.choices(
                "Chime",
                &[Chime::BatTray, Chime::Notify, Chime::Message],
                &["BatTray", "Notify", "Message"],
                o.chime,
                67.,
                |chime| change(Options { chime, ..o }),
            );
            let y = f.row("Alert preview");
            f.button(
                "Test alert with sound",
                Rect::new(202., y + 5., 150., 24.),
                Action::Preview,
                false,
            );
        }
        Tab::Resets => {
            let current = app.feed.banked.latest();
            let codex = o.providers != Providers::Claude;
            let count = current.and_then(|u| {
                u.reset_count
                    .or_else(|| (!u.resets.is_empty()).then_some(u.resets.len()))
            });
            let title = if !codex {
                "Codex monitoring paused".into()
            } else if app.feed.banked.running() {
                "Using a Codex reset…".into()
            } else {
                count.map_or_else(
                    || "Codex banked resets".into(),
                    |n| {
                        format!(
                            "Codex · {n} {} available",
                            if n == 1 { "reset" } else { "resets" }
                        )
                    },
                )
            };
            let y = f.row(&title);
            if codex {
                f.button(
                    if app.feed.refreshing() {
                        "Checking…"
                    } else {
                        "Check now"
                    },
                    Rect::new(263., y + 5., 89., 24.),
                    Action::Refresh,
                    false,
                );
            }
            if let Some(end) =
                current.and_then(|u| u.resets.iter().filter_map(|r| r.expires_at).min())
            {
                f.row(&format!(
                    "Next expiry · {}",
                    crate::timefmt::format_date_time(end, crate::timefmt::now_unix())
                ));
            }
            f.toggle(
                "Auto-use expiring Codex resets",
                o.auto_use,
                change(Options {
                    auto_use: !o.auto_use,
                    ..o
                }),
            );
            let y = f.row("Minutes before expiry");
            let lead = |n: i32| {
                change(Options {
                    lead_minutes: n.clamp(1, 120),
                    ..o
                })
            };
            for (x, n) in [(168., 1), (201., 5), (234., 15)] {
                f.button(
                    &n.to_string(),
                    Rect::new(x, y + 5., 29., 24.),
                    lead(n),
                    n == o.lead_minutes,
                );
            }
            f.button(
                "−",
                Rect::new(272., y + 5., 24., 24.),
                lead(o.lead_minutes - 1),
                false,
            );
            label(
                g,
                &o.lead_minutes.to_string(),
                &f.bold,
                p.ink,
                Rect::new(296., y, 32., 34.),
                Align::Center,
            );
            f.button(
                "+",
                Rect::new(328., y + 5., 24., 24.),
                lead(o.lead_minutes + 1),
                false,
            );
            f.choices(
                "Expiry reminder",
                &[0, 1, 6, 12, 24, 48],
                &["Off", "1h", "6h", "12h", "24h", "48h"],
                o.expiry_hours,
                32.,
                |expiry_hours| change(Options { expiry_hours, ..o }),
            );
            let explanation = if codex {
                "Codex checks your account first and uses a reset only if you’ve spent some allowance. This can’t be undone."
            } else {
                "Enable Codex under Usage to check expiry dates, receive reminders and use resets."
            };
            f.text(explanation, f.y + 10.);
            f.y = 303.;
            let y = f.row("Claude limit resets");
            f.button(
                "Open Claude usage",
                Rect::new(209., y + 5., 143., 24.),
                Action::ClaudeUsage,
                false,
            );
            let now = now_unix();
            let existing = o.claude_reminder.filter(|r| r.expiry > now);
            let reminder = existing.unwrap_or(ClaudeReminder {
                expiry: (now / 3600 + 24) * 3600,
                minutes: 15,
            });
            let name = existing.map_or_else(
                || "Expiry reminder".into(),
                |r| format!("Remind me · {}", format_date_time(r.at(), now)),
            );
            let y = f.row(&name);
            f.button(
                if existing.is_some() {
                    "Edit reminder"
                } else {
                    "Set reminder"
                },
                Rect::new(243., y + 5., 109., 24.),
                Action::Open(Page::Settings(Tab::ClaudeReminder(reminder))),
                false,
            );
            f.text(
                "Confirm “Reset for free” in Claude’s Usage settings. The reminder uses the expiry you enter.",
                f.y + 6.,
            );
        }
        Tab::ClaudeReminder(r) => {
            let now = now_unix();
            let zone = crate::localtime::TimeZone::system();
            let edit = |v| Action::Open(Page::Settings(Tab::ClaudeReminder(v)));
            let y = f.row("Claude reset reminder");
            f.button(
                "Open Claude usage",
                Rect::new(209., y + 5., 143., 24.),
                Action::ClaudeUsage,
                false,
            );
            f.text("Set the offer’s expiry in your local time. This reminder won’t redeem a reset or change your Claude account.", f.y+10.);
            f.y += 60.;
            let y = f.row("Expires");
            label(
                g,
                &format_date_time(r.expiry, now),
                &f.bold,
                p.ink,
                Rect::new(108., y, 244., 34.),
                Align::Far,
            );
            for (name, labels, steps) in [
                (
                    "Date",
                    ["−7 days", "−1 day", "+1 day", "+7 days"],
                    [-10080, -1440, 1440, 10080],
                ),
                (
                    "Time",
                    ["−1 hour", "−1 min", "+1 min", "+1 hour"],
                    [-60, -1, 1, 60],
                ),
            ] {
                f.choices(name, &steps, &labels, 0, 58., |n| edit(r.adjust(n, &zone)));
            }
            f.choices(
                "Remind before",
                &[1, 5, 15, 30, 60, 1440],
                &["1m", "5m", "15m", "30m", "1h", "1d"],
                r.minutes,
                33.,
                |minutes| edit(ClaudeReminder { minutes, ..r }),
            );
            let valid = r.at() > now;
            let preview = if valid {
                format!("Windows alert · {}", format_date_time(r.at(), now))
            } else {
                "Choose a reminder time in the future.".into()
            };
            f.text(&preview, f.y + 10.);
            let y = f.y + 44.;
            let (cancel, name) = if o.claude_reminder.is_some() {
                (Action::SaveReminder(None), "Remove reminder")
            } else {
                (back, "Cancel")
            };
            f.button(name, Rect::new(16., y, 147., 26.), cancel, false);
            if valid {
                f.button(
                    "Save reminder",
                    Rect::new(173., y, 179., 26.),
                    Action::SaveReminder(Some(r)),
                    true,
                );
            }
        }
        Tab::System => {
            f.choices(
                "Codex fallback",
                &INTERVALS,
                &["30s", "60s", "3 min", "5 min"],
                o.refresh,
                51.,
                |refresh| change(Options { refresh, ..o }),
            );
            f.toggle(
                "Show reset times",
                o.resets,
                change(Options {
                    resets: !o.resets,
                    ..o
                }),
            );
            f.toggle(
                "Show last update",
                o.updated,
                change(Options {
                    updated: !o.updated,
                    ..o
                }),
            );
            f.choices(
                "Animations",
                &[Animations::System, Animations::On, Animations::Off],
                &["System", "On", "Off"],
                o.animations,
                59.,
                |animations| change(Options { animations, ..o }),
            );
            f.toggle(
                "Hotkey  (Ctrl + Alt + U)",
                o.hotkey,
                change(Options {
                    hotkey: !o.hotkey,
                    ..o
                }),
            );
            f.toggle("Start with Windows", app.startup, Action::Startup);
            f.toggle(
                "Check for updates automatically",
                o.auto_check,
                change(Options {
                    auto_check: !o.auto_check,
                    ..o
                }),
            );
            f.toggle(
                "Install updates automatically",
                o.auto_install,
                change(Options {
                    auto_install: !o.auto_install,
                    ..o
                }),
            );
            let y = f.row("Updates");
            f.button(
                "Check and install",
                Rect::new(208., y + 5., 144., 24.),
                Action::Check,
                false,
            );
            f.text(app.updates.status(), f.y + 6.);
        }
    }
    g.fill_rect(p.edge, Rect::new(1., 420., 366., 0.8));
    if let Some(message) = app.status {
        label(
            g,
            message,
            &f.bold,
            p.ink,
            Rect::new(16., 421., 190., 43.),
            Align::Near,
        );
    } else {
        f.button(
            "Reset defaults",
            Rect::new(16., 430., 121., 26.),
            Action::Defaults,
            false,
        );
    }
    f.button(
        if o.floating.is_some() || app.temporarily_floating() {
            "Exit widget"
        } else {
            "Exit taskbar widget"
        },
        Rect::new(206., 430., 146., 26.),
        Action::Exit,
        false,
    );
    f.hits
}
