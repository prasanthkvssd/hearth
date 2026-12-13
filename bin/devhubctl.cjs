#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const readline = require('node:readline');

const text = {type: 'string', minLength: 1};
const folder = {...text, description: 'Absolute path of the registered project folder or worktree.'};
const id = {...text, description: 'Service ID returned by list_services or ensure_running.'};
function tool(name, description, properties, required) {
  return {name, description, inputSchema: {type: 'object', properties, required, additionalProperties: false}};
}
const tools = [
  tool('list_services', 'List registered services, their states and verified URLs. Omit folder for all projects.', {folder}, []),
  tool('ensure_running', 'Start or reuse a registered development server in its project folder. Wait for readiness and return the verified URL.', {folder, service: {...text, description: 'Registered service name or ID.'}}, ['folder', 'service']),
  tool('stop_service', 'Stop this managed service and its children. Repeated calls are safe.', {id}, ['id']),
  tool('get_logs', 'Read the latest run’s output and startup diagnostics.', {id, lines: {type: 'integer', minimum: 1, maximum: 2000, default: 100}}, ['id']),
];
function fault(code, message) { return Object.assign(new Error(message), {code}); }
function validate(name, args) {
  const definition = tools.find(t => t.name === name);
  if (!definition) throw fault('unknown_tool', 'Unknown DevHub tool.');
  if (!args || typeof args !== 'object' || Array.isArray(args)) throw fault('invalid_arguments', 'Expected an arguments object.');
  const {properties, required} = definition.inputSchema;
  for (const key of required) {
    if (!Object.hasOwn(args, key)) throw fault('invalid_arguments', 'Missing ' + key);
  }
  for (const [key, value] of Object.entries(args)) {
    if (!Object.hasOwn(properties, key)) throw fault('invalid_arguments', 'Unexpected argument ' + key);
    if (key === 'lines' ? !Number.isInteger(value) || value < 1 || value > 2000 : typeof value !== 'string' || !value.trim()) {
      throw fault('invalid_arguments', 'Invalid ' + key);
    }
  }
  if (args.folder && !path.isAbsolute(args.folder)) throw fault('invalid_arguments', 'Use an absolute project folder.');
}

async function call(name, args) {
  validate(name, args);
  if (!process.getuid) throw fault('unsupported_platform', 'The DevHub agent bridge requires a Unix socket.');
  const dir = process.env.DEVHUB_RUNTIME_DIR || '/tmp/devhub-' + process.getuid();
  const unavailable = () => fault('devhub_unavailable', 'Open the DevHub desktop app on this machine, then retry.');
  const meta = await fs.promises.lstat(dir).catch(e => {
    if (e.code === 'ENOENT') throw unavailable();
    throw e;
  });
  if (!meta.isDirectory() || meta.uid !== process.getuid() || (meta.mode & 0o077)) {
    throw fault('unsafe_socket', 'Expected a private runtime directory owned by the current user.');
  }
  return new Promise((resolve, reject) => {
    const socket = net.createConnection(path.join(dir, 'control.sock'));
    const chunks = [];
    socket.on('connect', () => socket.write(JSON.stringify({tool: name, arguments: args}) + '\n'));
    socket.on('data', chunk => chunks.push(chunk));
    socket.on('error', e => reject(['ENOENT', 'ECONNREFUSED'].includes(e.code) ? unavailable() : e));
    socket.setTimeout(150000, () => socket.destroy(fault('request_timeout', 'DevHub did not respond in time. Check list_services.')));
    socket.on('end', () => {
      try {
        const reply = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        if (reply.error) throw fault(reply.error.code, reply.error.message);
        resolve(reply.result);
      } catch (e) { reject(e); }
    });
  });
}

function send(value) { process.stdout.write(JSON.stringify(value) + '\n'); }
function rpcError(id, code, message) { send({jsonrpc: '2.0', id, error: {code, message}}); }
async function mcp() {
  const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
  let initialized = false;
  const input = readline.createInterface({input: process.stdin, crlfDelay: Infinity});
  for await (const line of input) {
    let req;
    try { req = JSON.parse(line); } catch { rpcError(null, -32700, 'Parse error'); continue; }
    if (!req || req.jsonrpc !== '2.0' || typeof req.method !== 'string') {
      rpcError(null, -32600, 'Invalid Request'); continue;
    }
    if (!Object.hasOwn(req, 'id')) continue;
    const ok = result => send({jsonrpc: '2.0', id: req.id, result});
    switch (req.method) {
      case 'initialize': {
        const version = req.params?.protocolVersion;
        if (typeof version !== 'string') { rpcError(req.id, -32602, 'Missing protocolVersion'); break; }
        initialized = true;
        ok({protocolVersion: versions.includes(version) ? version : versions[0], capabilities: {tools: {}},
            serverInfo: {name: 'devhub', version: '0.1.0'}, instructions: 'Use ensure_running for registered local dev servers. The desktop app owns their lifetime.'});
        break;
      }
      case 'ping': ok({}); break;
      case 'tools/list':
        if (initialized) ok({tools}); else rpcError(req.id, -32600, 'Initialize first');
        break;
      case 'tools/call': {
        if (!initialized) { rpcError(req.id, -32600, 'Initialize first'); break; }
        const name = req.params?.name;
        if (!tools.some(t => t.name === name)) { rpcError(req.id, -32602, 'Unknown tool'); break; }
        // Allow list, logs and stop while an ensure request waits for readiness.
        call(name, req.params?.arguments ?? {}).then(value => {
          ok({content: [{type: 'text', text: JSON.stringify(value)}], structuredContent: value});
        }).catch(error => {
          ok({isError: true, content: [{type: 'text', text: JSON.stringify({code: error.code, message: error.message})}]});
        });
        break;
      }
      default: rpcError(req.id, -32601, 'Method not found');
    }
  }
}

const usage = [
  'devhubctl list [folder]',
  'devhubctl ensure <service> [folder]   (defaults to the current directory)',
  'devhubctl stop <id>',
  'devhubctl logs <id> [lines]',
  'devhubctl mcp',
].join('\n');
async function main([command, ...args]) {
  if (command === 'mcp' && !args.length) return mcp();
  if (!command || command === '--help' || command === '-h') { console.log(usage); return; }
  let value;
  if (command === 'list' && args.length <= 1) value = await call('list_services', args.length ? {folder: path.resolve(args[0])} : {});
  else if (command === 'ensure' && args.length >= 1 && args.length <= 2) value = await call('ensure_running', {service: args[0], folder: path.resolve(args[1] || '.')});
  else if (command === 'stop' && args.length === 1) value = await call('stop_service', {id: args[0]});
  else if (command === 'logs' && args.length >= 1 && args.length <= 2) value = await call('get_logs', {id: args[0], lines: args[1] ? Number(args[1]) : 100});
  else throw fault('invalid_arguments', usage);
  console.log(JSON.stringify(value, null, 2));
}
// Vite reads the same catalog when building the desktop MCP tab.
module.exports = {tools};

if (require.main === module) {
  main(process.argv.slice(2)).catch(error => {
    console.error(JSON.stringify({error: {code: error.code || 'devhub_error', message: error.message}}));
    process.exitCode = 1;
  });
}
