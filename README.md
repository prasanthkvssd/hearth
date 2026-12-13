# DevHub
Native Tauri 2 + Svelte desktop development server manager. No management HTTP server in production.

## Build locally
Install Node.js 20+ and Rust stable, plus your platform's Tauri prerequisites: https://v2.tauri.app/start/prerequisites/ . On macOS install Xcode command line tools (`xcode-select --install`). On Windows install MSVC build tools and WebView2. On Linux install the WebKitGTK and build dependencies listed in the guide.

From this directory:

```sh
npm install
npm run tauri dev
npm run tauri build
```

Install the generated bundle from `src-tauri/target/release/bundle/`. On macOS open the DMG and drag DevHub into Applications. Local unsigned builds may require OS approval; do not disable system-wide security protections.

## Usage
Add a server, choose an absolute folder, enter a command, optionally enter a port for the browser shortcut and a group. Start/stop individually or in bulk. Logs are kept in memory (last ~2000 lines). Active ports shows OS command output, including externally started services; it does not terminate them. Configuration is stored in the OS app config directory. Quit attempts to stop managed processes.

Examples: `npm run dev -- --port 5173`, `uv run uvicorn main:app --reload --port 8000`, `.venv/bin/python -m uvicorn main:app --reload` (Unix). GUI-launched apps may not inherit your terminal PATH; use absolute executable paths or configure your login shell. Commands are executed by a shell with your own privileges; only enter trusted commands. Avoid commands that daemonize or detach from their process group. Windows uses cmd.exe and taskkill; Unix uses process groups. Port numbers are user-entered shortcuts, not automatically associated with services. No automatic port conflict check, tray mode, or automatic startup yet.

## Verification status
Build-verified on macOS (Apple silicon, Dec 2026): compiles clean, launches, and service configuration persists across restarts. The Rust source has been reformatted with `cargo fmt` (no behavior change); `cargo clippy` passes with zero warnings; `cargo audit` reports no known vulnerabilities (four unmaintained-crate advisories inherited transitively from the Tauri stack are tracked in next-steps.md). Lockfiles (`package-lock.json`, `src-tauri/Cargo.lock`) are committed for reproducible builds. A first security review (2026-12-13) found no injection surfaces; findings and follow-ups are recorded in next-steps.md. Still untested: stop/restart edge cases, child-process cleanup under load, log persistence, packaging, and any OS other than macOS.
