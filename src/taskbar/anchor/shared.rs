//! Taskbar Widgets v1. UI Automation can wait for Explorer, which can in
//! turn wait for our window procedure, so measurements run on their own thread.
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use taskbar_widgets::{layout, Measurer, Place, Taskbar, Widget};

// The default order starts at the tray and sorts by ID. The user's explicit
// widget order and hidden flags always take priority.
const ID: &str = "jeremygold02.usage";
type Widths = Vec<(isize, u32, Option<i32>)>;

#[derive(Default)]
struct TrayMeasurement {
    left: Option<i32>,
    mirror: Option<i32>,
}

impl TrayMeasurement {
    fn edge(&self, dpi: u32, fallback: i32) -> i32 {
        let Some(left) = self.left else {
            return fallback;
        };
        // Mirrored XAML trays can have slightly different end padding.
        // Preserve it as Explorer moves, but leave clock-only trays alone.
        if let Some(mirror) = self.mirror {
            if left.abs_diff(mirror) <= (16 * dpi).div_ceil(96) {
                return fallback + (left - mirror);
            }
        }
        left
    }
}
#[derive(Default)]
struct Placements {
    windows: HashMap<isize, (Place, TrayMeasurement)>,
    hidden: bool,
}

// Place::Hidden also covers a widget squeezed out of the available space.
// Only an explicit preference should prevent floating in that case.
fn hidden_by_user(input: &layout::Input) -> bool {
    input
        .widgets
        .iter()
        .any(|w| w.id == ID && w.hidden == Some(1))
}

type Session = (Receiver<Widths>, Sender<Placements>);

pub(super) enum Edge {
    Right(i32),
    Hidden,
}

pub(super) fn logical_width(width: i32, dpi: u32, inset: i32) -> u32 {
    (width as u32 * 96).div_ceil(dpi) + inset as u32
}

pub(super) struct Layout {
    tx: Option<Sender<Widths>>,
    rx: Receiver<Placements>,
    previous: Widths,
    last: Option<Instant>,
    placements: Placements,
}

impl Layout {
    pub fn new() -> Self {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        // taskbar-widgets caches UI Automation objects in thread locals.
        // Releasing them in a Windows thread detach callback can deadlock
        // GDI+ shutdown under the loader lock. Keep one worker for the process,
        // while each session still drops its own registration and measurers.
        static WORKER: OnceLock<Sender<Session>> = OnceLock::new();
        let worker = WORKER.get_or_init(|| {
            let (tx, sessions) = mpsc::channel();
            thread::spawn(move || {
                for (requests, results) in sessions {
                    coordinate(requests, results);
                }
            });
            tx
        });
        let _ = worker.send((requests, results));
        Self {
            tx: Some(tx),
            rx,
            previous: Vec::new(),
            last: None,
            placements: Placements::default(),
        }
    }

    pub fn request(&mut self, widths: Widths) {
        if widths == self.previous
            && (widths.is_empty()
                || self
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(800)))
        {
            return;
        }
        self.previous.clone_from(&widths);
        self.last = Some(Instant::now());
        if let Some(tx) = &self.tx {
            if tx.send(widths).is_err() {
                self.placements = Placements::default();
            }
        }
    }

    pub fn receive(&mut self) {
        for result in self.rx.try_iter() {
            self.placements = result;
        }
    }

    pub fn hidden(&self) -> bool {
        self.placements.hidden
    }

    pub fn right_edge(
        &self,
        parent: isize,
        dpi: u32,
        tray: Option<i32>,
        fallback: i32,
    ) -> Option<Edge> {
        let (place, measured) = self.placements.windows.get(&parent)?;
        match place {
            Place::Unknown => None,
            Place::Hidden => Some(Edge::Hidden),
            Place::At(slot) => {
                let end = tray.unwrap_or_else(|| measured.edge(dpi, fallback));
                Some(Edge::Right(layout::to_physical(end, dpi, slot).1))
            }
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        // Allow the session to deregister without waiting on a slow Explorer.
        self.tx.take();
        while self.rx.recv_timeout(Duration::from_millis(250)).is_ok() {}
    }
}

fn coordinate(requests: Receiver<Widths>, results: Sender<Placements>) {
    let mut measurers = HashMap::<String, Measurer>::new();
    let mut registration = None;
    for mut widths in &requests {
        // Don't replay old tile sizes after a slow Explorer response.
        if let Some(latest) = requests.try_iter().last() {
            widths = latest;
        }
        if widths.is_empty() {
            registration = None;
            measurers.clear();
            let _ = results.send(Placements::default());
            continue;
        }
        if registration.is_none() {
            registration = Widget::register(ID).ok();
        }
        let Some(widget) = &registration else {
            let _ = results.send(Placements::default());
            continue;
        };
        let mut bars = Taskbar::all();
        bars.retain(|bar| {
            let Some((_, want, _)) = widths
                .iter()
                .find(|(hwnd, ..)| *hwnd == bar.hwnd() as isize)
            else {
                return false;
            };
            widget.set_width(bar.monitor(), *want, *want).is_ok()
        });
        // Account for a changed monitor selection and stale records after a crash.
        let snapshot = widget.snapshot();
        if let Some(own) = snapshot.input().widgets.iter().find(|w| w.id == ID) {
            for old in &own.monitors {
                if !bars.iter().any(|bar| bar.monitor() == old.monitor) {
                    let _ = widget.remove_monitor(&old.monitor);
                    measurers.remove(&old.monitor);
                }
            }
        }
        let mut placements = Placements {
            hidden: hidden_by_user(snapshot.input()),
            ..Placements::default()
        };
        for bar in &bars {
            let name = bar.monitor();
            let mut layout = snapshot.layout(name);
            let mut tray = bar.tray_left();
            if layout.is_leader(ID) || tray.is_none() {
                let measurer = measurers.entry(name.to_owned()).or_default();
                if let Some(m) = measurer.update(bar, &snapshot) {
                    tray = Some(m.tray_left);
                    if layout.is_leader(ID) && widget.set_space(name, m.space, m.reserved).is_ok() {
                        layout = widget.snapshot().layout(name);
                    }
                }
            }
            let mirror = widths
                .iter()
                .find(|(hwnd, ..)| *hwnd == bar.hwnd() as isize)
                .and_then(|entry| entry.2);
            placements.windows.insert(
                bar.hwnd() as isize,
                (layout.place(ID), TrayMeasurement { left: tray, mirror }),
            );
        }
        if results.send(placements).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layout::{Entry, Input, Record};
    use taskbar_widgets::Slot;

    #[test]
    fn mirrored_tray_tracks_both_directions_before_the_next_measurement() {
        let before = TrayMeasurement {
            left: Some(4092),
            mirror: Some(4084),
        };
        assert_eq!(before.edge(96, 4058), 4066);
        let expanded = TrayMeasurement {
            left: Some(4066),
            mirror: Some(4058),
        };
        assert_eq!(expanded.edge(96, 4084), 4092);
        let clock = TrayMeasurement {
            left: Some(4380),
            mirror: Some(4084),
        };
        assert_eq!(clock.edge(96, 4058), 4380);
    }

    #[test]
    fn measurement_worker_accepts_a_new_session_after_deregistration() {
        for _ in 0..2 {
            let session = Layout::new();
            // Empty requests release space without registering a real widget.
            session.tx.as_ref().unwrap().send(Vec::new()).unwrap();
            let result = session.rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(result.windows.is_empty());
        }
    }

    #[test]
    fn squeezing_out_a_widget_is_different_from_hiding_it() {
        let mut input = Input {
            widgets: vec![Entry {
                id: ID.into(),
                alive: true,
                monitors: vec![Record {
                    monitor: "screen".into(),
                    want: Some(100),
                    min: Some(100),
                }],
                ..Entry::default()
            }],
            spaces: vec![("screen".into(), 40)],
            ..Input::default()
        };
        assert_eq!(layout::compute(&input, "screen").place(ID), Place::Hidden);
        assert!(!hidden_by_user(&input));
        input.widgets[0].hidden = Some(1);
        assert!(hidden_by_user(&input));
    }

    #[test]
    fn default_order_keeps_usage_nearest_the_tray_at_both_dpis() {
        let entry = |id: &str, want| Entry {
            id: id.to_owned(),
            alive: true,
            monitors: vec![Record {
                monitor: "screen".into(),
                want: Some(want),
                min: Some(want),
            }],
            ..Entry::default()
        };
        for (dpi, width, gap) in [(96, 74, 4), (120, 88, 5), (120, 183, 5)] {
            let mut input = Input {
                widgets: vec![
                    entry("mertbak.battray", 220),
                    entry(ID, logical_width(width, dpi, 0)),
                ],
                spaces: vec![("screen".into(), 950)],
                ..Input::default()
            };
            let slot = |input: &Input, id: &str| -> Slot {
                let Place::At(slot) = layout::compute(input, "screen").place(id) else {
                    panic!("no slot")
                };
                slot
            };
            let (left, right) = layout::to_physical(2069, dpi, &slot(&input, ID));
            let (_, battery_right) =
                layout::to_physical(2069, dpi, &slot(&input, "mertbak.battray"));
            assert_eq!(right, 2069 - gap);
            assert!(right - left >= width);
            assert!(left - battery_right >= gap);
            input.widgets[0].alive = false;
            assert_eq!(
                layout::to_physical(2069, dpi, &slot(&input, ID)),
                (left, right)
            );
        }
    }
}
