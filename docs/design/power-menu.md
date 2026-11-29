# Power menu design

Status: built, 2026-11-28, on branch `shingle-power-menu`; the Decisions were taken on the operator's behalf and wait for review. The operator asked (2026-11-28, native session on the Latitude 5450): "we also dont have a logout, restart, stop menu yet", then "get some icons for this". The power menu is a mode of `shingle-launcher`, `shingle-launcher --power`, in the minimal style of the launcher and the lock screen, and its five actions are entries of the launcher's search too.

Sources: Shingle at `0064ecc`; the launcher's design ([launcher.md](launcher.md)), whose frosted glass (section 14, Decision 32) the menu reuses; the vendored Lucide icons in data/icons/lucide; systemd's `systemctl(1)` and `loginctl(1)` and logind's polkit actions (`org.freedesktop.login1.power-off`, `reboot`, `suspend`, allowed for the active local session by default); Wayfire's IPC at the pinned source, which has no method that ends the session.

## Summary

| # | Topic | Decision |
| --- | --- | --- |
| 1 | Process | A mode of `shingle-launcher` (`--power`), sharing its layer surface, frosted glass, input, renderer and single-instance socket |
| 2 | Actions | Lock, log out, suspend, restart, shut down, in that order; each can be renamed, hidden or given its own command in `power:` |
| 3 | Look | A row of five large buttons, each a white Lucide outline icon over its label, on the launcher's frosted panel; the focused one with a faint white fill |
| 4 | Keys and pointer | Arrows and Tab move, Enter chooses, L E U R S choose directly, Esc or a click outside closes; hover focuses, a click chooses |
| 5 | Icons | Lucide's lock, log-out, moon, rotate-ccw and power, embedded and drawn white with resvg |
| 6 | Confirmation | Log out, restart and shut down ask once more in place ("Restart?"), and turn back after `power.confirm_seconds` (4) |
| 7 | Commands | Lock runs `lock.command`; log out calls Shingle's new `shingle/quit`, else ends Shingle with SIGTERM, else `loginctl terminate-session`; the rest `systemctl suspend`, `reboot`, `poweroff` |
| 8 | Binding | Ctrl+Alt+Delete in data/shingle.yaml, and in a Wayfire import that does not bind it |
| 9 | Testing | Unit tests through a fake system, and the GPU harness group `power` with every action recorded or printed |

## 1. Process

### Decision

`shingle-launcher --power` shows the power menu instead of the launcher (crates/shingle-launcher/src/main.rs). It loads neither the index nor the layout: it reads the config, opens the same full-output overlay layer surface (namespace `shingle-power-menu`) with exclusive keyboard, asks for the same capture for the frosted glass, and draws with the same renderer on lavapipe. The menu's state is `PowerMenu` (crates/shingle-launcher/src/power.rs), its panel `power_view::build` (crates/shingle-launcher/src/power_view.rs); the Wayland client (client.rs) holds either the launcher's model or the menu and hands keys and pointer events to whichever it shows. The panel's size comes from the buttons (`power_view::themed`), so the launcher's placement, blur, fade and composition serve the menu unchanged.

The single-instance socket is shared: a second instance asks the open one to close, and the open one answers with its mode. The same mode toggles (the binding pressed again closes the menu); the other mode takes over, so Ctrl+Alt+Delete while the launcher is open closes the launcher and opens the menu, waiting until the old instance removed its socket before binding its own.

### Rejected alternatives

- **A client of its own.** It would copy the layer surface, keyboard, pointer, capture, blur and composition of the launcher, about 2900 lines of client.rs and backdrop.rs, for a panel of five buttons; the mode adds about 400 lines to the launcher's binary, beside the menu's own model, view and icons, and keeps one look.
- **Drawing it in the compositor.** It would not work under Wayfire, and the launcher's Decision 1 holds for it as well.

## 2. Actions

### Decision

Five actions, in this order: lock, log out, suspend, restart, shut down (`shingle_config::PowerAction`). Hibernate is left out: it needs swap set up for it, which neither machine has. The `power:` section of the config (crates/shingle-config/src/power.rs) gives each a `label` (empty keeps its own: Lock, Log out, Suspend, Restart, Shut down), a `command` run instead of its own, and `hidden`; `confirm_seconds` (1 to 30, default 4) is the confirmation's time. A config that hides all five is refused.

## 3. Look

### Decision

The menu takes the launcher's minimal style (its memory: "new Shingle UI defaults to the minimal style"): the panel is frosted glass, the blurred capture inside its rounded rectangle under a faint dark tint and a slim white outline, the desktop sharp and unchanged around it, the blur fading in over 0.18 s. Inside, a row of five buttons of 112 by 112 logical pixels at the default font size, 16 pixels apart, with 24 pixels of padding, so the panel is 672 by 192; it shrinks, buttons and all, on a narrow output. Each button holds its icon, 44 pixels, above its label in white; a button is a slim white outline at 19 %, the hovered one adds a 6 % white fill, the focused one has the 12 % white fill and a 50 % outline of the launcher's selected row, and one waiting for its confirmation a fully white outline. The key that chooses a button is a small dim letter in its top right corner. Below the row a centred hint line in 60 % white says "← → choose · Enter · Esc closes", or what the confirmation asks, or why an action failed. `launcher.style: classic` draws the same layout in the classic colours.

Screenshots of the harness run: the menu with Lock focused, the menu asking "Restart?", and the launcher's Restart entry asking in place ([As built](#as-built)).

## 4. Keys and pointer

### Decision

Left and Up move the focus back, Right, Down and Tab forward (Shift+Tab back), wrapping; Home and End go to the ends; Enter chooses the focused button. A letter chooses its button directly: L lock, E log out, U suspend, R restart, S shut down (E and U because L and S are taken; the letters stay with their actions when labels are renamed). Esc disarms a waiting confirmation, else closes. The pointer focuses the button it enters, a click (press and release on the same button) chooses it, and a click outside the panel closes the menu. Keys with Ctrl or Alt do nothing.

## 5. Icons

### Decision

Lucide's `lock`, `log-out`, `moon` (suspend), `rotate-ccw` (restart) and `power` (shut down), vendored in data/icons/lucide, are embedded (crates/shingle-launcher/src/lucide.rs) and drawn with resvg after replacing `currentColor` with white, as shingle-shot's toolbar does. The menu draws them at the buttons' 44 pixels with a stroke of 1.5 of Lucide's 24 units (2.75 pixels), so the large icons stay slim outlines; the launcher's Session entries show the same icons at row size with Lucide's own stroke of 2. They are named `shingle-lucide:NAME`, which no icon theme uses, and `icon_cache::resolve` draws such a name instead of looking it up, so the launcher caches them with every other icon.

## 6. Confirmation

### Decision

Log out, restart and shut down (`PowerAction::destructive`) ask once more in place: the first Enter, click or letter turns the button's label into a question ("Restart?"), its outline white and the hint into "Press Enter or click again to restart · Esc cancels"; a second one within `power.confirm_seconds` runs it. A timer turns the button back when the time is up; moving the focus with a key, choosing another action or Esc disarms it, while the pointer passing over other buttons does not, so that a second click is not lost to a wobble. Lock and suspend run at once: neither loses anything. `Confirmation` (crates/shingle-launcher/src/power.rs) is shared by the menu and the launcher.

### Rejected alternatives

- A separate dialog: more steps, and it would move the pointer target away from where the first click was.
- Holding the key: slow, and not discoverable.

## 7. Commands

### Decision

Everything an action runs goes through the `System` trait (`power::execute`), which the unit tests fake; the binary's `RealSystem` spawns through `/bin/sh -c` with the launcher's client environment, speaks Wayfire IPC, finds the compositor as the peer of the Wayland socket (`SO_PEERCRED`) and sends SIGTERM.

- An override in `power.ACTION.command` runs as written.
- **Lock** runs `$SHINGLE_LOCK`, else the config's `lock.command` (`shingle-lock` by default; a Wayfire import keeps that default). Under Wayfire `power.lock.command` names `swaylock` or anything else.
- **Log out** must end the session cleanly. Under Shingle with IPC (`WAYFIRE_SOCKET` set and `list-methods` listing it) it calls `shingle/quit`, a Shingle-only IPC method added for it (crates/shingle/src/ipc.rs), which sets the shutdown flag as SIGTERM does: the frontend saves the session and the compositor exits; the reply is sent before. Shingle started without `--ipc`, as data/shingle.desktop starts it, gives its children no `WAYFIRE_SOCKET`; when the compositor at the other end of the Wayland socket is Shingle (`/proc/PID/comm`), the menu sends it SIGTERM, which saves the session too. Otherwise, under Wayfire, it runs `loginctl terminate-session $XDG_SESSION_ID`, unless the compositor is itself a Wayland client (its own environment names `WAYLAND_DISPLAY` or `WAYLAND_SOCKET`), whose session is its host's: ending it would end the host's desktop, so the menu shows an error instead; without `XDG_SESSION_ID` it shows one too.
- **Suspend, restart and shut down** run `systemctl suspend`, `systemctl reboot` and `systemctl poweroff`, which logind authorizes for the active local session without sudo.
- `SHINGLE_POWER_DRY_RUN=1` makes the actions' own commands print what they would run (`Ran::DryRun`) instead of running it; overrides still run. The GPU harness sets it.

An action that fails stays in the menu with the reason in the hint line; one that runs ends the menu.

### Rejected alternatives

- **logind's D-Bus API directly.** It is what `systemctl` and `loginctl` call; running them keeps the launcher free of a D-Bus client and lets an override replace them with any command.
- **`loginctl terminate-session` under Shingle.** It kills the session's processes without letting Shingle save its session, which `shingle/quit` and SIGTERM both do.

## 8. Binding

### Decision

data/shingle.yaml binds `ctrl+alt+delete` to `shingle-launcher --power`. Neither Shingle's defaults nor Wayfire's (crates/shingle-config/data/wayfire-options.tsv) use Delete; it is the key people already press for this, and the seat manager turns the VT's keyboard off (logind and seatd set `K_OFF`), so the kernel does not act on it. A Wayfire import gains the same binding as a Shingle extra unless one of its bindings is Ctrl+Alt+Delete (`power::add_power_binding`), as Print gains shingle-shot.

## 9. Testing

Unit tests: the config section, its validation and the binding in the sample and an import (crates/shingle-config/src/power.rs); the menu's keys, letters, focus, pointer, confirmation and its time, the commands chosen for every action and environment through a fake `System` that records and runs nothing, the dry run, the nested-compositor refusal and the IPC framing (crates/shingle-launcher/src/power/tests.rs); the panel's layout and targets (power_view.rs); the built-in icons (lucide.rs); the Session entries and their confirmation in the launcher (model/tests.rs); `shingle/quit` (ipc.rs).

The GPU harness's group `power` (tools/gpu_test/power_checks.py) drives the real binary against offscreen Shingle and headless Wayfire. No real power action can run there: the config points lock, suspend, restart and shut down at a recording script, `SHINGLE_POWER_DRY_RUN=1` is set, a fake `systemctl` and `loginctl` that only record come first on PATH, the system bus address names nothing and `XDG_SESSION_ID` is empty, and the group fails if either fake ever ran. Log out is real: it ends that offscreen Shingle, inside the namespace.

## Decisions

The operator was not available; each open question got the brief's default or the sensible one, recorded here with the reason, for the operator to review.

1. **A mode of shingle-launcher, `--power`.** It reuses the surface, the frosted glass, input, the renderer and the single-instance socket, and adds a model, a view and the actions; a client of its own would copy most of the launcher.
2. **Five actions, no hibernate.** Hibernate needs swap set up for it.
3. **Large buttons with the icon over the label, a 19 % outline on every button and the launcher's selection on the focused one.** The outlines make five targets of the row; the fill is the launcher's, so the focus reads the same in both.
4. **E for log out and U for suspend.** L and S are taken by lock and shut down; the letters show in the buttons' corners.
5. **Lucide icons drawn at a 1.5 stroke in the menu.** At 44 pixels Lucide's 2 is 3.7 pixels, heavier than the slim outlines of the rest.
6. **Confirmation in place for log out, restart and shut down, 4 s.** The brief's few seconds; lock and suspend lose nothing.
7. **The pointer passing over other buttons keeps the question.** A second click is not lost to a wobble; keys that move the focus disarm it, as they choose something else.
8. **Ctrl+Alt+Delete.** Free in both compositors' defaults and the key people press for this.
9. **Log out by `shingle/quit`, then SIGTERM to Shingle, then `loginctl terminate-session`.** Both of the first save Shingle's session; the session file starts Shingle without `--ipc`, so the IPC alone would not do. loginctl is refused for a nested compositor, whose session is its host's.
10. **The shared single-instance socket answers with its mode.** The binding toggles, and the launcher and the menu take over from each other instead of one closing and nothing opening.
11. **The Session category, not System, for the launcher's entries.** Desktop files put system tools in System; the actions are not applications. They are left out of All, which lists applications.
12. **`SHINGLE_POWER_DRY_RUN`.** The harness must exercise the actions' own commands without running them.
13. **A WCM page, Power menu.** It was cheap: the confirmation time and a label, a command and a hidden checkbox per action, checked by the config's validation.

## As built

Built on branch `shingle-power-menu` (2026-11-28).

- **Config**: crates/shingle-config/src/power.rs (`PowerAction`, `PowerConfig`, `binds_ctrl_alt_delete`, `add_power_binding`), wired in crates/shingle-config/src/lib.rs and the Wayfire import (crates/shingle-config/src/wayfire.rs); data/shingle.yaml binds Ctrl+Alt+Delete and documents the `power:` section.
- **IPC**: `shingle/quit` in crates/shingle/src/ipc.rs; `list-methods` lists 89 methods.
- **Menu**: crates/shingle-launcher/src/power.rs (`PowerMenu`, `Confirmation`, `execute`, `System`, `RealSystem`, `entries`), crates/shingle-launcher/src/power_view.rs (`build`, `themed`), crates/shingle-launcher/src/lucide.rs; the mode in crates/shingle-launcher/src/main.rs (`--power`, `screenshot_power`, the mode handover) and crates/shingle-launcher/src/client.rs (`key_event`, `apply_power`, `run_power`, `schedule_expiry`, `describe_power`, `load_icons`).
- **WCM**: the Power menu page, since the WCM redesign rows of crates/shingle-wcm/src/schema.rs (`SECTIONS`, [wcm.md](wcm.md)); before it crates/shingle-wcm/src/ui.rs (`power_page`).
- **Launcher entries**: `EntryKind::Power`, `Catalog::build_with`, `Model::with_power`, `Effect::Power` and the question in place in view.rs.
- **Verification**: 34 new unit tests (18 in crates/shingle-launcher/src/power/tests.rs, 3 in power_view.rs, 2 in lucide.rs, 1 in backdrop.rs, 2 in model/tests.rs, 6 in crates/shingle-config/src/power.rs, 1 for `shingle/quit`, 1 for WCM's page) and 6 for the harness's helpers; the GPU harness's group `power`, 25 checks, passed 25 of 25 in each of the three final runs ([status.md](../status.md#power-menu-1)).
- **Built during the run**: the first harness run showed the menu's white icons grey, since the launcher composes icons under its panel's 30 % tint, which suits colour app icons; the menu now composes its icons over the panel (`backdrop::icons_onto`), and `--screenshot` does the same.

## A command that fails at once

Added on branch `shingle-daily-fixes` (2026-11-29). On the workstation the operator chose Lock, `shingle-lock` exited at once because `[core] plugins` lacked `session-lock`, and nothing happened that the operator could see: the menu had exited on spawning, and Shingle threw the output away.

- **Watch**: a command a power action spawns (its own command or an override) runs with standard error on a pipe and is watched for one second (crates/shingle-launcher/src/power/watch.rs, `Watch`, `WINDOW`). The panel is hidden meanwhile, unmapped with no keyboard interactivity, so that a lock client's screenshot does not show it and the keyboard goes back to the window. A command that exits unsuccessfully within the second maps the panel again and shows `NAME exited with status N: LAST LINE OF STDERR` in the hint line; the menu stays open. One that succeeds, or still runs after the second, closes the launcher as before.
- **Output**: what the command writes to standard error goes on to the launcher's, which a binding gives to Shingle. A command still running when the launcher exits keeps its pipe: `cat` copies the rest to the launcher's standard error, so that a lock client neither loses its output nor gets `EPIPE` once the launcher is gone. Without `cat` the pipe is closed.
- **Exit status**: a launcher closed after a failed action exits with status 1 and prints the reason, and Shingle, which reads the standard error of the commands its bindings start, logs both with its exit status (crates/shingle/src/children.rs).
- **Rejected**: waiting with the panel shown, since a lock client that starts captures the outputs first and would show the menu in its background; a memfd for the command's standard error, which a long-running lock client would fill without bound; a launcher that lingers without a surface until its command ends, which would hold the single-instance socket.
- **Verified**: the GPU harness group `power-keyboard` (tools/gpu_test/power_checks.py) with a lock command that prints two lines and exits with status 3: the menu hides, shows again with the status and the last line, Esc closes it with exit status 1, and Shingle's log has the status and the lock's lines.
