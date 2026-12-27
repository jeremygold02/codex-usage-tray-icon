//! Follow recent Codex account events without starting a client or scanning
//! the session archive. File times can lag for as long as a log stays open.
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use crate::history::PERCENT_TOLERANCE;
use crate::importer;
use crate::localtime::LocalTime;
use crate::model::{Credits, Usage};

pub(super) const MAX_AGE: i64 = 180;
const TAIL_BYTES: u64 = 256 * 1024;
const POLL_BYTES: u64 = 4 * 1024 * 1024;
const DIRECTORY_LIMIT: usize = 256;

#[derive(Clone, Copy, PartialEq)]
struct Stamp {
    length: u64,
    created: u64,
    modified: u64,
}

struct Cursor {
    stamp: Stamp,
    // A partially written line is retried after the next append. Never
    // retain any session text between reads.
    resume: u64,
}

pub(super) struct CodexLocal {
    sessions: PathBuf,
    files: HashMap<PathBuf, Cursor>,
    last: Option<Usage>,
}

impl Default for CodexLocal {
    fn default() -> Self {
        let mut sessions = importer::default_codex_home();
        if !sessions.as_os_str().is_empty() {
            sessions.push("sessions");
        }
        Self {
            sessions,
            files: HashMap::new(),
            last: None,
        }
    }
}

impl CodexLocal {
    pub(super) fn read(&mut self, current: Option<&Usage>, now: i64) -> Option<Usage> {
        if self.sessions.as_os_str().is_empty() {
            return None;
        }
        let previous = self
            .last
            .as_ref()
            .filter(|last| {
                last.updated_at >= now.saturating_sub(MAX_AGE)
                    && current.is_none_or(|known| known.updated_at < last.updated_at)
            })
            .or(current);
        let mut earliest = now.saturating_sub(MAX_AGE);
        if let Some(previous) = previous {
            earliest = earliest.max(previous.updated_at.saturating_add(1));
        }
        let mut pending = Vec::new();
        let mut tracked = HashMap::new();
        for (path, stamp) in logs(&self.sessions, now) {
            let old = self.files.remove(&path);
            match old {
                Some(cursor) if cursor.stamp == stamp => {
                    tracked.insert(path, cursor);
                }
                _ => pending.push((path, stamp, old)),
            }
        }
        // Prefer active writers over files not yet sampled at startup.
        pending.sort_unstable_by_key(|(_, stamp, old)| Reverse((old.is_some(), stamp.modified)));
        let mut budget = POLL_BYTES;
        let mut readings = Vec::new();
        for (path, stamp, old) in pending {
            let resume = old
                .as_ref()
                .filter(|cursor| {
                    cursor.stamp.created == stamp.created && cursor.stamp.length < stamp.length
                })
                .map_or(0, |cursor| cursor.resume);
            if let Ok(cursor) = tail(&path, stamp, resume, &mut budget, |line| {
                if let Some(usage) = importer::recent_usage(line, earliest, now) {
                    readings.push(usage);
                }
            }) {
                tracked.insert(path, cursor);
            } else if let Some(old) = old {
                tracked.insert(path, old);
            }
        }
        self.files = tracked;
        // Several sessions can report the same snapshot. Later cached
        // events must not undo progress observed in another session.
        readings.sort_by_key(|usage| usage.updated_at);
        let mut latest = None;
        for mut usage in readings {
            if latest
                .as_ref()
                .or(previous)
                .is_none_or(|old| advances(old, &mut usage))
            {
                latest = Some(usage);
            }
        }
        if let Some(usage) = &latest {
            self.last = Some(usage.clone());
        }
        latest
    }
}

fn logs(root: &Path, now: i64) -> Vec<(PathBuf, Stamp)> {
    // Day folders are based on the session's start time. Include yesterday
    // in local time on either side of the UTC date boundary.
    let today = LocalTime::from_wall_ms(now.saturating_mul(1000)).date();
    let days = (-2..=1).map(|offset| {
        let date = today.plus_days(offset);
        root.join(format!(
            "{:04}/{:02}/{:02}",
            date.year(),
            date.month(),
            date.day()
        ))
    });
    let mut paths = Vec::new();
    for dir in std::iter::once(root.to_owned()).chain(days) {
        // Like the importer, stay inside the session tree even if a date
        // folder has been replaced by a junction or symbolic link.
        if dir
            .ancestors()
            .take_while(|p| p.starts_with(root))
            .any(|p| {
                fs::symlink_metadata(p)
                    .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
            })
        {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(DIRECTORY_LIMIT).flatten() {
            if !importer::is_log_name(&entry.file_name()) {
                continue;
            }
            // Directory listings can also cache the old file size on Windows.
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            paths.push((
                path,
                Stamp {
                    length: meta.len(),
                    created: meta.creation_time(),
                    modified: meta.last_write_time(),
                },
            ));
        }
    }
    paths
}

fn tail(
    path: &Path,
    stamp: Stamp,
    resume: u64,
    budget: &mut u64,
    mut visit: impl FnMut(&[u8]),
) -> io::Result<Cursor> {
    let floor = stamp.length.saturating_sub(TAIL_BYTES);
    // Keep the newline at the prior boundary. If it has disappeared the
    // writer rewrote the file in place, possibly beyond the prior size.
    let mut start = resume.saturating_sub(1).max(floor);
    let mut bytes = Vec::new();
    loop {
        let size = stamp.length - start;
        if size > *budget {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        *budget -= size;
        let mut log = importer::open_shared(path)?;
        log.seek(SeekFrom::Start(start))?;
        bytes.resize(size as usize, 0);
        log.read_exact(&mut bytes)?;
        if start == floor || bytes.first() == Some(&b'\n') {
            break;
        }
        start = floor;
    }
    let mut lines = bytes.split(|&b| b == b'\n');
    if start > 0 {
        lines.next();
    }
    for line in lines {
        visit(line);
    }
    let resume = bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |pos| start + pos as u64 + 1);
    Ok(Cursor { stamp, resume })
}

fn advances(previous: &Usage, next: &mut Usage) -> bool {
    if let (Some(old), Some(new)) = (&previous.plan_type, &next.plan_type) {
        if !old.eq_ignore_ascii_case(new) {
            return false;
        }
    }
    for (old, new) in [
        (&previous.weekly, &mut next.weekly),
        (&previous.five_hour, &mut next.five_hour),
    ] {
        // Feed clears each expired window independently. A newly reported
        // window may be the first observation after that reset.
        let Some(old) = old else { continue };
        if old.resets_at.is_some_and(|end| end <= next.updated_at) {
            continue;
        }
        let Some(new) = new else { return false };
        if old.window_minutes != new.window_minutes
            || new.used_percent + PERCENT_TOLERANCE < old.used_percent
        {
            return false;
        }
        if let (Some(before), Some(after)) = (old.resets_at, new.resets_at) {
            if before.abs_diff(after) > 2 {
                return false;
            }
            new.resets_at = Some(before);
        }
    }
    // Let a direct refresh confirm top-ups. A parallel session may have
    // replayed a balance from before credits were spent.
    match (previous.credits, next.credits) {
        (Some(Credits::Balance(before)), Some(Credits::Balance(after))) if after > before => {
            return false
        }
        (Some(Credits::Unlimited), Some(Credits::Balance(_)))
        | (Some(Credits::Balance(_)), Some(Credits::Unlimited)) => return false,
        _ => {}
    }
    if previous.plan_type.is_some() {
        next.plan_type.clone_from(&previous.plan_type);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::{TempDir, DAY, NOW};
    use std::io::Write;

    fn reader(dir: &TempDir) -> CodexLocal {
        let sessions = dir.file("sessions");
        fs::create_dir_all(sessions.join("2026/10/09")).unwrap();
        CodexLocal {
            sessions,
            files: HashMap::new(),
            last: None,
        }
    }

    // NOW in the history fixtures is 2026-10-09 12:00:17 UTC.
    fn event(second: u32, percent: u32, credits: f64) -> String {
        let event = serde_json::json!({
            "timestamp": format!("2026-10-09T12:00:{second:02}.000Z"),
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "rate_limits": {
                    "limit_id": "codex", "plan_type": "pro",
                    "primary": {"window_minutes": 10080, "used_percent": percent, "resets_at": NOW + DAY},
                    "secondary": null, "credits": {"balance": credits.to_string()},
                }
            }
        });
        format!("{event}\n")
    }

    fn append(path: &Path, text: &str) {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    #[test]
    fn bootstraps_from_recent_tails_and_rejects_stale_parallel_sessions() {
        let dir = TempDir::new("codex-tails");
        let mut reader = reader(&dir);
        let first = reader.sessions.join("2026/10/09/rollout-first.jsonl");
        let second = reader.sessions.join("other.jsonl");
        let oversized = "x".repeat(TAIL_BYTES as usize + 100);
        fs::write(
            &first,
            format!("{oversized}\n{}{}", event(4, 100, 35.), event(14, 100, 35.)),
        )
        .unwrap();
        fs::write(&second, event(12, 100, 31.5)).unwrap();
        let usage = reader.read(None, NOW).unwrap();
        assert_eq!(usage.updated_at, NOW - 5);
        assert_eq!(usage.credits, Some(Credits::Balance(31.5)));
        assert_eq!(usage.plan_type.as_deref(), Some("pro"));
        assert!(reader.read(None, NOW).is_none());
        append(&first, &event(12, 100, 31.5));
        assert!(reader.read(Some(&usage), NOW).is_none());

        let next = event(16, 100, 29.75);
        let (part, rest) = next.split_at(next.len() / 2);
        append(&second, part);
        assert!(reader.read(Some(&usage), NOW).is_none());
        append(&second, rest);
        let updated = reader.read(Some(&usage), NOW).unwrap();
        assert_eq!(updated.credits, Some(Credits::Balance(29.75)));
        assert!(reader.read(Some(&updated), NOW).is_none());
    }

    #[test]
    fn ignores_non_quota_old_future_and_incompatible_records() {
        let dir = TempDir::new("codex-incompatible");
        let mut reader = reader(&dir);
        let path = reader.sessions.join("session.jsonl");
        fs::write(&path, event(1, 20, 10.)).unwrap();
        assert!(reader.read(None, NOW + MAX_AGE).is_none());
        append(&path, &event(8, 30, 10.));
        let current = reader.read(None, NOW).unwrap();
        let valid = event(15, 40, 10.);
        for invalid in [
            event(18, 40, 10.),
            event(13, 10, 10.),
            event(14, 40, 11.),
            valid.replace("codex", "other"),
            valid.replace("pro", "team"),
            valid.replace("10080", "1440"),
            valid.replace(&(NOW + DAY).to_string(), &(NOW + DAY + 30).to_string()),
            valid.replace("rate_limits", "token_totals"),
        ] {
            append(&path, &invalid);
            assert!(reader.read(Some(&current), NOW).is_none(), "{invalid}");
        }
        append(&path, &valid.replace("balance", "missing"));
        let partial = reader.read(Some(&current), NOW).unwrap();
        assert_eq!(partial.weekly.unwrap().used_percent, 40.0);
        assert_eq!(partial.credits, None);
    }

    #[test]
    fn new_cycle_survives_truncation_renaming_and_an_expired_display() {
        let dir = TempDir::new("codex-rollover");
        let mut reader = reader(&dir);
        let path = reader.sessions.join("session.jsonl");
        assert!(reader.read(None, NOW).is_none());
        let first = event(16, 100, 8.).replace(&(NOW + DAY).to_string(), &(NOW + 1).to_string());
        fs::write(&path, first.repeat(3)).unwrap();
        let old = reader.read(None, NOW).unwrap();
        fs::write(&path, event(20, 1, 8.)).unwrap();
        let mut updated = reader.read(Some(&old), NOW + 4).unwrap();
        assert_eq!(updated.weekly.as_ref().unwrap().used_percent, 1.);
        fs::rename(&path, path.with_extension("old")).unwrap();
        assert!(reader.read(Some(&updated), NOW + 5).is_none());
        updated.weekly = None;
        fs::write(&path, event(23, 2, 8.)).unwrap();
        let renewed = reader.read(Some(&updated), NOW + 7).unwrap();
        assert_eq!(renewed.weekly.unwrap().used_percent, 2.);
    }

    #[test]
    fn subsequent_reads_touch_only_the_new_bytes_and_one_boundary_byte() {
        let dir = TempDir::new("codex-offset");
        let mut reader = reader(&dir);
        let path = reader.sessions.join("session.jsonl");
        fs::write(
            &path,
            format!("{}\n{}", "x".repeat(100_000), event(13, 99, 7.)),
        )
        .unwrap();
        assert!(reader.read(None, NOW).is_some());
        let before = &reader.files[&path];
        let more = event(15, 100, 7.);
        append(&path, &more);
        let stamp = Stamp {
            length: before.stamp.length + more.len() as u64,
            ..before.stamp
        };
        let mut budget = more.len() as u64 + 1;
        let cursor = tail(&path, stamp, before.resume, &mut budget, |_| {}).unwrap();
        assert_eq!(cursor.resume, stamp.length);
        assert_eq!(budget, 0);
    }
}
