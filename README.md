# Codex Usage Tray

Codex Usage Tray shows Codex and Claude allowance directly on the Windows taskbar. Hover for details, click for estimates and history, or right-click for settings. The widget runs on its own. The older notification-area interface is available with `--tray`.

> **Credits**
>
> [BatTray](https://github.com/MertBak/battray), the wireless device battery monitor by MertBak, was the main inspiration for how this widget looks and works. Its taskbar tiles, segmented bars, hover details and settings panel shaped the way Codex Usage Tray presents usage at a glance.

## Taskbar controls

- **Appearance** controls theme, accent, tile background, size, format, position and monitors. On the right edge the widget shares space with BatTray through the [Taskbar Widgets protocol](https://github.com/Tsprnay/taskbar-widgets-protocol). With the default order, usage sits between BatTray and the notification area. Closing either widget frees its space. A custom widget order takes precedence. On narrower secondary displays, popups shrink by up to 10% to stay in proportion with the primary screen. Tile size is independent.
- **Floating** detaches one widget from all taskbars. Drag a tile off the taskbar or choose **Appearance → Position → Floating**. Drag either tile between monitors and release to save its position. **Always on top** is on by default. Drop the widget on a taskbar or choose **Dock left** or **Dock right** to return. If you previously selected **All** monitors, docking restores all copies.
- **Usage** lets you show either provider, both, or the most recently active provider. **Active** keeps one tile visible across restarts and idle periods. It follows changes in usage or credit balance and switches away from an exhausted provider when the other has capacity. A positive or unlimited Codex credit balance counts as available. Account emails appear in the tooltip and details only. Choose weekly, five-hour or the most depleted allowance. With **Switch to Codex credits at 0%** enabled, a reported balance replaces the percentage when either the five-hour or weekly Codex allowance runs out, regardless of which limit you chose to display.
- **History** expands beneath each provider. The chart icon opens the longer timeline. Credit history uses decreases in recorded balances. Top-ups, unknown balances and missing days do not count as spending.
- **Alerts** has separate low and critical warnings, initially 20% and 5% remaining. Each can be turned off. A jump across both levels produces one critical notification. Choose the BatTray, Notify or Message chime. **Test alert with sound** previews the selected chime even when ordinary alerts are silent.
- **Resets** controls optional automatic use of expiring Codex banked resets. Pick 1–120 minutes before expiry and an optional reminder. The widget must be running with Codex enabled. A fresh account check must confirm an eligible, unexpired reset and some allowance used. The request is recorded before submission and a retry reuses the pending key. [Claude requires confirmation](https://support.claude.com/en/articles/17007452-what-is-a-limit-reset) in Claude's Usage settings. Use **Set reminder** to enter the expiry in local time and choose how far in advance to be reminded. Click the one-time Windows notification or **Open Claude usage** to go there.
- **System** controls online fallback frequency, animations, the optional Ctrl+Alt+U shortcut, Windows startup and updates. Changes save immediately. Press F5 in the panel, middle-click a tile or click the refresh arrow for a manual account check.

## Requirements

- Windows with Explorer running. Choose one or both providers.
- For Codex, install the Windows Codex CLI and sign in with `codex login`.
- For Claude, sign in with the Windows Claude CLI. An optional status-line command supplies local readings after responses.

The app looks for the standard npm Codex installation and then for `codex` on the Windows `PATH`. It does not provide a separate sign-in flow.

## Download and run

For a release containing the widget, download either `usage-taskbar.exe` or `usage-tray-rs.exe` from [GitHub releases](https://github.com/jeremygold02/codex-usage-tray-icon/releases/latest). Both names contain the same native Windows program, with no .NET or Python runtime required. Keep one copy. Existing Rust installations can receive the new interface through the original executable name.

If replacing the earlier application, exit it before starting the Rust version. On the first run, if `%APPDATA%\CodexUsageTrayRs` does not exist, the app copies the earlier version's settings, history, and notification state from `%APPDATA%\CodexUsageTray` when present. It leaves the original files unchanged and turns off **Start with Windows** and **Auto-use resets** in the copied settings; enable them again in Settings if desired. The earlier application's Windows startup entry is separate and must be disabled separately if it was enabled.

## Build and verify

Install a current stable Rust toolchain with the Windows MSVC target and its required C++ build tools and Windows SDK. From the repository root, run:

```powershell
cargo fmt -- --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Run `.\target\release\usage-tray-rs.exe`. To close the widget, use **Exit taskbar widget** or pass `--exit`. To run or close the optional legacy interface, use `--tray` or `--tray --exit`. Only one interface can run at a time. Set `USAGE_TRAY_VERSION` when compiling to identify a release.

## Updates

By default the widget checks GitHub releases at startup and hourly. The System tab has separate switches for checking and installing. **Check and install** runs a manual check. The updater verifies the downloaded executable, keeps the installed filename and waits for the panel to close before restarting. If the replacement cannot start, it attempts to restore the previous executable. Both release assets must be built from the same binary so the original Rust updater can install the taskbar version in place.

## How usage is read

The widget checks for local changes roughly every two seconds. For Codex it reads bounded tails of recent session JSONL files under `CODEX_HOME`, then processes appended account quota events. Events must be at most three minutes old. Numeric balances and quota percentages come directly from the provider. Token counts are never converted into credits or usage percentages.

When a reading is missing, stale, expired or incomplete, the widget uses the existing account check. **Codex fallback** sets the ordinary online interval. Checking reset inventory requires separate account data at startup, every five minutes while expiry reminders or auto-use are enabled, and when a deadline arrives. Codex account reads use the local `codex app-server`. Rate-limit cooldowns apply to manual checks as well. Local updates continue during cooldowns. No prompts or synthetic model requests are sent.

## Optional Claude support

Sign in with the native Windows Claude CLI (`claude auth login`). A recent [Claude Code status line](https://code.claude.com/docs/en/statusline) can supply five-hour and weekly quota windows. Otherwise the widget checks the account every five minutes, including usage shared with Claude Desktop on the same account.

The app reads `%USERPROFILE%\.claude\.credentials.json` (or the directory set by `CLAUDE_CONFIG_DIR`) and polls every five minutes. Like Codex, manual refresh is available again as soon as the current request finishes. Automatic retries after failed requests wait one minute, but manual refresh can retry immediately. Actual server rate-limit responses pause both kinds of refresh for at least five minutes and honor longer server cooldowns. Expiring OAuth tokens are refreshed and saved back to the CLI credential file, preserving its other fields and file permissions. Tokens are sent only to Anthropic's fixed HTTPS endpoints and are never included in usage history or diagnostics. A revoked login may require signing in again.

This follows [OpenQuota's Claude integration](https://github.com/deviffyy/OpenQuota/blob/main/src-tauri/src/providers/claude/client.rs). The subscription endpoints are not a stable public API, so future changes may require an app update.

To collect local readings when no other status-line command is configured, add the following to Claude Code settings and adjust the path to your installed executable.

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"C:/Tools/usage-tray-rs.exe\" --claude-statusline"
  }
}
```

This optional command captures usage silently. If you already have a status-line command, preserve it and use a wrapper that passes the same stdin to both commands instead of replacing it. The tray app does not edit Claude settings.

- The status line receives `rate_limits` after a normal Claude Code response. The widget checks `claude-usage.json` for fresh readings while the account check is rate limited.
- Account readings are cached in `claude-account-usage.json`. The newer valid capture takes precedence. Expired windows are dropped independently.
- The two providers have separate history and share the same forecast logic.

Claude Desktop sign-in alone does not supply the CLI credentials. Historical token logs cannot reconstruct past quota percentages.

## Legacy popup and details

![Legacy Codex Usage Tray popup with sample data](docs/images/tray-usage-details.png)

The popup shows each primary weekly or 5-hour limit returned by Codex. Temporarily unavailable windows are hidden; if neither window is returned, the refresh fails with a clear status instead of displaying unknown values. A status line also appears while refreshing or when automatic checks are paused.

Seven daily bars show usage observed during each local calendar day. Hover for the date and measured consumption. Days without a usable interval are unavailable. Intervals crossing midnight, a reset or a plan change and gaps over two hours are excluded where usage cannot be assigned reliably to a day.

Available banked resets are always listed directly below usage, with their count, titles, and local expiration dates when supplied by Codex. There is no collapse control or setting to hide them. The section is absent when no resets are available. Settings can still hide usage reset times or last-updated times.

## Estimates and history

- Each usage bar shows the estimated depletion date and time with a duration in parentheses, using the same local date/time and duration format as **Next reset**, such as **Estimated: Oct 9, 1:00 PM (3d 3h)** or **Estimated: Oct 6, 4:45 PM (1h 45m)**. The popup and chart footer use the same estimate. The date comes from the precise calculated depletion time; the duration uses days and hours for a day or longer, hours and minutes for shorter estimates, and minutes or seconds below an hour. A steady 20% per day with 80% remaining gives a depletion date four days ahead. The 5-hour estimate uses observations within the last hour; the weekly estimate uses up to 48 hours. Newer intervals carry more weight: their influence halves every 15 minutes for the 5-hour limit and every six hours for the weekly limit. This responds to both increasing and decreasing usage while retaining idle time; refreshing more often does not give those intervals extra weight. Estimates assume that this recent pace continues.
- Recent-trend estimates need at least three observations spanning 15 minutes for the 5-hour window or six hours for the weekly window. Before that, the app uses the current window's percentage used divided by elapsed time since its inferred start (`reset time - window duration`). For example, 20% used one day into a weekly window gives approximately four days (96 hours) remaining immediately. This initial pacing follows the approach in [OpenQuota](https://github.com/deviffyy/OpenQuota/blob/main/src-tauri/src/pacing.rs).
- Codex and Claude share the same history, forecast, and chart logic, with separate readings for each provider. Weekly forecasts compare a recent-session estimate (up to six hours, one-hour weight half-life, at least three readings over 30 minutes), a 24-hour average, an hourly daily pattern, and an inactivity-aware recent-session estimate. Session estimates exclude monitoring gaps over two hours. The daily pattern averages the same hours across three or more observed days within four weeks, weighting newer days more heavily, and scales to the latest day's consumption when coverage is sufficient.
- The inactivity-aware candidate learns weekday and weekend routines separately in local time. An hour must be flat on its two most recent well-observed days of that kind, within a repeated quiet period of at least three hours. It keeps the recent working pace for other hours and can reuse the last observed working session after sleep or a weekend. Activity during a usual quiet period overrides the first projected hour. Unsupported hours and long positive gaps are never assumed idle. These are empirical usage patterns; no fixed sleep schedule is supplied.
- Model selection uses [rolling-origin evaluation](https://otexts.com/fpp3/tscv.html): predict later readings using only information available at each earlier timestamp. It compares usage-rate errors across 1-, 6-, and 24-hour horizons over the latest seven days, gives newer checks more weight with a three-day half-life, requires at least eight valid checks spanning a day, and selects a validated model only for an error reduction of at least 10%. Reset and plan boundaries are excluded. Daily patterns use [seasonal forecasting](https://otexts.com/fpp3/forecasting-decomposition.html). A validated pace with enough current-cycle observations takes precedence over a rough quiet-hour adjustment. Repeated quiet hours can still inform an early estimate after a reset. Actual depletion times can vary.
- The cycle-average estimate waits until at least 1% of the window (and at least one minute) has elapsed, needs known window/reset timing, and is suppressed after an observed usage decrease within the same reset window. When neither method has enough information, the popup shows **Learning usage pace...**. Recent observed trends take precedence once available.
- When the allowance is projected to last until or beyond its scheduled reset, the estimate shows **Will last until reset**. Otherwise, it shows the estimated time remaining. This applies to both recent trends and cycle averages. No observed increase is reported explicitly rather than inventing a depletion time.
- Failed, paused, or more than 30-minute-old readings do not produce current estimates. Observed usage decreases or changed reset deadlines start a new forecast segment. Weekly estimates can span overnight gaps only when both observations share a known reset deadline.
- Open the chart next to a provider’s percentage, or select **Usage history** in the legacy tray menu. Each chart starts at the first recorded reading after its latest reset and advances automatically when a new reset is observed. Prior cycles remain available for learning but are hidden from the chart. The 5-hour option appears only when the account reports a 5-hour limit. There is no Clear history button. Move or drag across the recorded chart to snap a vertical guide to the nearest percentage change. Repeated unchanged polls become a flat segment, retaining its start and latest time. The footer shows the reading's local timestamp and usage percentages; leaving the chart restores the latest reading. Arrow keys also select percentage changes.
- Readings are connected with a blue line. Dashed segments span gaps over two hours; they connect observations without implying measurements were taken in between. Reset or usage-adjustment boundaries remain disconnected and have vertical dotted markers at the observation time. Only endpoints, resets, and the selected reading are emphasized with point markers.
- The time axis extends to the current window's reset deadline whenever it is known, with local calendar/time ticks and labels aligned to their ticks. When an estimate is available, an amber dashed **Projected** path extends from the latest recorded reading through the reset. If it reaches zero earlier, it stays flat at zero until the reset; the forecast text still reports the actual estimated depletion time. Hourly patterns vary their slope, including flat inactive periods; simple pace estimates remain straight. Hover or drag over the entire projected period to inspect the estimated time and whole-number percentages, explicitly labeled **Projected**. Remaining is rounded once and used is its complement, so they always add to 100%; the underlying path and depletion calculations retain full precision. Refreshing keeps the last fresh projection visible until the new reading replaces it. Stale or insufficient data hides the projection.
- Taskbar preferences live in `%APPDATA%\CodexUsageTrayRs\taskbar.json`. The widget records usage in `taskbar-usage-history.json` and `taskbar-claude-usage-history.json` and reads prior `usage-history.json` and `claude-usage-history.json` for continuity. Each history retains up to 28 days and 45,000 observations. Unchanged readings are compacted while preserving endpoints and hourly anchors. Banked reset attempts share the original `settings.json` record across interfaces.
- After the first successful Codex refresh, a one-time background import reads up to four weeks of account-quota events from local `sessions` and `archived_sessions` under `CODEX_HOME` (or `%USERPROFILE%\.codex`). Prior reset cycles are included. Cached regressive events and events contradicting live readings are excluded rather than interpreted as resets; token counts are never converted into quota percentages. Import scans recent files first, with a 30-second or 8-GiB budget per attempt; interrupted scans resume on a later refresh and only reread unfinished/appended data. Completion and retained imported days are stored in `usage-history.json.imported`, so normal launches with intact history do not rescan. If an older app removed the backfilled cycles, the missing coverage triggers a repair import. Normal four-week expiry does not trigger a scan. Existing installations receive one repair backfill when upgrading from completion flags that did not record coverage. Afterward, normal usage refreshes update the local learning window for both providers. History belongs to the Windows user and is not separated by account. Source logs remain untouched.

![Weekly usage history with observed and projected remaining allowance](docs/images/usage-history.png)

_The history chart above uses sample data._

## Legacy tray settings

- Use the popup refresh icon or **Refresh now** in the tray menu for an immediate check. The refresh control is disabled while a check is already running.
- Automatic refresh defaults to every 300 seconds while Codex is running and can be set from 30 to 3600 seconds.
- Idle refresh defaults to off. When no Codex process is running, automatic checks pause unless an idle interval is configured; manual refresh remains available.
- A failed refresh keeps the last successful values visible and marks them as stale instead of replacing them with empty data.
- The first successful refresh that observes a weekly or 5-hour limit return to 100% shows one reset notification. Startup-at-100, stale refreshes, and brief 99%-to-100% jitter do not produce duplicate alerts.
- The app caches the last observed banked resets in `%APPDATA%\CodexUsageTrayRs\banked-reset-state.json` and shows a tray notification whenever a new one becomes available, including resets added while the app was closed. The first refresh without an existing cache establishes a baseline quietly.
- **Reset expiry reminders** defaults to 24 hours before expiration and can be disabled or set from 1 to 72 hours. Each itemized credit with a known expiration produces one reminder, independent of **Auto-use resets**. The app checks once at startup and revalidates known credits when their reminder becomes due, including while idle checks are paused. Notification state is saved in `reset-reminders.json` to avoid repeats after restart. The app must be running and able to refresh to deliver a reminder.
- **Tray icon shows → Auto** selects whichever available limit has the lower remaining percentage, preferring weekly on a tie. The tooltip identifies the selected limit. Explicit Weekly and 5-hour choices remain available.
- **Auto-use resets** is opt-in and disabled by default. When enabled, the app can redeem an itemized Codex reset credit shortly before expiration, defaulting to five minutes, only when there is usage to reset. Redemption attempts use persisted idempotency state to prevent duplicates.
- Open Settings from the popup gear or tray menu. Changes are saved only when **Save** is selected and immediately update the icon, popup, notifications, startup behavior, and refresh schedule as applicable.
- Settings also provides theme and tray appearance controls, threshold notifications, popup visibility options, Windows startup, and update checks. **Forecast & graphs** can select the learned routine or recent pace, disable the learned quiet-hour profile, hide the graph's projected path, and highlight projected quiet hours. Forecast text remains visible when the path is hidden. These choices apply to both Codex and Claude.

![Codex Usage Tray settings with grouped usage, refresh, appearance, popup, and update controls](docs/images/settings.png)

## Troubleshooting

- **Codex CLI was not found:** verify `codex --version` in Windows, install or add the CLI to `PATH`, then restart the tray app so it inherits the updated environment.
- **Codex is not signed in:** run `codex login` as the same Windows user, then refresh again.
- **App-server errors or timeouts:** update the Codex CLI, confirm it starts normally, and retry from the popup. The last successful snapshot remains visible after a failed refresh.
- **No weekly or 5-hour limits returned:** retry the refresh and update the Codex CLI if the error persists. The app treats auxiliary model limits as supplemental data, not a replacement for the account's primary limits.
- **Waiting for Codex / checks paused:** start Codex, use manual refresh, or configure an idle refresh interval in Settings.
- **Reset expiration details are missing:** those rows appear only when Codex returns the corresponding account data.

The current windows do not expose their custom controls to screen readers or provide a high-contrast mode, and the popup does not have a separate compact layout for narrow screens.

## Privacy

Codex credentials remain managed by the Codex CLI. History stores timestamps, usage percentages, reported numeric Codex balances, reset timing and import metadata. Account emails are kept in memory for display. Preferences, history and notification state are saved locally under `%APPDATA%\CodexUsageTrayRs`. No prompts or conversation content are stored in the history. Set `USAGE_TRAY_DATA_DIR` to use a different data directory for a trial run.

The Codex CLI contacts OpenAI for authenticated rate-limit reads and, when **Auto-use resets** is enabled, supported reset-credit redemption requests. The tray app also contacts GitHub to check for releases and, when requested, download an update. It has no separate telemetry or analytics path and does not send prompts or synthetic model requests.

## Attribution

The taskbar interface is inspired by [BatTray](https://github.com/MertBak/battray). The ChatGPT mark belongs to OpenAI and identifies the Codex account. The legacy tray display was inspired by [Bluetooth Battery Monitor](https://www.bluetoothgoodies.com/) from Luculent Systems, LLC.

Bluetooth Battery Monitor is © 2017-2026 Luculent Systems, LLC. All Rights Reserved.
