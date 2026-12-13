# DevHub — Next Steps

**Date:** 2026-12-13
**Status:** Prototype builds and runs successfully on macOS (verified 2026-12-12: 353 crates compiled clean, app launches, config persistence works).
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
- Double-start guard in `start()`; the whole function holds the data mutex, so concurrent starts serialize.
- Exit handler terminates every running service on quit.
- Capability file restricts the opener plugin to `http://localhost:*` / `127.0.0.1:*`; CSP in `tauri.conf.json` unchanged; no fs plugin exposed.
- Shell execution model (`$SHELL -lc <user command>`, full user privileges) is the app's documented core design — accepted risk, not a flaw.

**Issues found (fix candidates, in priority order):**

1. **Corrupted config bricks startup (HIGH).** ~~`setup()` does `serde_json::from_slice(...)?` on `services.json`; any parse failure aborts app launch entirely.~~ **FIXED 2026-12-13:** invalid JSON is now quarantined to a timestamped `services.json.unreadable-<unixtime>` backup (previous backups are never overwritten), the app starts with an empty list, and a `startup_warning` command surfaces a dismissible banner in the UI. Verified live: corrupt config → app restarts cleanly with banner; restored config → loads normally.
2. **`terminate()` sleeps while holding the global lock (MED).** ~~The SIGTERM → 2s-wait → SIGKILL loop holds the data mutex, so all UI polling stalls during a stop; quitting with N running services can take up to N × 2s.~~ **FIXED 2026-12-13:** `stop`/`remove` now take the `Running` entry out of the map in a short lock and terminate unlocked; `stop` re-inserts the dead entry afterwards (via the entry API) so logs stay readable without clobbering a newly started instance. The exit handler still holds the lock by design — nothing needs to stay responsive at shutdown, and blocking in-flight commands prevents an orphaned late start. Quit-time worst case (N × 2s for SIGTERM-ignoring processes) unchanged.
3. **No `fsync` before rename in `persist()` (LOW).** A power loss mid-write could still leave a truncated file (the atomicity of rename covers crashes, not power loss).
4. **Orphaned children on crash (LOW).** If the app crashes (vs. quits cleanly), managed processes keep running and nothing recovers them on next launch (localhost-style "found leftover processes" recovery would fix this).
5. **Unbounded single-line memory in log capture (LOW).** The 2000-line cap doesn't bound line *length*; a process emitting one giant line can balloon memory.
6. **Editing a service doesn't affect its running process (INFO, by design).** The old command keeps running until restart. Fine, but the UI doesn't say so.

## Phase 1 — High-value features, zero new dependencies

All implementable with the Rust standard library plus crates already in the tree (`serde_json`, `libc`). No new trust surface.

- [ ] **Port readiness as the real "Running" signal.** Today a service shows Running as long as the process is alive — a server that crashed-on-boot but left the shell hanging still looks "Running". Fix: in `list`, attempt a TCP connect to `127.0.0.1:<port>`; only report running if it accepts. (`std::net::TcpStream::connect_timeout`.)
- [ ] **Inject `$PORT` into the command.** When a service has a port configured, spawn with `PORT=<port>` in the environment, so startup commands can use `-p $PORT` / `--port $PORT` and stay consistent with the stored port. One line in `start`.
- [ ] **Port conflict pre-check on start.** Before spawning, check whether the configured port is already listening (via the same `lsof` machinery already used in `ports`) and report who holds it (PID/process) instead of letting the spawned process die confusingly with EADDRINUSE. Read-only detection; no auto-killing.
- [ ] **Persist logs to disk.** Today logs are in-memory only (~2000 lines) and die with the service/app. Append each run's output to `~/Library/Application Support/local.devhub/logs/<service-id>/<timestamp>.log`, keep the last N runs. Keeps the UI unchanged; adds survivability.
- [ ] **(Optional) Language-based service suggestions.** When adding a service, scan the chosen folder and pre-fill the command: `package.json` scripts → `npm run dev`; FastAPI/Django/Flask + `.venv` → `uvicorn`/`manage.py runserver`; `docker-compose.yml` → `docker compose up`; `Cargo.toml` → `cargo run`. Suggestions only — user reviews before saving. Uses existing `serde_json`; pure file reads.

## Phase 2 — Agent control: one dashboard, agents as clients (planned 2026-12-13)

**Principle:** the DevHub desktop app stays in charge of every server; agents get (1) a tool to control it and (2) a standing instruction to use that tool. One dashboard, one arbiter of ports. An agent can finish its task and disconnect while its server stays visible in DevHub. Quitting DevHub still stops the servers it owns (confirmed intended behavior — see Non-goals).

Context: Active ports already shows listeners started outside DevHub; the missing piece is that `start` doesn't consult that information. This phase closes that gap. Foundation: Phase 1's port readiness, `$PORT` injection, and conflict pre-check are prerequisites for everything below.

### 2.1 Make starting a server reliable — `ensure_running`

- [ ] **One operation, idempotent.** Caller identifies the project folder + service (e.g. `web`, `api`). If that service is already running in that folder, return its URL. Two agents requesting simultaneously must converge on the same instance.
- [ ] **Folder-scoped identity.** Including the folder in the lookup lets two git worktrees run separate copies of the same service.
- [ ] **Per-service port policy — fixed or automatic.**
  - *Fixed:* on conflict, report and identify the current listener (PID/process) when possible.
  - *Automatic:* coordinate assignments across pending starts, pass the selected port to the launch command, and retry if an external process wins the race.
- [ ] **Ready = listening.** Return the URL only once the managed server accepts connections on that port.
- [ ] **States everywhere.** `Starting` / `Ready` / startup failure — shown in both the dashboard and the tool response.

### 2.2 A small MCP bridge: `devhubctl`

- [ ] **`devhubctl` executable** with two faces: `devhubctl mcp` (stdio MCP server, one per agent) and ordinary CLI commands for agents that only have shell access.
- [ ] **Transport:** user-private local socket (macOS) to the running desktop app. The app owns the processes and logs, so every agent sees the same state; agents never spawn servers themselves. Keep the socket user-private (per-user dir, restrictive permissions) — this is the one new attack surface; scope it deliberately.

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

- [ ] With `devhubctl` on `PATH`, one-time MCP registration per client; the standing rule goes in the client's global instructions:

| Client | One-time MCP registration | Where the standing rule goes |
|---|---|---|
| Codex | `codex mcp add devhub -- devhubctl mcp` | `~/.codex/AGENTS.md` |
| Claude Code | `claude mcp add --scope user --transport stdio devhub -- devhubctl mcp` | `~/.claude/CLAUDE.md` |

- [ ] Standing rule (same text in both):

> Use DevHub for every long-running local development server. Call `ensure_running` for the current project and service, and use the URL it returns. Use DevHub to inspect logs and stop services. If MCP is unavailable, use `devhubctl`. If DevHub is closed or the service is unregistered, report what is needed before starting the server. Leave the server running at the end of the task unless asked to stop it.

### 2.4 Release test: two agents, one real project

- [ ] Two fresh agent sessions told only "start the frontend" (no mention of DevHub): both independently use the tool, return the same working URL, and the dashboard shows one row.
- [ ] Close one agent; stop the server from the other; verify the dashboard reflects both events correctly.
- [ ] Repeat with an occupied port (fixed and automatic policy) and with a second worktree.
- [ ] Quit DevHub: its managed servers exit while the external listener stays up.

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

## Suggested order

1. ~~Phase 0~~ — done 2026-12-13.
2. Phase 1 core: port readiness + `$PORT` + conflict pre-check (one coherent change to `start`/`list`) — the foundation of `ensure_running`.
3. Disk logs.
4. Phase 2 in order: 2.1 (`ensure_running`) → 2.2 (`devhubctl` MCP bridge) → 2.3 (standing rule) → 2.4 (two-agent release test).
5. Phase 3 only as needed.
