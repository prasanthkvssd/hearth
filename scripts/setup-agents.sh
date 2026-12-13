#!/bin/sh
set -eu
repo_dir=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
bin_dir="${HOME}/.local/bin"
bridge="$bin_dir/hearthctl"
mkdir -p "$bin_dir"
if [ -e "$bridge" ] && ! cmp -s "$repo_dir/bin/hearthctl.cjs" "$bridge" && ! grep -Fq 'The Hearth agent bridge' "$bridge"; then
    echo "A different executable already exists at $bridge." >&2
    exit 1
fi
install -m 755 "$repo_dir/bin/hearthctl.cjs" "$bridge"
# Remove the bridge installed under the old name, but only if it is ours.
legacy_bridge="$bin_dir/devhubctl"
if [ -f "$legacy_bridge" ] && grep -Fq 'The DevHub agent bridge' "$legacy_bridge"; then
    rm -f "$legacy_bridge"
fi

begin='<!-- hearth:servers -->'
end='<!-- /hearth:servers -->'
rule="$begin
Use Hearth for every long-running local development server. Call \`ensure_running\` for the current project and service, and use the URL it returns. Use Hearth to inspect logs and stop services. If MCP is unavailable, use \`hearthctl\`. If Hearth is closed or unreachable, or the service is unregistered, tell the user what is missing and ask before starting the server another way. If they agree, start it in the background and report its URL and how to stop it. If Hearth reports that agent access is off (\`mcp_disabled\`), do not retry through \`hearthctl\`; tell the user and ask whether they will turn it on or want the server started another way. When the project is Hearth itself, run its dev app directly without asking, because Hearth cannot manage its own development build. Leave the server running at the end of the task unless asked to stop it.
$end"

# Re-running the installer replaces an installed rule, so wording changes reach every client.
# Hearth was called DevHub: its rule block is replaced where it stands.
legacy_begin='<!-- devhub:servers -->'
legacy_end='<!-- /devhub:servers -->'
replace_block() {
    rule_file=$1 b=$2 e=$3
    if ! grep -Fxq "$e" "$rule_file"; then
        echo "Found $b without $e in $rule_file. Fix the file, then re-run." >&2
        exit 1
    fi
    updated=$(HEARTH_RULE=$rule awk -v b="$b" -v e="$e" '
        $0 == b { print ENVIRON["HEARTH_RULE"]; skip = 1; next }
        skip && $0 == e { skip = 0; next }
        !skip' "$rule_file")
    # Write in place to keep the file's permissions and any symlink.
    printf '%s\n' "$updated" > "$rule_file"
}
add_rule() {
    rule_file=$1
    mkdir -p "$(dirname "$rule_file")"
    if [ -f "$rule_file" ] && grep -Fxq "$begin" "$rule_file"; then
        replace_block "$rule_file" "$begin" "$end"
    elif [ -f "$rule_file" ] && grep -Fxq "$legacy_begin" "$rule_file"; then
        replace_block "$rule_file" "$legacy_begin" "$legacy_end"
    else
        printf '\n%s\n' "$rule" >> "$rule_file"
    fi
}
if command -v codex >/dev/null; then
    if codex mcp get devhub >/dev/null 2>&1; then codex mcp remove devhub; fi
    if ! codex mcp get hearth >/dev/null 2>&1; then codex mcp add hearth -- "$bridge" mcp; fi
    codex_dir=${CODEX_HOME:-"$HOME/.codex"}
    rule_file="$codex_dir/AGENTS.md"
    if [ -s "$codex_dir/AGENTS.override.md" ]; then rule_file="$codex_dir/AGENTS.override.md"; fi
    add_rule "$rule_file"
fi
if command -v claude >/dev/null; then
    # Run outside project scope to avoid mistaking project registrations for global setup.
    (cd "$HOME" && if claude mcp get devhub >/dev/null 2>&1; then
        claude mcp remove --scope user devhub
    fi
    if ! claude mcp get hearth >/dev/null 2>&1; then
        claude mcp add --scope user --transport stdio hearth -- "$bridge" mcp
    fi)
    add_rule "${CLAUDE_CONFIG_DIR:-"$HOME/.claude"}/CLAUDE.md"
fi
echo "Installed $bridge. Open a fresh agent session to load the Hearth rule."
