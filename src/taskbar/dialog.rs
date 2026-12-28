//! Drawing and hit targets are generated together so a change in the number
//! of monitors or selected provider never leaves stale buttons behind.
use super::data::{Provider, Providers};
use super::options::Chime;
use super::options::{
    Animations, Background, ClaudeReminder, Options, Style, Theme, ACCENTS, CRITICAL_LEVELS,
    INTERVALS, LOW_LEVELS, SCALES,
};
use super::render::{label, panel, symbol, Action, Hits, Page, Palette, Tab, WIDTH};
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
    row_height: f32,
}

impl Form<'_> {
    fn section(&mut self, name: &str, provider: Option<Provider>) {
        let p = self.pal;
        let height = if provider.is_some() { 26. } else { 22. };
        self.g
            .fill_rect(p.control, Rect::new(1., self.y, WIDTH - 2., height));
        let x = if let Some(provider) = provider {
            symbol(self.g, provider, 16., self.y + 6., 14., p.ink);
            36.
        } else {
            16.
        };
        label(
            self.g,
            name,
            &self.bold,
            if provider.is_some() { p.ink } else { p.muted },
            Rect::new(x, self.y, WIDTH - x - 16., height),
            Align::Near,
        );
        self.y += height;
    }

    fn row(&mut self, name: &str) -> f32 {
        let y = self.y;
        if !name.is_empty() {
            label(
                self.g,
                name,
                &self.body,
                self.pal.ink,
                Rect::new(16., y, WIDTH - 32., self.row_height),
                Align::Near,
            );
        }
        self.y += self.row_height;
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
        if p.glass {
            let fill = if selected {
                [
                    0xFFFF_FFFF,
                    0xFFF4_F9FF,
                    0xFFDA_E7F8,
                    0xFFCE_DDF4,
                    0xFFF0_F8FF,
                ]
            } else if hot {
                [
                    0xBC94_B7DE,
                    0xB858_7496,
                    0xB43F_5270,
                    0xAF32_4364,
                    0xB65A_7397,
                ]
            } else {
                [
                    0x789F_B9DA,
                    0x7054_6681,
                    0x6034_415C,
                    0x6823_304A,
                    0x694C_607D,
                ]
            };
            self.g.gradient_panel(
                rect,
                9.,
                fill,
                [
                    0xAEFF_FFFF,
                    0x62E6_F5FF,
                    0x2AD1_E7FF,
                    0x54DB_EEFF,
                    0x92FA_FFFF,
                ],
            );
        } else {
            panel(self.g, rect, bg, border, 3.);
        }
        label(self.g, text, &self.bold, fg, rect, Align::Center);
        self.hits.push((action, rect));
    }
    fn toggle(&mut self, name: &str, on: bool, action: Action) {
        let y = self.row("");
        self.toggle_cell(
            Rect::new(16., y, WIDTH - 32., self.row_height),
            name,
            on,
            action,
        );
    }
    fn toggle_pair(&mut self, left: (&str, bool, Action), right: (&str, bool, Action)) {
        let y = self.row("");
        for (x, (name, on, action)) in [(16., left), (196., right)] {
            self.toggle_cell(Rect::new(x, y, 156., self.row_height), name, on, action);
        }
        self.g.fill_rect(
            self.pal.line,
            Rect::new(184., y + 7., 0.8, self.row_height - 14.),
        );
    }
    fn toggle_cell(&mut self, cell: Rect, name: &str, on: bool, action: Action) {
        label(
            self.g,
            name,
            &self.body,
            self.pal.ink,
            Rect::new(cell.x, cell.y, cell.w - 42., cell.h),
            Align::Near,
        );
        let r = Rect::new(cell.right() - 36., cell.y + cell.h / 2. - 9., 36., 18.);
        let fill = if on { self.pal.accent } else { self.pal.track };
        let radius = if self.pal.glass { 9. } else { 3. };
        self.g.fill_round_rect(fill, r, radius);
        if self.hot == Some(action) {
            self.g.stroke_round_rect(self.pal.muted, r, radius);
        } else if self.pal.glass {
            self.g.stroke_round_rect(self.pal.edge, r, radius);
        }
        self.g.fill_round_rect(
            if on { 0xFFFF_FFFF } else { self.pal.muted },
            Rect::new(r.x + if on { 20.5 } else { 2.5 }, r.y + 2.5, 13., 13.),
            if self.pal.glass { 6.5 } else { 2. },
        );
        self.hits.push((action, cell));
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
                Rect::new(
                    x + i as f32 * (width + 4.),
                    y + (self.row_height - 24.) / 2.,
                    width,
                    24.,
                ),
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

    fn note(&mut self, text: &str, lines: u8) {
        self.text(text, self.y + 4.);
        self.y += 9. + 15. * f32::from(lines);
    }
}

pub fn draw(g: &Graphics, app: &Widget, tab: Tab) -> Hits {
    let font = |size, bold| Font::new(super::render::FONTS, size, bold);
    // Keep small labels at their 100% size when the panel is scaled down.
    let text_scale = app.panel_scale().min(1.);
    let (Some(body), Some(bold), Some(title)) = (
        font(12. / text_scale, false),
        Font::new(
            &[
                "Segoe UI Variable Text Semibold",
                "Segoe UI Semibold",
                "Segoe UI",
            ],
            11.5 / text_scale,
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
        row_height: match tab {
            Tab::Appearance | Tab::ClaudeReminder(_) => 34.,
            _ => 30.,
        },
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
        let selected = t == tab
            || (editing && t == Tab::Resets)
            || (tab == Tab::UsageExpanded && t == Tab::Usage);
        if p.glass && (selected || app.hot == Some(action)) {
            let body = r.inflate(-3.);
            g.fill_round_rect(if selected { p.hover } else { p.control }, body, 12.);
            g.stroke_round_rect(p.edge, body, 12.);
        } else if selected {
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
    let codex = o.providers != Providers::Claude;
    let claude = o.providers != Providers::Codex;
    match tab {
        Tab::Appearance => {
            let y = f.row("Theme");
            let mut x = 76.;
            for (theme, name, width) in [
                (Theme::Auto, "Auto", 45.),
                (Theme::Dark, "Dark", 45.),
                (Theme::Light, "Light", 45.),
                (Theme::Oled, "OLED", 45.),
                (Theme::LiquidGlass, "Liquid Glass", 80.),
            ] {
                f.button(
                    name,
                    Rect::new(x, y + 5., width, 24.),
                    change(Options { theme, ..o }),
                    o.theme == theme,
                );
                x += width + 4.;
            }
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
            f.toggle_pair(
                (
                    "Provider colors",
                    o.brand,
                    change(Options {
                        brand: !o.brand,
                        ..o
                    }),
                ),
                (
                    "Hover details",
                    o.tips,
                    change(Options { tips: !o.tips, ..o }),
                ),
            );
            f.toggle_pair(
                (
                    "Show reset times",
                    o.resets,
                    change(Options {
                        resets: !o.resets,
                        ..o
                    }),
                ),
                (
                    "Show last update",
                    o.updated,
                    change(Options {
                        updated: !o.updated,
                        ..o
                    }),
                ),
            );
        }
        Tab::Usage | Tab::UsageExpanded => {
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
            if o.providers == Providers::Both {
                f.choices(
                    "First tile",
                    &[false, true],
                    &["Codex", "Claude"],
                    o.claude_first,
                    64.,
                    |claude_first| change(Options { claude_first, ..o }),
                );
            } else if o.providers == Providers::Active {
                f.note(
                    "Active shows the last provider you used and switches when it runs out.",
                    2,
                );
            }
            let metrics = [IconMetric::Auto, IconMetric::Weekly, IconMetric::FiveHour];
            let names = ["Auto", "Weekly", "5-hour"];
            if codex {
                f.choices("Codex limit", &metrics, &names, o.codex, 61., |codex| {
                    change(Options { codex, ..o })
                });
            }
            if claude {
                f.choices("Claude limit", &metrics, &names, o.claude, 61., |claude| {
                    change(Options { claude, ..o })
                });
            }
            if codex {
                f.toggle(
                    "Switch to Codex credits at 0%",
                    o.credits,
                    change(Options {
                        credits: !o.credits,
                        ..o
                    }),
                );
            }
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
            if o.estimates {
                let open = tab == Tab::UsageExpanded;
                let action = Action::Open(Page::Settings(if open {
                    Tab::Usage
                } else {
                    Tab::UsageExpanded
                }));
                let y = f.row("");
                let target = Rect::new(16., y, WIDTH - 32., f.row_height);
                if app.hot == Some(action) {
                    g.fill_round_rect(p.hover, target, 3.);
                }
                f.hits.push((action, target));
                let mid = y + f.row_height / 2.;
                let d = if open { -2. } else { 2. };
                g.polyline(
                    p.ink,
                    &[(17., mid - d), (21., mid + d), (25., mid - d)],
                    1.35,
                );
                label(
                    g,
                    "Forecast settings",
                    &f.bold,
                    p.ink,
                    Rect::new(33., y, 155., f.row_height),
                    Align::Near,
                );
                let method_name = |method| match method {
                    ForecastMethod::LearnedRoutine => "Learned routine",
                    ForecastMethod::RecentPace => "Recent pace",
                };
                if open {
                    let methods = [ForecastMethod::LearnedRoutine, ForecastMethod::RecentPace];
                    f.choices(
                        "Method",
                        &methods,
                        &methods.map(method_name),
                        o.method,
                        101.,
                        |method| change(Options { method, ..o }),
                    );
                    if o.method == ForecastMethod::LearnedRoutine {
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
                } else {
                    label(
                        g,
                        method_name(o.method),
                        &f.body,
                        p.muted,
                        target,
                        Align::Far,
                    );
                }
            }
        }
        Tab::Alerts => {
            f.section("Usage warnings", None);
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
            f.section(
                if codex {
                    "Resets and credits"
                } else {
                    "Resets"
                },
                None,
            );
            f.toggle(
                "Allowance restored",
                o.reset_alert,
                change(Options {
                    reset_alert: !o.reset_alert,
                    ..o
                }),
            );
            if codex {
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
            }
            f.section("Sound and quiet mode", None);
            f.toggle(
                "Quiet in fullscreen and presentations",
                o.quiet,
                change(Options {
                    quiet: !o.quiet,
                    ..o
                }),
            );
            let y = f.row("");
            f.toggle_cell(
                Rect::new(16., y, 156., f.row_height),
                "Play alert sound",
                o.sound,
                change(Options {
                    sound: !o.sound,
                    ..o
                }),
            );
            f.button(
                "Test alert with sound",
                Rect::new(196., y + 3., 156., 24.),
                Action::Preview,
                false,
            );
            f.choices(
                "Chime",
                &[Chime::BatTray, Chime::Notify, Chime::Message],
                &["BatTray", "Notify", "Message"],
                o.chime,
                67.,
                |chime| change(Options { chime, ..o }),
            );
        }
        Tab::Resets => {
            let now = now_unix();
            if codex {
                f.section("Codex", Some(Provider::Codex));
                let current = app.feed.banked.latest();
                let count = current.and_then(|u| {
                    u.reset_count
                        .or_else(|| (!u.resets.is_empty()).then_some(u.resets.len()))
                });
                let title = if app.feed.banked.running() {
                    "Using a banked reset…".into()
                } else {
                    match count {
                        Some(1) => "1 banked reset available".into(),
                        Some(n) => format!("{n} banked resets available"),
                        None => "Banked resets".into(),
                    }
                };
                let y = f.row(&title);
                f.button(
                    if app.feed.refreshing() {
                        "Checking…"
                    } else {
                        "Check now"
                    },
                    Rect::new(263., y + 3., 89., 24.),
                    Action::Refresh,
                    false,
                );
                if let Some(end) =
                    current.and_then(|u| u.resets.iter().filter_map(|r| r.expires_at).min())
                {
                    f.row(&format!("Next expiry · {}", format_date_time(end, now)));
                }
                f.toggle(
                    "Auto-use expiring resets",
                    o.auto_use,
                    change(Options {
                        auto_use: !o.auto_use,
                        ..o
                    }),
                );
                if o.auto_use {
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
                            Rect::new(x, y + 3., 29., 24.),
                            lead(n),
                            n == o.lead_minutes,
                        );
                    }
                    f.button(
                        "−",
                        Rect::new(272., y + 3., 24., 24.),
                        lead(o.lead_minutes - 1),
                        false,
                    );
                    label(
                        g,
                        &o.lead_minutes.to_string(),
                        &f.bold,
                        p.ink,
                        Rect::new(296., y, 32., f.row_height),
                        Align::Center,
                    );
                    f.button(
                        "+",
                        Rect::new(328., y + 3., 24., 24.),
                        lead(o.lead_minutes + 1),
                        false,
                    );
                }
                f.choices(
                    "Expiry reminder",
                    &[0, 1, 6, 12, 24, 48],
                    &["Off", "1h", "6h", "12h", "24h", "48h"],
                    o.expiry_hours,
                    32.,
                    |expiry_hours| change(Options { expiry_hours, ..o }),
                );
                f.note("Codex only uses a reset after you’ve spent some allowance. This can’t be undone.", 2);
            }
            // A saved one-time reminder still fires in Codex-only mode.
            let existing = o.claude_reminder.filter(|r| r.expiry > now);
            if claude || existing.is_some() {
                f.section("Claude", Some(Provider::Claude));
                let y = f.row("Manual reset");
                f.button(
                    "Open Claude usage",
                    Rect::new(209., y + 3., 143., 24.),
                    Action::ClaudeUsage,
                    false,
                );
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
                    Rect::new(243., y + 3., 109., 24.),
                    Action::Open(Page::Settings(Tab::ClaudeReminder(reminder))),
                    false,
                );
                f.note("Set a reminder for the offer’s expiry. Confirm “Reset for free” in Claude’s Usage settings.", 2);
            }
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
            f.section("Usage checks", None);
            if codex {
                f.choices(
                    "Online refresh interval",
                    &INTERVALS,
                    &["30s", "60s", "3 min", "5 min"],
                    o.refresh,
                    46.,
                    |refresh| change(Options { refresh, ..o }),
                );
            }
            let note = match o.providers {
                Providers::Claude => "Claude checks online every 5 minutes when needed.",
                Providers::Codex => "Codex checks online if local usage is missing or stale.",
                _ => "Applies to Codex only. Claude checks every 5 minutes.",
            };
            f.note(note, 1);
            f.section("Windows", None);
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
            f.section("App updates", None);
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
            let y = f.row("Manual update");
            f.button(
                "Check and install",
                Rect::new(208., y + 3., 144., 24.),
                Action::Check,
                false,
            );
            f.text(app.updates.status(), f.y + 6.);
        }
    }
    debug_assert!(
        f.y <= 420.,
        "Settings content overlaps the footer on {tab:?}"
    );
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
