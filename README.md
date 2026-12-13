# Hearth

A small desktop app that runs your local development servers, and lets coding agents (Claude Code, Codex) start them through MCP instead of spawning their own.

- One dashboard for every dev server, with verified URLs, ports and logs.
- Agents call `ensure_running` and get a URL back. Servers stay visible after the agent exits.
- Quitting the app stops everything it started. No daemon, no menu bar.

Small on purpose: a Rust core on Tauri and serde, and a dependency-free Node bridge. macOS-first; Linux and Windows code exists but is untested. No published binaries: build from source.

## Build

Requires Node.js 20+, Rust stable and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm ci
npm run tauri build -- --bundles app
open src-tauri/target/release/bundle/macos/Hearth.app
```

For development: `npm run tauri dev`.

## Use

Choose **Add server**, pick the project folder, and enter a foreground command such as `npm run dev`. Port policies:

- **Automatic**: the server picks its port and Hearth follows it. Put `$PORT` in the command to have Hearth assign a free one.
- **Fixed**: the server must listen on the given port.
- **Process only**: track the process, no URL.

## Connect agents (macOS)

```sh
./scripts/setup-agents.sh
```

This installs `~/.local/bin/hearthctl`, registers it as an MCP server for Claude Code and Codex, and adds a short rule to their global instructions. Start a new agent session, then ask: *"Start the frontend."*

| MCP tool | CLI |
|---|---|
| `list_services` | `hearthctl list [folder]` |
| `ensure_running` | `hearthctl ensure <service> [folder]` |
| `stop_service` | `hearthctl stop <id>` |
| `get_logs` | `hearthctl logs <id> [lines]` |

Switch **Agent access** off in the MCP tab to block agent calls.

## Test

```sh
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
python3 scripts/test-bridge.py   # needs the release build
```

## License

[MIT](LICENSE)
