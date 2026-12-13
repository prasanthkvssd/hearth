# Hearth

Hearth is a Tauri desktop app that runs local development servers. The dashboard, CLI and MCP clients use the same service registry. Closing an agent leaves its servers visible in the dashboard. Quitting Hearth stops its managed process groups.

## Scope

Hearth is deliberately small so that you can read every line before trusting it with your shell. The Rust core adds no dependencies beyond Tauri and serde, and the MCP bridge is plain Node with no packages. The window is the app: quitting stops every process it owns, with no menu bar or background daemon. It is macOS-first; Linux and Windows code paths exist but are untested. There is no feature roadmap, and source is the only distribution: build it yourself, no published binaries. For a larger tool with auto-detection, environment profiles and remote machines, [localhost](https://github.com/marcellosso/localhost) is a good choice.

## Build and open the app

Install Node.js 20+, Rust stable and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS. On macOS, build the application from this checkout.

```sh
npm ci
npm run tauri build -- --bundles app
open src-tauri/target/release/bundle/macos/Hearth.app
```

You can also copy the application into Applications. For work on Hearth itself, `npm run tauri dev` runs the development build.

## Register a server

Choose **Add server**, give the service a name such as `frontend`, select its worktree folder, and enter its startup command. Register each worktree once. Use commands that run in the foreground. The desktop app executes saved commands with your user permissions and shell environment.

- **Automatic** works like a terminal. A command without `$PORT`, such as `npm run dev`, picks its own port and Hearth follows it; `PORT` is not set. A command with `$PORT` asks Hearth to choose: Hearth assigns a free port and exports it as `PORT`, e.g. `npm run dev -- --host 127.0.0.1 --port "$PORT" --strictPort` or `python3 -m http.server "$PORT" --bind 127.0.0.1`. Use that for servers that fail on a busy port instead of moving, such as Django, Flask or uvicorn, when you run several copies. A bind race triggers up to three retries on new ports. A server that ignores its assigned port is followed to the one it chose. Windows always assigns a port.
- **Fixed port** checks for an existing listener and reports its owner when visible. A server that listens on a different port fails within seconds with `wrong_port`, naming both ports. Commands may use `PORT` or an equivalent explicit port. Existing registrations with a port use this policy.
- **Process only** tracks a foreground process by PID. Existing registrations without a port use this mode. Select a port policy that supplies a verified URL before asking an agent to start the service.

A service shows **Starting** until Hearth verifies that its process group owns a listening TCP socket and can accept a loopback connection. The dashboard then shows **Ready** and the URL. After 30 seconds without a managed listener, the attempt ends with a diagnostic in the dashboard and logs. Commands already running pick up edits on their next start. Active ports also shows listeners owned by other programs.

The app keeps the five latest run logs per service in `logs/<service-id>/` alongside `services.json` in its OS app configuration directory. The dashboard and CLI show the latest run, including after reopening Hearth.

## Connect local agents on macOS

Run the installer from this checkout with Node.js on PATH.

```sh
./scripts/setup-agents.sh
```

It installs `~/.local/bin/hearthctl`, registers a user-level stdio MCP server for each installed client (Codex and Claude Code), and appends the Hearth rule to their global instructions. The installer uses the absolute binary path for MCP. Include `~/.local/bin` on your shell PATH for the CLI. Start a fresh agent session after setup. In a registered project you can ask **“Start the frontend.”**

Open **MCP** in the Hearth sidebar to see whether the local bridge is accepting requests, the number of tool calls in progress, the last tool used and the four available tools. Switch **Agent access** off to block new MCP and CLI tool calls. The setting persists when you reopen Hearth. Calls already in progress can finish, and the dashboard continues to manage your servers. A client calling a tool while access is off receives `mcp_disabled`.

The rule instructs agents to use Hearth for long-running local development servers, use its returned URL, inspect its logs, and leave servers running until asked to stop them. If Hearth is closed or the service is unregistered, the agent asks you before starting the server another way. If agent access is off in the MCP tab, the agent asks you to turn it on or to approve starting the server another way. In the Hearth repository itself, agents run the dev app directly. Re-run the installer after changing the rule: it replaces the installed copy between the `hearth:servers` markers. Agent clients apply their own tool approvals. An interactive client may prompt on first use. An unattended client needs permission for the Hearth operations it will call.

Hearth was previously called DevHub. On first launch it moves saved services from the old `local.devhub.manager` config folder. Re-running the installer replaces the `devhub` MCP registrations, the `devhubctl` bridge and the `devhub:servers` rule block with their Hearth equivalents. Update any tool permissions that name `mcp__devhub__*`.

| MCP tool | CLI equivalent | Result |
|---|---|---|
| `list_services` | `hearthctl list [folder]` | Registry, state, PID and verified URL. Omit the folder to list all projects. |
| `ensure_running` | `hearthctl ensure frontend [folder]` | Start or reuse the registered service and wait for readiness. The CLI defaults to the current folder. |
| `stop_service` | `hearthctl stop <id>` | Stop one registered service. Repeating the call is safe. |
| `get_logs` | `hearthctl logs <id> [lines]` | Latest output, up to 2,000 lines. Defaults to 100. |

If the app is closed, the bridge returns `hearth_unavailable`. For `service_not_registered`, add the named service in that folder through the dashboard. Every MCP session forwards requests to the same user-private Unix socket. Server registration and command editing are dashboard actions.

## Verification

Build the Mac application before running the release test. It launches an isolated app instance, registers test services in a temporary directory, and exercises the normal MCP and CLI entry points.

```sh
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
python3 scripts/test-bridge.py
```

For the live agent selection test, `python3 scripts/test-bridge.py --agents` also starts two fresh Codex sessions using your configured account. It grants those test sessions access to list and start services in the isolated instance. The macOS release test covers the packaged app. Other operating systems have not been release-tested. The agent bridge requires Unix local sockets.
