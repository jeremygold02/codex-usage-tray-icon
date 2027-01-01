# Codex Usage Tray

See how much **Codex** and **Claude** usage you have left on Windows. Keep the tiles on your taskbar or drag them onto another monitor. Hover to check a reset time, or click to see both limits, usage history and a forecast.

**[Download for Windows](https://github.com/jeremygold02/codex-usage-tray-icon/releases/latest/download/usage-taskbar.exe)** · [Get started](#get-started) · [Settings](#settings) · [History and credits](#history-and-credits) · [Updates](#updates) · [All releases](https://github.com/jeremygold02/codex-usage-tray-icon/releases)

<table>
<tr><th>Click to see both accounts</th><th>Hover over a tile</th></tr>
<tr>
<td align="center"><img src="docs/images/usage-widget.png" width="368" alt="Usage panel showing 72% weekly remaining for Codex and 45% five-hour remaining for Claude, with reset times and forecasts"></td>
<td align="center">
<img src="docs/images/hover.png" width="300" alt="Dark Codex tooltip above two segmented taskbar tiles">
<br><br>
<img src="docs/images/hover-floating.png" width="300" alt="Light Claude tooltip above two floating ring tiles">
</td>
</tr>
</table>

_The screenshots use sample readings. Percentages on the tiles show how much allowance remains._

> **Credits**
>
> [BatTray](https://github.com/MertBak/battray), the wireless device battery monitor by MertBak, was the main inspiration for how this widget looks and works. Its taskbar tiles, segmented meters, hover details and settings panel shaped the design.

## Get started

1. Sign in to whichever providers you use from a Windows terminal. Run `codex login` for the Codex CLI or `claude auth login` for Claude Code. You can use either provider on its own.
2. Save [usage-taskbar.exe](https://github.com/jeremygold02/codex-usage-tray-icon/releases/latest/download/usage-taskbar.exe) in a folder you plan to keep and run it. The app uses Windows Explorer and runs natively without Python or .NET.
3. Right-click a tile and open **Usage → Providers**. Choose **Codex**, **Claude**, **Both** or **Active**. To launch at sign-in, turn on **System → Start with Windows**.

Already running the Rust tray app? Its [built-in updater](#updates) can install the widget in place. Keep your existing executable.

### Controls

| Action | What happens |
| --- | --- |
| Hover over a tile | See the provider, allowance, next reset and estimated time left. |
| Click a tile | Open or close the usage panel. Expand **History** under either provider for the last seven days. |
| Click the chart icon beside a percentage | Open the current cycle with recorded usage and a projection. |
| Right-click a tile or click the sliders in the panel | Open settings. Changes save immediately. |
| Drag a tile off the taskbar | Float the widget. Drag it across monitors or drop it on a taskbar to dock again. |
| Middle-click a tile, click the refresh arrow or press **F5** in the panel | Request an account check. The spinner stays active until the requested checks finish. |
| Press **Ctrl+Alt+U** | Toggle the usage panel when the hotkey is enabled in **System**. |
| Press **Esc** or click outside the panel | Dismiss the panel. |

## Settings

### Appearance

| Full | Compact | Text | Ring |
| :---: | :---: | :---: | :---: |
| <img src="docs/images/tiles-full.png" width="146" alt="Full tiles with segmented bars"> | <img src="docs/images/tiles-compact.png" width="126" alt="Compact tiles with narrower bars"> | <img src="docs/images/tiles-text.png" width="132" alt="Provider icons and percentages only"> | <img src="docs/images/tiles-ring.png" width="164" alt="Progress rings around provider icons"> |

| Liquid Glass on the primary monitor | Light with Floating and Always on top |
| :---: | :---: |
| <img src="docs/images/settings-appearance.png" width="340" alt="Liquid Glass Appearance settings with Dock right, monitor selection and edge offset"> | <img src="docs/images/settings-floating.png" width="340" alt="Light Appearance settings with Ring, Floating and Always on top selected"> |

- **Theme** follows Windows with **Auto**, or you can choose **Dark**, **Light**, **OLED** or **Liquid Glass**.
- **Liquid Glass** bends the background around the edges of the usage panel, settings and hover details. While a popup is open, the widget samples just the area behind it up to 25 times per second and redraws the glass when the view changes. It keeps reduced images in memory only, discards them on close and never saves or sends them. Windows excludes the popup from capture to keep its text out of the glass, so it may be missing from screenshots and screen shares. If live capture is unavailable, the widget uses a still background or a dark tint.
- **Background** controls the tiles independently. Choose **Clear** for transparency, **Tint**, **Solid** or **Black**. Pick an accent and choose whether to keep each provider’s own color.
- **Scale** offers **Small**, **Normal** and **Large**. The widget follows each monitor’s DPI. On narrower secondary displays, hover details use a more compact layout while Settings keeps its labels and controls easy to read.
- **Hover details**, **Show reset times** and **Show last update** are independent switches at the bottom of **Appearance**.
- **Dock left** and **Dock right** let you pick one monitor or **All** and adjust the edge offset. On the right, the widget shares space with BatTray through the [Taskbar Widgets protocol](https://github.com/Tsprnay/taskbar-widgets-protocol). By default, usage sits between BatTray and the notification area. If BatTray closes, the tiles move into the free space. A custom widget order takes precedence.
- **Floating** gives you one movable widget and remembers where you leave it. **Always on top** starts enabled. If you had selected **All**, docking again restores the copies on each taskbar.

#### Custom taskbars

If none of your selected taskbars can display the tiles for two seconds, one widget floats near the bottom of the primary display. Settings shows **Waiting for taskbar**. When a usable taskbar returns, the widget docks again with your saved side and monitor choices. To keep it floating, drag it to a new spot on the desktop or choose **Appearance → Position → Floating**.

If a custom shell covers the tiles even though Windows reports them as visible, run `.\usage-taskbar.exe --floating` from the installation folder in PowerShell. For an upgraded Rust tray installation, use `.\usage-tray-rs.exe --floating`. This also works while the widget is running.

### Usage and alerts

| Usage | Alerts |
| :---: | :---: |
| <img src="docs/images/settings-usage.png" width="340" alt="Provider selection, limit choices, credits, account privacy and forecast settings"> | <img src="docs/images/settings-alerts.png" width="340" alt="Low and critical warnings, allowance recovery, new banked resets, credit increases and sound settings"> |

**Choose what stays visible.** Select **Both** to show **First tile** and choose the order. Selecting **Codex** or **Claude** hides the other provider’s controls and keeps its preferences. **Active** shows one tile and keeps both providers’ limit settings available. It remembers your last provider through idle periods and restarts, switching on new consumption or when the active provider runs out and the other still has capacity. A positive or unlimited Codex credit balance counts as available.

**Choose a limit per provider.** **Auto** shows the smaller remaining percentage and prefers weekly on a tie. **Weekly** and **5-hour** pin a window when available. Turn on **Show account emails in details** to identify each account in the tooltip and panel. Emails stay off the tiles.

**Choose when Windows notifies you.** Low and critical warnings start at **20%** and **5% remaining**. You can change or disable either. Crossing both thresholds in one reading sends only the critical alert. **Limit reached** is a separate option.

Under **Alerts → Resets and credits**, you can control each notification separately.

- **Allowance restored** reports increases in either the weekly or five-hour allowance, even when the tile shows the other limit. A return to 100% counts as a reset, including 99% to 100%. Using a banked reset and getting the allowance back produces one notification.
- **New Codex banked reset** reports new resets available to use. Auto-use and expiry reminders can stay off.
- **Codex credits added** shows the amount added and the new balance, even if the tile shows a percentage. The first reported balance sets the baseline.

**Sound and quiet mode.** Turn on **Play alert sound** to use the default Windows notification sound. **Test alert with sound** requests sound even when regular alerts are silent. Windows notification settings and Do Not Disturb still apply.

**Quiet in fullscreen and presentations** holds alerts while Windows is busy. When you tab out or finish presenting and Windows accepts notifications again, the widget groups the missed alerts into one banner. Delayed alerts show the time they occurred. The widget keeps them in memory until delivery or exit. Expired Claude reminders are skipped.

### Resets and system

| Resets | System |
| :---: | :---: |
| <img src="docs/images/settings-resets.png" width="340" alt="Codex banked resets, automatic use and reminders alongside Claude reset reminders"> | <img src="docs/images/settings-system.png" width="340" alt="Online refresh interval, Windows preferences and app updates"> |

**Codex banked resets** restore allowance. They are separate from the [credit balance](#history-and-credits). Use **Check now** to refresh availability and set a reminder from 1 to 48 hours before expiry.

> **Using a banked reset is irreversible.** Auto-use is off for new installations. Turn on **Auto-use expiring resets** to reveal **Minutes before expiry** (1–120). Keep the widget running with Codex enabled. The widget checks the account again and only uses an eligible, unexpired reset if you have spent some allowance. It saves the request before submitting it so retries can reuse the same request key.

**Claude resets** require [confirmation in Claude’s Usage settings](https://support.claude.com/en/articles/17007452-what-is-a-limit-reset). Choose **Set reminder**, enter the expiry in local time and pick a lead time. Click the one-time notification or **Open Claude usage** to confirm the reset yourself. A pending Claude reminder stays editable even if you switch to Codex only.

**System → Online refresh interval** controls how often Codex checks online when local data is missing or stale. Choose 30 seconds, 60 seconds, 3 minutes or 5 minutes. Claude checks every 5 minutes when needed. The **Windows** and **App updates** sections cover animations, the hotkey, startup and [updates](#updates).

## History and credits

Select **History** below a provider to expand seven local calendar days across the panel. Hover over a bar for the date and observed usage. The bars show how much you **used** each day. A day without reliable measurements stays unknown.

| Weekly allowance used | Codex credits used |
| :---: | :---: |
| <img src="docs/images/weekly-history.png" width="340" alt="Expanded weekly history with percentage bars for seven days"> | <img src="docs/images/credit-history.png" width="340" alt="23.50 credits remaining, a compact 23-credit tile and 6.50 credits used on Sunday"> |

**When does the tile switch to credits?** With **Usage → Switch to Codex credits at 0%** enabled, a fresh reported balance replaces the percentage when **either** the five-hour or weekly allowance runs out. This works even if you pinned the other limit. A value that only rounds to 0% or a window past its reset time does not trigger the switch.

In the example on the right, the five-hour allowance is empty and **72% of the weekly allowance remains**. The tile shows **23** credits, the panel shows **23.50** remaining and Sunday’s bar shows **6.50** spent. The balance is a signal that credits are available. Codex does not report which request was billed.

You can switch between **Weekly** and **Credits** when the widget has recorded credit spending or is displaying a credit balance. It measures spending from drops in the reported balance. Top-ups and missing balances do not count as spending.

### Forecasts

Click the chart icon next to a provider to inspect the current cycle. Switch between **Weekly** and **5-hour** when both are available. Hover or drag across the chart to inspect a time, or use the arrow keys to step through recorded changes.

<img src="docs/images/usage-history.png" width="720" alt="Weekly allowance chart with a blue recorded line, a Now marker and a dashed amber projection through the next reset">

The **blue line** follows recorded readings. Dashes mark gaps longer than two hours. The **amber line** projects the remaining allowance through the next reset. If usage is likely to stay within the allowance, the panel says **Will last until reset**. Otherwise it estimates when you’ll run out.

In **Usage**, enable **Show depletion estimates** and expand **Forecast settings**. Choose **Learned routine** to account for repeated work patterns or **Recent pace** to follow recent consumption. **Learn quiet hours** appears only for **Learned routine** and lets the estimate account for regular breaks. You can hide estimates and seven-day history separately.

<details>
<summary>How the estimates work</summary>

- Early in a cycle, the widget can estimate a pace from the share used and time since the window began. It needs a known window and reset time. This initial calculation follows [OpenQuota’s pacing approach](https://github.com/deviffyy/OpenQuota/blob/main/src-tauri/src/pacing.rs).
- Recent pace weights newer intervals more heavily. The five-hour estimate uses up to an hour of observations. The weekly estimate uses up to 48 hours. Polling more often does not give an interval extra weight.
- Learned routine compares recent sessions, daily averages and hourly patterns against earlier readings using [rolling-origin evaluation](https://otexts.com/fpp3/tscv.html). A candidate needs at least eight checks spanning a day and at least a 10% error reduction. Weekdays and weekends can have different quiet hours. Gaps in monitoring alone never establish a quiet period.
- A reset or a drop in usage starts a new forecast segment. Stale or insufficient readings hide the projection. Earlier cycles can still inform the routine.

</details>

## Updates

**Upgrading from the Rust tray** works through the existing updater. The release publishes the same program as `usage-taskbar.exe` and `usage-tray-rs.exe`. Both open the taskbar widget by default. Your existing filename and shortcuts keep working. The first launch carries over compatible preferences, including the Codex reset settings, and reads the previous history.

The widget checks GitHub at startup and hourly by default. Under **System**, you can control automatic checks and installation separately or choose **Check and install**. Close the panel to let a pending update restart the widget. The updater verifies the download and tries to restore the previous executable if the new one fails to start.

<details>
<summary>Moving from the earlier C# application</summary>

Exit the C# app and disable its separate Windows startup entry. Download the Windows executable above. If `%APPDATA%\CodexUsageTrayRs` does not yet exist, the first launch copies settings, history and notification state from `%APPDATA%\CodexUsageTray`, leaving the originals intact. Review **Start with Windows** and **Auto-use expiring Codex resets** after migration. Both start disabled in the copied settings.

</details>

## How usage is read

The widget checks for local changes about every two seconds. A complete, fresh reading avoids a routine online usage check. Missing, stale, expired or incomplete readings trigger the online fallback. Manual refresh requests an account check. Server rate limits and retry delays apply to manual checks too. Local readings can still update the widget during a cooldown.

| Provider | Local readings | Online fallback |
| --- | --- | --- |
| Codex | Recent account quota events in session JSONL files under `CODEX_HOME`, normally `%USERPROFILE%\.codex`. Live events must be at most three minutes old. | The local `codex app-server` checks the account at the interval set in **System**. Banked reset alerts, expiry reminders and auto-use request an account check every five minutes. Reminders and auto-use also check at startup and at expiry deadlines. |
| Claude | An optional [Claude Code status line](https://code.claude.com/docs/en/statusline) captures the five-hour and weekly limits after responses. | The widget checks the signed-in Claude Code account every five minutes when needed. Usage from Claude Desktop on the same account is included. A Desktop login alone does not provide CLI credentials. |

The app uses provider-reported quotas and balances. It never converts token counts into percentages or credits and never sends a prompt to measure usage.

<details>
<summary>Optional Claude Code status-line setup</summary>

If you have no existing status line, merge this entry into your Claude Code settings. Replace the path with the executable you actually run.

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"C:/Tools/usage-taskbar.exe\" --claude-statusline"
  }
}
```

The command reads the status-line input silently. If you already have a status line, keep it and use a wrapper that sends the same input to both commands and preserves your existing output. The widget leaves Claude settings alone. The online fallback works without this step.

</details>

## Privacy and local data

Settings and history live under `%APPDATA%\CodexUsageTrayRs`. Set `USAGE_TRAY_DATA_DIR` to use another folder for testing. Each provider has its own history, shared across accounts for the same Windows user. Changing accounts does not start a separate history.

| File | Contents |
| --- | --- |
| `taskbar.json` | Widget appearance, placement, provider selection, alerts and other preferences |
| `taskbar-usage-history.json` and `taskbar-claude-usage-history.json` | Timestamps, percentages, reset timing and reported numeric Codex balances, up to 28 days and 45,000 observations per provider |
| `usage-history.json` and `claude-usage-history.json` | Earlier tray readings used for continuity |
| `claude-usage.json` and `claude-account-usage.json` | Claude status-line and account readings. The newer valid capture takes precedence. |
| `settings.json` | Legacy preferences and shared records of pending Codex reset requests |

After the first successful Codex check, the app can import up to four weeks of quota events from `sessions` and `archived_sessions`. It records progress so interrupted imports can resume and leaves the source logs untouched. Account emails stay in memory for display. History contains no credentials, prompts or conversations.

The Codex CLI manages its own sign-in. The Claude integration reads `%USERPROFILE%\.claude\.credentials.json` or the directory set by `CLAUDE_CONFIG_DIR`. It sends tokens only to Anthropic’s HTTPS endpoints and saves renewed tokens back to the CLI file. The integration follows [OpenQuota’s Claude client](https://github.com/deviffyy/OpenQuota/blob/main/src-tauri/src/providers/claude/client.rs). Changes to the subscription endpoints may require an update. The app contacts GitHub for releases and has no separate analytics service.

## Troubleshooting

| Symptom | What to try |
| --- | --- |
| The widget disappeared after an update | Give it a few seconds to float. If it stays hidden, use the [custom taskbar recovery command](#custom-taskbars). |
| Codex is unavailable | Run `codex --version` and `codex login` as the same Windows user. Restart the widget after changing `PATH`. If the app server times out or returns no primary limits, update the CLI and refresh. |
| Claude is unavailable | Run `claude auth login` in Windows. Check `CLAUDE_CONFIG_DIR` if you use a custom profile. Allow a server cooldown to finish before retrying. |
| Only one tile appears | Check **Usage → Providers**. **Active** intentionally keeps one tile visible, including after a restart. Choose **Both** to pin the pair. |
| The tile still says 0% | Check **Switch to Codex credits at 0%**, refresh and confirm a current limit really is exhausted. A missing balance or stale reading prevents the switch. |
| History is blank or the estimate is still learning | Give the widget time to observe changes. A gap in coverage, a recent reset or too few readings can leave a day or forecast empty. |
| An update has downloaded but the old interface is still open | Close the panel or settings window and allow the app to restart. Check that the shortcut has no `--tray` argument. |

The custom controls currently lack screen-reader support and a dedicated high-contrast mode.

## Command line and legacy tray

Only one interface can run at a time. Exit the running one before switching. Substitute `usage-tray-rs.exe` if you kept that filename.

| PowerShell command | Action |
| --- | --- |
| `.\usage-taskbar.exe` | Start the taskbar or floating widget with the saved settings |
| `.\usage-taskbar.exe --floating` | Move the widget to the primary screen and save Floating mode |
| `.\usage-taskbar.exe --exit` | Close the widget |
| `.\usage-taskbar.exe --tray` | Start the legacy notification-area interface |
| `.\usage-taskbar.exe --tray --exit` | Close the legacy interface |

<details>
<summary>Legacy popup, settings and refresh behavior</summary>

| Notification-area popup | Legacy settings |
| :---: | :---: |
| <img src="docs/images/tray-usage-details.png" width="300" alt="Legacy popup showing daily bars, weekly and five-hour limits and banked resets"> | <img src="docs/images/settings.png" width="400" alt="Legacy settings window with separate active and idle refresh intervals"> |

- Open the gear or tray menu and press **Save** to apply changes. **Refresh now** requests a reading. **Usage history** opens the chart.
- Codex refreshes every 300 seconds by default while running. Choose 30–3600 seconds in settings. Idle checks start off. Set an idle interval to keep checking while Codex is closed.
- Available banked resets appear below the limits. The tray can notify you about new resets and remind you 1–72 hours before expiry. Auto-use is a separate opt-in.
- **Forecast & graphs** controls the forecasting method, quiet hours, projected path and quiet-hour highlighting. Hiding the projected path keeps the forecast text visible.

</details>

## Build and verify

Install stable Rust for Windows with the MSVC toolchain, C++ build tools and Windows SDK. Run these commands from the repository root.

```powershell
cargo fmt -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
.\target\release\usage-tray-rs.exe
```

Release builds set `USAGE_TRAY_VERSION` at compile time and publish the same executable under both download names.

## Acknowledgements

The taskbar widget is based on [BatTray](https://github.com/MertBak/battray) by **MertBak**. Its design inspired how the tiles display usage, how hover details open and how the settings panel works.

The ChatGPT mark belongs to OpenAI and identifies the Codex account. The Claude mark belongs to Anthropic.

The original notification-area display was inspired by [Bluetooth Battery Monitor](https://www.bluetoothgoodies.com/) from Luculent Systems, LLC. Bluetooth Battery Monitor is © 2017–2026 Luculent Systems, LLC. All Rights Reserved.
