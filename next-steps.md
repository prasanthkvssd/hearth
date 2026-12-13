# DevHub — Next Steps

**Date:** 2026-12-13
**Status:** The macOS app, local MCP bridge, CLI and the dashboard's Agent access switch pass the automated release test. Two fresh Codex sessions independently started the same frontend. Native dashboard visual inspection is pending, including the new MCP tab.
**Guiding principle:** Keep it lightweight and personally trustworthy. A core small enough to read in one sitting beats a feature-rich app we can't audit. Every new feature is new audit surface — add deliberately.

---

## Phase 0 — Trust & Maintainability ✅ (completed 2026-12-13)

- [x] **Make it a git repo.** `git init` + first commit of the unmodified source (`ffd5cdd`).
- [x] **Add a `.gitignore`** — covers `node_modules/`, `dist/`, `src-tauri/target/`, `src-tauri/gen/schemas/` (auto-generated Tauri schemas), `.DS_Store`.
- [x] **Commit the lockfiles.** `package-lock.json` and `src-tauri/Cargo.lock` are now tracked.
- [x] **Reformat the Rust code (`cargo fmt`).** `main.rs`: 25 compressed lines → ~285 readable ones (`26a1c96`). Zero behavior change; build still compiles clean.
- [x] **Run `cargo clippy`** — zero warnings.
- [x] **Run `cargo audit`** (v0.23.0) — **no known vulnerabilities** across 447 dependencies. Four *unmaintained-crate* advisories, all transitive from the Tauri stack (chrono RUSTSEC-2026-0543, zbus_names RUSTSEC-2026-0371, zvariant RUSTSEC-2026-0370/-0372). No fixes available upstream yet — watch, don't act.
- [x] **Security read-through of `main.rs`** — findings below.
- [x] **Update the README's verification note.**

### Security review findings (2026-12-13)

**Confirmed clean:**
- `ports()` invokes `lsof`/`ss`/`netstat` with **static arguments only** — no user-controlled data, no injection surface.
- `persist()` writes config tmp-then-rename in the same directory — atomic on one filesystem.
- Concurrent starts publish one run under the registry lock and wait for the same readiness result.
- Exit handler terminates every running service on quit.
- Capability file restricts the opener plugin to `http://localhost:*` / `127.0.0.1:*`; CSP in `tauri.conf.json` unchanged; no fs plugin exposed.
- Shell execution model (`$SHELL -lc <user command>`, full user privileges) is the app's documented core design — accepted risk, not a flaw.

**Issues found (fix candidates, in priority order):**

1. **Corrupted config bricks startup (HIGH).** ~~`setup()` does `serde_json::from_slice(...)?` on `services.json`; any parse failure aborts app launch entirely.~~ **FIXED 2026-12-13:** invalid JSON is now quarantined to a timestamped `services.json.unreadable-<unixtime>` backup (previous backups are never overwritten), the app starts with an empty list, and a `startup_warning` command surfaces a dismissible banner in the UI. Verified live: corrupt config → app restarts cleanly with banner; restored config → loads normally.
2. **`terminate()` sleeps while holding the global lock (MED).** ~~The SIGTERM → 2s-wait → SIGKILL loop holds the data mutex, so all UI polling stalls during a stop; quitting with N running services can take up to N × 2s.~~ **FIXED 2026-12-13:** `stop`/`remove` now take the `Running` entry out of the map in a short lock and terminate unlocked; `stop` re-inserts the dead entry afterwards (via the entry API) so logs stay readable without clobbering a newly started instance. The exit handler still holds the lock by design — nothing needs to stay responsive at shutdown, and blocking in-flight commands prevents an orphaned late start. Quit-time worst case (N × 2s for SIGTERM-ignoring processes) unchanged.
3. **No `fsync` before rename in `persist()` (LOW).** A power loss mid-write could still leave a truncated file (the atomicity of rename covers crashes, not power loss).
4. **Orphaned children on crash (LOW).** If the app crashes (vs. quits cleanly), managed processes keep running and nothing recovers them on next launch (localhost-style "found leftover processes" recovery would fix this).
5. **Oversized log lines (fixed).** The reader consumes output in bounded 8 KiB chunks and retains the latest 2,000 entries.
6. **Editing a service doesn't affect its running process (INFO, by design).** The old command keeps running until restart. **ADDRESSED 2026-12-13:** the edit form now says so when the server is running.

## Phase 1 — Port coordination and logs

- [x] **Port readiness.** Starting is visible until a listener owned by the managed process group accepts a loopback connection. Startup failures and timeouts are recorded.
- [x] **Pass the assigned port as `PORT`.** Fixed and automatic policies share the same launch path.
- [x] **Port conflicts.** A fixed-port conflict reports the current listener when visible. Automatic allocation coordinates pending starts and retries external bind races.
- [x] **Persist logs.** Keep five run files per service in the app config directory and expose the latest run through the dashboard, CLI and MCP after relaunch.
- [ ] **Optional service suggestions.** Suggest startup commands from project files when adding a service.

## Phase 2 — Agent control

**Principle:** the DevHub desktop app stays in charge of every server; agents get (1) a tool to control it and (2) a standing instruction to use that tool. One dashboard, one arbiter of ports. An agent can finish its task and disconnect while its server stays visible in DevHub. Quitting DevHub still stops the servers it owns (confirmed intended behavior — see Non-goals).

Existing services with a saved port use the fixed policy. Existing portless commands retain process-only tracking until a port policy is selected.

### 2.1 Make starting a server reliable — `ensure_running`

- [x] **One operation, idempotent.** Caller identifies the project folder + service (e.g. `web`, `api`). If that service is already running in that folder, return its URL. Two agents requesting simultaneously must converge on the same instance.
- [x] **Folder-scoped identity.** Including the folder in the lookup lets two git worktrees run separate copies of the same service.
- [x] **Per-service port policy — fixed or automatic.**
  - *Fixed:* on conflict, report and identify the current listener (PID/process) when possible.
  - *Automatic:* coordinate assignments across pending starts, pass the selected port to the launch command, and retry if an external process wins the race.
- [x] **Ready = listening.** Return the URL only once the managed server accepts connections on that port.
- [x] **States everywhere.** `Starting` / `Ready` / startup failure — shown in both the dashboard and the tool response.

### 2.2 A small MCP bridge: `devhubctl`

- [x] **`devhubctl` executable** with two faces: `devhubctl mcp` (stdio MCP server, one per agent) and ordinary CLI commands for agents that only have shell access.
- [x] **Transport:** user-private local socket (macOS) to the running desktop app. The app owns the processes and logs, so every agent sees the same state; agents never spawn servers themselves. Keep the socket user-private (per-user dir, restrictive permissions) — this is the one new attack surface; scope it deliberately.

First release — four tools:

| Tool | What the agent gets |
|---|---|
| `list_services` | Project folder, service ID, state, and actual URL. Can filter to the current project or show everything. |
| `ensure_running` | Starts or reuses the requested service and returns its ID, state, and verified URL when ready. |
| `stop_service` | Stops one managed service by ID. Repeating the call is safe. |
| `get_logs` | Recent output for one service, including startup failures. |

Error semantics — no silent unmanaged servers:

- Project/service not registered → `service_not_registered` with the folder and instructions for adding it once in the UI.
- DevHub not running → `devhub_unavailable` with the instruction to open it.

For the first release, use the service definitions DevHub already saves; the MCP layer never creates services on its own.

### 2.3 Teach agents once, across projects

- [x] With `devhubctl` on `PATH`, one-time MCP registration per client; the standing rule goes in the client's global instructions:

| Client | One-time MCP registration | Where the standing rule goes |
|---|---|---|
| Codex | `codex mcp add devhub -- devhubctl mcp` | `~/.codex/AGENTS.md` |
| Claude Code | `claude mcp add --scope user --transport stdio devhub -- devhubctl mcp` | `~/.claude/CLAUDE.md` |

- [x] Standing rule (same text in both; `scripts/setup-agents.sh` holds the source and re-running it replaces the installed copy):

> Use DevHub for every long-running local development server. Call `ensure_running` for the current project and service, and use the URL it returns. Use DevHub to inspect logs and stop services. If MCP is unavailable, use `devhubctl`. If DevHub is closed or unreachable, or the service is unregistered, tell the user what is missing and ask before starting the server another way. If they agree, start it in the background and report its URL and how to stop it. If DevHub reports that agent access is off (`mcp_disabled`), do not retry through `devhubctl`; tell the user and ask whether they will turn it on or want the server started another way. When the project is DevHub itself, run its dev app directly without asking, because DevHub cannot manage its own development build. Leave the server running at the end of the task unless asked to stop it.

### 2.4 Release test on macOS

- [x] Two fresh Codex CLI sessions given only “Start the frontend” called the installed DevHub MCP bridge and returned one verified URL for this repository’s Vite frontend. Each noninteractive test session received per-tool approval for listing and starting services on its isolated socket.
- [x] Two independent stdio clients making concurrent starts received one service ID, PID and URL. Disconnecting one left it running. The other stopped it twice successfully. The registry used by the dashboard reflected both states.
- [x] An occupied fixed port reported the external PID. An external listener taking an automatically allocated port during launch triggered a successful retry.
- [x] Two registered Git worktrees with the same service name ran on independent ports.
- [x] Quitting the packaged app stopped its managed servers and left the external listener reachable. Reopening the app recovered the latest startup logs.
- [ ] Inspect the native dashboard row through the ready → stopped transition. The macOS environment did not grant Computer Use access for a visual check.

Reproduce with `python3 scripts/test-bridge.py` after building the Mac app. Add `--agents` for the two live Codex sessions. Setup for Codex and Claude Code is in the [README](README.md).

### 2.5 MCP tab in the dashboard

- [x] **MCP sidebar tab** showing whether the local bridge accepts requests, calls in progress, the last tool called and the four tools. The tool list is read from `devhubctl`'s catalog at build time, so the tab and the MCP server cannot drift.
- [x] **Agent access switch.** Off blocks every new MCP and CLI tool call with `mcp_disabled`; calls already in progress finish, and the dashboard keeps managing servers. The setting persists as `agent-access.disabled` in the config directory; a missing file means on, so existing installs keep access.
- [x] A failed preference write leaves the switch and request admission in agreement (Rust unit test in `ipc.rs`).
- [x] Release test: launching with access off refuses all four tools over MCP and the CLI while `tools/list` still works, starts nothing, and keeps the setting; removing the marker restores access.
- [ ] Inspect the MCP tab in the native app: the switch, status labels, and the narrow-window layout.

### 2.6 Port policy follows intent

- [x] **Automatic without `$PORT` behaves like a terminal.** DevHub sets no `PORT`, waits for the server's process group to open a port, gives it 1 second to open the rest, and takes the lowest. `$PORT` in the command opts in to a DevHub-assigned port. Windows always assigns.
- [x] **An assigned port is still a suggestion.** If the server's own process group listens on another port instead (plain `vite dev` moving from a busy 5173 to 5174), DevHub uses that port after a 2-second grace period, or at once if a foreign process holds the suggested port, and logs the switch. Lowest port wins, so a web server beats a debugger port.
- [x] **Fixed must match.** A server listening elsewhere fails within seconds with `wrong_port`, naming both ports and the fix, instead of a 30-second `startup_timeout`.
- [x] Covered by Rust tests in `manager.rs` and the release test (`drift` service). Process-group port lookup uses `lsof -g` on macOS and `ss` on Linux; Windows keeps the assigned-port-only check.

## Phase 3 — Other optional, medium-effort items

Each grows the audit surface; only if genuinely needed.

- [ ] **Service dependencies** (`depends_on`): start in order, wait for dependency port-readiness before starting dependents. Builds directly on Phase 1 readiness check.
- [ ] **Secrets in Keychain** for env vars (via a keyring plugin — note: this *does* add a dependency).

## Maintenance policy (ongoing)

- Update dependencies **deliberately**, not automatically: a few times a year, read changelogs, run `cargo audit` + `npm audit` after.
- Run `cargo clippy` before merging any change to `main.rs`.
- Keep the feature set small. Before adding anything: "does this add dependencies? does this add code paths that execute commands?"
- Treat **localhost app** ([marcellosso/localhost](https://github.com/marcellosso/localhost), MIT) as a *reference implementation to study*, not a tool to adopt or a target to replicate. Cherry-pick ideas that fit the lightweight philosophy; ignore the rest.

## Non-goals (decided 2026-12-13)

- **Adopting localhost app as the daily tool.** It's a 2-month-old, 15-star, unnotarized binary whose job is executing arbitrary commands — reasonable to admire, unreasonable to trust blindly.
- **Docker-based management (Dockge etc.)** — different model; adds a containerization requirement.
- **pm2 / process-compose parity** — production-oriented, terminal-first; different trust and usage model.
- **Apple notarization** — requires a $99/yr Developer account. For personal builds, accept the right-click → Open dance on reinstalls.
- **Feature-parity with anything.** DevHub's value is that it's ours, small, and readable.
- **Window close ≠ quit (menu bar / tray mode).** Decided 2026-12-13: quit-stops-all is the intended design, not a limitation — the window is the app, and closing it deliberately ends everything DevHub owns. localhost app's background-core + menu-bar architecture deliberately not adopted.

## Remaining work

Complete the native dashboard visual check. The optional project suggestions and Phase 3 features can be scheduled separately.
