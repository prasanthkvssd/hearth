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

## Phase 2 — Optional, medium effort (only if Phase 1 proves out)

Each of these grows the audit surface; skip unless genuinely needed.

- [ ] **Service dependencies** (`depends_on`): start in order, wait for dependency port-readiness before starting dependents. Builds directly on Phase 1 readiness check.
- [ ] **Secrets in Keychain** for env vars (via a keyring plugin — note: this *does* add a dependency).
- [ ] **MCP server** for AI agents (Claude/Cursor): stdio JSON-RPC wrapper around the existing commands (`list`, `start`, `stop`, `logs`). Attractive, but new attack surface — only if agent-driven development becomes a real workflow.
- [ ] **Window close ≠ quit** (menu bar companion). Hard with Tauri's webview architecture on macOS; deprioritize. Current behavior (quit = stop all) is acceptable and even desirable for this use case.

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

## Suggested order

1. Phase 0 in full (one session).
2. Port readiness + `$PORT` + conflict pre-check (they're one coherent change to `start`/`list`).
3. Disk logs.
4. Everything else only as needed.
