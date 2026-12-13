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

add_rule() {
    rule_file=$1
    mkdir -p "$(dirname "$rule_file")"
    if [ -f "$rule_file" ] && grep -Fq '<!-- devhub:servers -->' "$rule_file"; then return; fi
    cat >> "$rule_file" <<'RULE'

<!-- devhub:servers -->
Use DevHub for every long-running local development server. Call `ensure_running` for the current project and service, and use the URL it returns. Use DevHub to inspect logs and stop services. If MCP is unavailable, use `devhubctl`. If DevHub is closed or the service is unregistered, report what is needed before starting the server. Leave the server running at the end of the task unless asked to stop it.
<!-- /devhub:servers -->
RULE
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
