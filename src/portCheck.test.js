import test from 'node:test';
import assert from 'node:assert/strict';
import {checkCommand, explicitPorts, npmOwnFlags, portWiring, usesPortVar} from './portCheck.js';

const fixed = (command, port) => checkCommand({command, port_policy: 'fixed', port});

test('detects the PORT variable in its shell forms', () => {
  for (const c of ['vite --port $PORT', 'x "${PORT}"', 'x ${PORT:-3000}', 'x ${PORT-3000}']) assert.ok(usesPortVar(c), c);
  for (const c of ['x $PORTAL', 'x $PORT_NUMBER', 'vite']) assert.ok(!usesPortVar(c), c);
});

test('finds ports written into a command', () => {
  const ports = c => explicitPorts(c).map(p => p.port);
  assert.deepEqual(ports('uvicorn main:app --port 8000'), [8000]);
  assert.deepEqual(ports('uvicorn main:app --port=8000 --reload'), [8000]);
  assert.deepEqual(ports('next dev -p 3001'), [3001]);
  assert.deepEqual(ports('PORT=4000 node server.js'), [4000]);
  assert.deepEqual(ports('gunicorn app:app --bind 0.0.0.0:9000'), [9000]);
  assert.deepEqual(ports('python3 -m http.server 8080 --bind 127.0.0.1'), [8080]);
  assert.deepEqual(ports('python manage.py runserver 8001'), [8001]);
  assert.deepEqual(ports('python manage.py runserver 0.0.0.0:8002'), [8002]);
  assert.deepEqual(ports('uvicorn main:app --reload'), []);
  assert.deepEqual(ports('vite --host 0.0.0.0'), []);
});

test('reports a command port that contradicts the fixed port', () => {
  const r = fixed('.venv/bin/uvicorn main:app --port 8000 --reload', 8002);
  assert.equal(r.level, 'error');
  assert.deepEqual(r.fixes.map(f => f.apply), [
    {command: '.venv/bin/uvicorn main:app --port 8002 --reload'},
    {port: 8000},
  ]);
});

test('accepts a command that agrees with the fixed port', () => {
  assert.equal(fixed('uvicorn main:app --port 8002', 8002), null);
  assert.equal(fixed('uvicorn main:app --port "$PORT"', 8002), null);
  assert.equal(fixed('uvicorn main:app --port 8002', '8002'), null);
});

test('suggests passing the port to tools that ignore PORT', () => {
  const r = fixed('.venv/bin/uvicorn main:app --reload', 8002);
  assert.equal(r.level, 'warning');
  assert.equal(r.fixes[0].apply.command, '.venv/bin/uvicorn main:app --reload --port "$PORT"');
  assert.equal(portWiring('npx vite').command, 'npx vite --port "$PORT" --strictPort');
  assert.equal(portWiring('flask run').command, 'flask run --port "$PORT"');
  assert.equal(portWiring('python3 -m http.server').command, 'python3 -m http.server "$PORT"');
  assert.equal(portWiring('python manage.py runserver').command, 'python manage.py runserver "$PORT"');
});

test('adds the port to the right part of a chained command', () => {
  assert.equal(
    portWiring('source .venv/bin/activate && uvicorn main:app && echo done').command,
    'source .venv/bin/activate && uvicorn main:app --port "$PORT" && echo done',
  );
  assert.equal(portWiring('uvicorn main:app 2>&1').command, 'uvicorn main:app 2>&1 --port "$PORT"');
});

test('gives advice, not a fix, when it cannot tell what a script runs', () => {
  const r = fixed('npm run dev', 5174);
  assert.equal(r.level, 'info');
  assert.deepEqual(r.fixes, []);
  assert.match(r.text, /npm run dev -- --port "\$PORT"/);
  assert.equal(fixed('node server.js', 3000).level, 'info');
});

test('offers a fixed port when the command names one', () => {
  const auto = checkCommand({command: 'npm run dev -- --port 5174', port_policy: 'automatic'});
  assert.equal(auto.level, 'info');
  assert.deepEqual(auto.fixes[0].apply, {port_policy: 'fixed', port: 5174});
  assert.equal(checkCommand({command: 'uvicorn main:app', port_policy: 'automatic'}), null);
  assert.equal(checkCommand({command: 'vite --port ${PORT:-5174}', port_policy: 'automatic'}), null);
  const r = checkCommand({command: 'uvicorn main:app --port 8000', port_policy: 'process'});
  assert.deepEqual(r.fixes[0].apply, {port_policy: 'fixed', port: 8000});
  assert.equal(checkCommand({command: 'make watch', port_policy: 'process'}), null);
});

test('waits for a complete command and port', () => {
  assert.equal(fixed('', 8002), null);
  assert.equal(fixed('uvicorn main:app --port 8000', null), null);
  assert.equal(fixed('uvicorn main:app --port 8000', 70000), null);
});

test('warns that npm keeps flags written before --', () => {
  for (const policy of ['automatic', 'fixed', 'process']) {
    const r = checkCommand({command: 'npm run dev --port 5174', port_policy: policy, port: 5174});
    assert.equal(r.level, 'warning', policy);
    assert.equal(r.fixes[0].apply.command, 'npm run dev -- --port 5174');
  }
  assert.equal(checkCommand({command: 'npm start --port=3000 && echo ok', port_policy: 'automatic'}).fixes[0].apply.command, 'npm start -- --port=3000 && echo ok');
  assert.equal(checkCommand({command: 'npm run dev --port 5174 -- --host', port_policy: 'automatic'}).fixes[0].apply.command, 'npm run dev -- --port 5174 --host');
  assert.deepEqual(npmOwnFlags('npm run dev -- --port 5174'), []);
  assert.deepEqual(npmOwnFlags('npm run dev'), []);
  assert.deepEqual(npmOwnFlags('pnpm run dev --port 5174'), []);
  assert.deepEqual(npmOwnFlags('yarn dev --port 5174'), []);
});
