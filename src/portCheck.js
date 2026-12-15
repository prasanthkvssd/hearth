// Checks, while a server is being added or edited, that its startup command and its
// port policy agree, and offers the edits that make them agree. Hearth passes its port
// to a server only as the PORT environment variable, which many tools ignore.

const PORT_VAR = '"$PORT"';

/** Whether a command uses Hearth's port, as $PORT, ${PORT} or ${PORT:-…}. Mirrors uses_port in manager.rs. */
export function usesPortVar(command) {
  return /\$PORT(?![A-Za-z0-9_])/.test(command) || /\$\{PORT(?:\}|:|-)/.test(command);
}

// Each pattern captures the port number in group 1.
const EXPLICIT = [
  /(?:^|\s)(?:--port|-p)(?:=|\s+)["']?(\d{1,5})(?![\d.])/g,
  /(?:^|\s)PORT=["']?(\d{1,5})(?![\d.])/g,
  /(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\]):(\d{1,5})(?!\d)/g,
  /-m\s+http\.server\s+(\d{1,5})(?![\d.])/g,
  /runserver\s+(\d{1,5})(?![\d.:])/g,
];

/** Port numbers written into a command, with the position of each number. */
export function explicitPorts(command) {
  const found = new Map();
  for (const pattern of EXPLICIT) {
    for (const m of command.matchAll(pattern)) {
      const port = Number(m[1]);
      if (port < 1 || port > 65535) continue;
      const start = m.index + m[0].lastIndexOf(m[1]);
      found.set(start, {port, start, end: start + m[1].length});
    }
  }
  return [...found.values()].sort((a, b) => a.start - b.start);
}

// Tools that ignore the PORT variable, and how each takes a port instead.
const TOOLS = [
  {name: 'uvicorn', match: /(?:^|[\s/])uvicorn(?=\s|$)/, add: `--port ${PORT_VAR}`},
  {name: 'FastAPI CLI', match: /(?:^|[\s/])fastapi\s+(?:dev|run)(?=\s|$)/, add: `--port ${PORT_VAR}`},
  {name: 'Vite', match: /(?:^|[\s/])vite(?=\s|$)/, add: `--port ${PORT_VAR} --strictPort`},
  {name: 'Flask', match: /(?:^|[\s/])flask\s+run(?=\s|$)/, add: `--port ${PORT_VAR}`},
  {name: 'Python http.server', match: /-m\s+http\.server(?=\s|$)/, add: PORT_VAR},
  {name: 'Django runserver', match: /manage\.py\s+runserver(?=\s|$)/, add: PORT_VAR},
];
const SCRIPT = /(?:^|[\s/])(?:npm|pnpm|yarn|bun)\s+(?:run\s+)?[\w:.-]+/;
const SEPARATOR = /&&|\|\||[;|]/g;

// Inserts text at the end of the shell segment that holds position `at`, before any && ; | that follows.
function appendToSegment(command, at, text) {
  SEPARATOR.lastIndex = at;
  const next = SEPARATOR.exec(command);
  const end = next ? next.index : command.length;
  const head = command.slice(0, end).trimEnd();
  return head + ' ' + text + (next ? ' ' + command.slice(end).trimStart() : '');
}

/** How to make a command listen on Hearth's port: a known tool and the edited command, a package script, or nothing known. */
export function portWiring(command) {
  for (const tool of TOOLS) {
    const m = tool.match.exec(command);
    if (m) return {kind: 'tool', tool: tool.name, command: appendToSegment(command, m.index + m[0].length, tool.add)};
  }
  const script = SCRIPT.exec(command);
  if (script) return {kind: 'script', script: script[0].trim()};
  return null;
}

const NPM_SCRIPT = /(?:^|[\s/])npm\s+(?:run(?:-script)?\s+[\w:.-]+|start|test)(?=\s|$)/g;

/**
 * Flags written after `npm run <script>` but before `--`. npm keeps those for itself
 * and does not pass them to the script. Returns each such region and where `--` belongs.
 */
export function npmOwnFlags(command) {
  const regions = [];
  for (const m of command.matchAll(NPM_SCRIPT)) {
    const from = m.index + m[0].length;
    SEPARATOR.lastIndex = from;
    const next = SEPARATOR.exec(command);
    const rest = command.slice(from, next ? next.index : command.length);
    const dashes = /(?:^|\s)--(?=\s|$)/.exec(rest);
    const own = dashes ? rest.slice(0, dashes.index) : rest;
    // `after`: where the script's own arguments start, past any existing `--`.
    const after = dashes ? from + dashes.index + dashes[0].length : from + own.length;
    if (/(?:^|\s)-/.test(own)) regions.push({start: from, end: from + own.length, after, script: m[0].trim()});
  }
  return regions;
}

function replacePorts(command, spans, port) {
  let out = command;
  for (const s of [...spans].reverse()) out = out.slice(0, s.start) + port + out.slice(s.end);
  return out;
}

/**
 * Compares a server's command with its port policy.
 * Returns null when they agree, or {level, text, fixes}: level is 'error' for a
 * contradiction, which blocks saving, 'warning' for a port that will not reach the
 * server, or 'info' for advice. Each fix holds the form fields to change.
 */
export function checkCommand({command, port_policy, port}) {
  command = (command || '').trim();
  if (!command) return null;
  const npm = npmOwnFlags(command);
  if (npm.length) {
    // Put `--` straight after the script name, merging with a `--` already there, so the flags pass through.
    let fixed = command;
    for (const r of [...npm].reverse()) {
      let own = fixed.slice(r.start, r.end);
      if (r.after > r.end) own = own.trimEnd();
      fixed = fixed.slice(0, r.start) + ' --' + own + fixed.slice(r.after);
    }
    const first = npm[0];
    return {level: 'warning', text: `npm keeps flags written before -- for itself, so ${first.script} would not receive${command.slice(first.start, first.end).trimEnd()}. Add -- after the script name:`, suggestion: fixed, fixes: [{label: 'Use this command', apply: {command: fixed}}]};
  }
  const written = explicitPorts(command);
  const distinct = [...new Set(written.map(w => w.port))];

  if (port_policy === 'fixed') {
    const fixed = Number(port);
    if (!Number.isInteger(fixed) || fixed < 1 || fixed > 65535) return null;
    if (distinct.includes(fixed) || usesPortVar(command)) return null;
    if (distinct.length) {
      const fixes = [{label: `Use port ${fixed} in the command`, apply: {command: replacePorts(command, written, fixed)}}];
      if (distinct.length === 1) fixes.push({label: `Set the fixed port to ${distinct[0]}`, apply: {port: distinct[0]}});
      return {level: 'error', text: `The command sets port ${distinct.join(', ')}, but the fixed port is ${fixed}. Hearth would wait on ${fixed} while the server listens elsewhere.`, fixes};
    }
    const wiring = portWiring(command);
    if (wiring?.kind === 'tool') {
      return {level: 'warning', text: `${wiring.tool} ignores the PORT variable, so it would start on its default port instead of ${fixed}. Pass the port in the command:`, suggestion: wiring.command, fixes: [{label: 'Use this command', apply: {command: wiring.command}}]};
    }
    if (wiring?.kind === 'script') {
      return {level: 'info', text: `Hearth passes port ${fixed} as $PORT. If ${wiring.script} does not read it, pass it on, for example: ${wiring.script} -- --port "$PORT"`, fixes: []};
    }
    return {level: 'info', text: `Hearth passes port ${fixed} as $PORT. If the server does not read it, add "$PORT" to the command.`, fixes: []};
  }

  if (port_policy === 'automatic' && distinct.length === 1 && !usesPortVar(command)) {
    return {level: 'info', text: `The command sets port ${distinct[0]}. Hearth follows the server if it moves to another port. Choose fixed port ${distinct[0]} to have Hearth report what holds the port instead.`, fixes: [{label: `Use fixed port ${distinct[0]}`, apply: {port_policy: 'fixed', port: distinct[0]}}]};
  }
  if (port_policy === 'process' && distinct.length === 1) {
    return {level: 'info', text: `The command sets port ${distinct[0]}. Choose a fixed port to get a verified URL that agents can use.`, fixes: [{label: `Use fixed port ${distinct[0]}`, apply: {port_policy: 'fixed', port: distinct[0]}}]};
  }
  return null;
}
