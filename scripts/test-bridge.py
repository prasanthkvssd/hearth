"""macOS release test against an isolated copy of the bundled desktop app."""
import argparse
import concurrent.futures
import contextlib
import json
import os
from pathlib import Path
import shlex
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "src-tauri/target/release/bundle/macos/Hearth.app/Contents/MacOS/hearth"
CTL = ROOT / "bin/hearthctl.cjs"


def eventually(check, seconds=15):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(0.08)
    raise AssertionError("Timed out waiting for " + check.__name__)


class Client:
    def __init__(self, env):
        self.proc = subprocess.Popen([CTL, "mcp"], env=env, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True)
        self.seq = 0
        init = self.rpc("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "1"}})
        assert "tools" in init["capabilities"]
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, msg):
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def rpc(self, method, params):
        self.seq += 1
        self.send({"jsonrpc": "2.0", "id": self.seq, "method": method, "params": params})
        response = json.loads(self.proc.stdout.readline())
        assert response["id"] == self.seq, response
        return response["result"]

    def tool(self, name, **args):
        response = self.rpc("tools/call", {"name": name, "arguments": args})
        if response.get("isError"):
            return {"error": json.loads(response["content"][0]["text"])}
        return response["structuredContent"]

    def close(self):
        if self.proc.poll() is None:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)


@contextlib.contextmanager
def desktop(env, access=True):
    app = subprocess.Popen([APP], env=env)
    try:
        def connected():
            assert app.poll() is None, "Desktop exited during setup"
            run = subprocess.run([CTL, "list"], env=env, capture_output=True, text=True)
            if access:
                return run.returncode == 0
            # With agent access off, a refusal from the app proves the socket is listening.
            return run.returncode != 0 and "mcp_disabled" in run.stderr
        eventually(connected)
        yield
    finally:
        if app.poll() is None:
            # Target this fixture's PID. Another Hearth window may be in use.
            code = f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({app.pid}).terminate'
            subprocess.run(["osascript", "-l", "JavaScript", "-e", code], check=True, stdout=subprocess.DEVNULL)
            app.wait(timeout=12)


def agent_test(runtime, env):
    def start_agent():
        cmd = ["codex", "exec", "--ephemeral", "--json", "--color", "never", "--sandbox", "read-only",
               "-C", str(ROOT), "-c", "mcp_servers.hearth.env.HEARTH_RUNTIME_DIR=" + json.dumps(str(runtime)),
               "-c", 'mcp_servers.hearth.tools.list_services.approval_mode="approve"',
               "-c", 'mcp_servers.hearth.tools.ensure_running.approval_mode="approve"',
               "Start the frontend."]
        run = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=150)
        if run.returncode:
            raise RuntimeError("Codex release test failed: " + run.stderr[-800:])
        events = [json.loads(line) for line in run.stdout.splitlines() if line.startswith("{")]
        called = any("ensure_running" in json.dumps(event) and "mcp_tool_call" in json.dumps(event)
                     for event in events)
        assert called, "Fresh session did not invoke ensure_running via MCP"
        return "\n".join(e.get("item", {}).get("text", "") for e in events)

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        answers = list(pool.map(lambda _: start_agent(), range(2)))
    rows = json.loads(subprocess.check_output([CTL, "list", ROOT], env=env))["services"]
    ready = [r for r in rows if r["name"] == "frontend" and r["state"] == "ready"]
    assert len(ready) == 1 and all(ready[0]["url"] in answer for answer in answers), answers
    print("Two fresh Codex agents returned the same verified frontend URL", flush=True)


def test(temp, with_agents):
    runtime, config = temp / "socket", temp / "config"
    config.mkdir()
    env = dict(os.environ, HEARTH_CONFIG_DIR=str(config), HEARTH_RUNTIME_DIR=str(runtime))
    repo, worktree = temp / "project", temp / "second"
    subprocess.run(["git", "init", "-q", repo], check=True)
    subprocess.run(["git", "-C", repo, "-c", "user.name=Hearth", "-c", "user.email=test@localhost",
                    "commit", "-q", "--allow-empty", "-m", "Fixture"], check=True)
    subprocess.run(["git", "-C", repo, "worktree", "add", "-q", "--detach", worktree], check=True)
    command = f'exec {shlex.quote(sys.executable)} -u -m http.server "$PORT" --bind 127.0.0.1'
    def service(id_, name, folder, cmd, **kwargs):
        return dict(id=id_, name=name, folder=str(folder), command=cmd,
                    group="Release test", port=None, port_policy="automatic") | kwargs

    with socket.socket() as external:
        external.bind(("127.0.0.1", 0))
        external.listen()
        fixed = external.getsockname()[1]
        with socket.socket() as spare:
            spare.bind(("127.0.0.1", 0))
            drift_port = spare.getsockname()[1]
        services = [
            service("frontend", "frontend", ROOT, 'npm run dev -- --port "$PORT" --strictPort'),
            service("web-a", "web", repo, command), service("web-b", "web", worktree, command),
            service("taken", "fixed", repo, command, port=fixed, port_policy="fixed"),
            service("race", "race", repo, 'echo "$PORT" > assigned; while [ ! -f go ]; do sleep .05; done; ' + command),
            service("broken", "broken", repo, "echo startup-diagnostic >&2; exit 7"),
            # No $PORT in the command, like plain `npm run dev`: Hearth follows the server's own port.
            service("drift", "drift", repo, f"exec {shlex.quote(sys.executable)} -u -m http.server {drift_port} --bind 127.0.0.1"),
        ]
        (config / "services.json").write_text(json.dumps(services))
        def cli(*args):
            return json.loads(subprocess.check_output([CTL, *map(str, args)], env=env))
        with desktop(env), contextlib.ExitStack() as stack:
            a, b = Client(env), Client(env)
            stack.callback(a.close)
            stack.callback(b.close)
            assert {t["name"] for t in a.rpc("tools/list", {})["tools"]} == {
                "list_services", "ensure_running", "stop_service", "get_logs"}
            if with_agents:
                agent_test(runtime, env)
                cli("stop", "frontend")
            def ensure(client):
                return client.tool("ensure_running", folder=str(ROOT), service="frontend")
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                first, second = pool.map(ensure, [a, b])
            assert first["url"] == second["url"] and first["pid"] == second["pid"], (first, second)
            assert urllib.request.urlopen(first["url"], timeout=3).status == 200
            a.close()
            assert b.tool("list_services", folder=str(ROOT))["services"] == [first]
            for _ in range(2):
                assert b.tool("stop_service", id="frontend")["stopped"]
            assert cli("list", ROOT)["services"][0]["state"] == "stopped"
            assert b.tool("ensure_running", folder=str(ROOT), service="unknown")["error"]["code"] == "service_not_registered"
            error = b.tool("ensure_running", folder=str(repo), service="fixed")["error"]
            assert error["code"] == "port_conflict" and str(os.getpid()) in error["message"], error
            error = b.tool("ensure_running", folder=str(repo), service="broken")["error"]
            assert error["code"] == "process_exited", error
            assert "startup-diagnostic" in str(cli("logs", "broken"))
            with socket.socket() as racer, concurrent.futures.ThreadPoolExecutor(1) as pool:
                start = pool.submit(cli, "ensure", "race", repo)
                eventually(lambda: (repo / "assigned").exists())
                port = int((repo / "assigned").read_text())
                racer.bind(("127.0.0.1", port))
                racer.listen()
                (repo / "go").touch()
                recovered = start.result(timeout=12)
                assert recovered["port"] != port and recovered["state"] == "ready"
                assert "Trying another port" in str(cli("logs", "race"))
            drift = cli("ensure", "drift", repo)
            assert drift["port"] == drift_port and drift["url"].endswith(f":{drift_port}"), drift
            assert f"chose port {drift_port}" in str(cli("logs", "drift"))
            cli("stop", "drift")
            web_a = cli("ensure", "web", repo)
            web_b = cli("ensure", "web", worktree)
            assert web_a["id"] != web_b["id"] and web_a["port"] != web_b["port"]
        for item in [web_a, web_b, recovered]:
            with socket.socket() as probe:
                assert probe.connect_ex(("127.0.0.1", item["port"])) != 0
        with socket.create_connection(("127.0.0.1", fixed), timeout=2):
            pass
        closed = subprocess.run([CTL, "list"], env=env, capture_output=True, text=True)
        assert json.loads(closed.stderr)["error"]["code"] == "hearth_unavailable"
        with desktop(env):
            assert "startup-diagnostic" in str(cli("logs", "broken"))
            assert all(r["state"] == "stopped" for r in cli("list")["services"])

        # The dashboard's Agent access switch persists as this marker file.
        disabled = config / "agent-access.disabled"
        disabled.touch()
        with desktop(env, access=False), contextlib.closing(Client(env)) as client:
            assert len(client.rpc("tools/list", {})["tools"]) == 4
            calls = [("list_services", {}), ("ensure_running", {"folder": str(repo), "service": "web"}),
                     ("stop_service", {"id": "web-a"}), ("get_logs", {"id": "broken"})]
            for name, args in calls:
                assert client.tool(name, **args)["error"]["code"] == "mcp_disabled", name
            for args in [["list"], ["ensure", "web", repo], ["stop", "web-a"], ["logs", "broken"]]:
                run = subprocess.run([CTL, *map(str, args)], env=env, capture_output=True, text=True)
                assert run.returncode == 1 and json.loads(run.stderr)["error"]["code"] == "mcp_disabled", run
            assert disabled.exists()
        disabled.unlink()
        with desktop(env):
            # Refused ensure calls must not have started anything.
            assert all(r["state"] == "stopped" for r in cli("list")["services"])
    print("Passed desktop, MCP, CLI, readiness, port races, worktrees, disk logs, quit cleanup"
          ", automatic port adoption and the agent access switch", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--agents", action="store_true", help="also run two fresh local Codex sessions")
    with tempfile.TemporaryDirectory(prefix="hearth-test-", dir="/tmp") as tmp:
        test(Path(tmp), parser.parse_args().agents)
