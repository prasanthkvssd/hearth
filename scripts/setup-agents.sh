#!/bin/sh
set -eu
repo_dir=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
bin_dir="${HOME}/.local/bin"
bridge="$bin_dir/devhubctl"
mkdir -p "$bin_dir"
if [ -e "$bridge" ] && ! cmp -s "$repo_dir/bin/devhubctl.cjs" "$bridge" && ! grep -Fq 'The DevHub agent bridge' "$bridge"; then
    echo "A different executable already exists at $bridge." >&2
    exit 1
fi
install -m 755 "$repo_dir/bin/devhubctl.cjs" "$bridge"

begin='<!-- devhub:servers -->'
end='<!-- /devhub:servers -->'
rule="$begin
Use DevHub for every long-running local development server. Call \`ensure_running\` for the current project and service, and use the URL it returns. Use DevHub to inspect logs and stop services. If MCP is unavailable, use \`devhubctl\`. If DevHub is closed or unreachable, or the service is unregistered, tell the user what is missing and ask before starting the server another way. If they agree, start it in the background and report its URL and how to stop it. If DevHub reports that agent access is off (\`mcp_disabled\`), do not retry through \`devhubctl\`; tell the user and ask whether they will turn it on or want the server started another way. When the project is DevHub itself, run its dev app directly without asking, because DevHub cannot manage its own development build. Leave the server running at the end of the task unless asked to stop it.
$end"

# Re-running the installer replaces an installed rule, so wording changes reach every client.
add_rule() {
    rule_file=$1
    mkdir -p "$(dirname "$rule_file")"
    if [ -f "$rule_file" ] && grep -Fxq "$begin" "$rule_file"; then
        if ! grep -Fxq "$end" "$rule_file"; then
            echo "Found $begin without $end in $rule_file. Fix the file, then re-run." >&2
            exit 1
        fi
        updated=$(DEVHUB_RULE=$rule awk -v b="$begin" -v e="$end" '
            $0 == b { print ENVIRON["DEVHUB_RULE"]; skip = 1; next }
            skip && $0 == e { skip = 0; next }
            !skip' "$rule_file")
        # Write in place to keep the file's permissions and any symlink.
        printf '%s\n' "$updated" > "$rule_file"
    else
        printf '\n%s\n' "$rule" >> "$rule_file"
    fi
}
if command -v codex >/dev/null; then
    if ! codex mcp get devhub >/dev/null 2>&1; then codex mcp add devhub -- "$bridge" mcp; fi
    codex_dir=${CODEX_HOME:-"$HOME/.codex"}
    rule_file="$codex_dir/AGENTS.md"
    if [ -s "$codex_dir/AGENTS.override.md" ]; then rule_file="$codex_dir/AGENTS.override.md"; fi
    add_rule "$rule_file"
fi
if command -v claude >/dev/null; then
    # Run outside project scope to avoid mistaking project registrations for global setup.
    (cd "$HOME" && if ! claude mcp get devhub >/dev/null 2>&1; then
        claude mcp add --scope user --transport stdio devhub -- "$bridge" mcp
    fi)
    add_rule "${CLAUDE_CONFIG_DIR:-"$HOME/.claude"}/CLAUDE.md"
fi
echo "Installed $bridge. Open a fresh agent session to load the DevHub rule."
