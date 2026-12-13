# Hearth

A minimal control panel for local dev servers, built for working with several AI coding agents at once.

![Hearth dashboard](docs/screenshot.png)

When multiple agents work on your projects, each tends to start its own servers on its own ports, and you lose track of what is running. Hearth gives you and your agents one shared interface: agents start and stop servers through MCP, and you see every server in one window.

- **One interface.** Agents (Claude Code, Codex) call `ensure_running` and get a verified URL. Another agent reuses the running server instead of starting a duplicate.
- **Transparency.** Every server's state, port, URL and logs are visible, including servers started by agents that have since exited.
- **Simple control.** Start, stop and edit servers from the dashboard. Quitting the app stops everything it started. No daemon, no menu bar.

## Small enough to audit

Hearth runs commands with your permissions, so it is kept small enough to read before you trust it: about 2,000 lines, a Rust core with no dependencies beyond Tauri and serde, and an MCP bridge in plain Node with no packages. Features are deliberately minimal.

macOS-first; Linux and Windows code exists but is untested. No published binaries: build from source.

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

The MCP tab shows agent activity. Switch **Agent access** off there to block agent calls.

![MCP tab](docs/mcp.png)

## Test

```sh
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
python3 scripts/test-bridge.py   # needs the release build
```

## License

[MIT](LICENSE)
