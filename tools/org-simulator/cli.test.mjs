import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const cli = fileURLToPath(new URL('./cli.mjs', import.meta.url));

function invoke(...args) {
  return spawnSync(process.execPath, [cli, ...args], { encoding: 'utf8' });
}

test('a default run leaves a pending decision and can replay a decline', () => {
  const paused = invoke('--json');
  assert.equal(paused.status, 0, paused.stderr);
  const pending = JSON.parse(paused.stdout);
  assert.equal(pending.status, 'waiting');
  assert.equal(pending.request.task, 'release');

  const decided = invoke('--decision', 'decline', '--json');
  assert.equal(decided.status, 0, decided.stderr);
  const declined = JSON.parse(decided.stdout);
  assert.equal(declined.status, 'declined');
  assert.deepEqual(declined.events.slice(0, pending.events.length), pending.events);
});

test('comparison uses the same scenario and matches each standalone run', () => {
  const args = ['--scenario', 'combined', '--decision', 'approve', '--json'];
  const comparison = invoke(...args, '--compare');
  assert.equal(comparison.status, 0, comparison.stderr);
  const { scenario, results } = JSON.parse(comparison.stdout);
  assert.equal(scenario, 'combined');
  assert.deepEqual(results.map(row => row.organization).sort(), ['generalists', 'specialists']);
  for (const row of results) {
    const single = invoke(...args, '--org', row.organization);
    assert.equal(single.status, 0, single.stderr);
    const run = JSON.parse(single.stdout);
    assert.equal(row.status, 'completed');
    assert.equal(row.tick, run.tick);
    for (const [key, value] of Object.entries(run.metrics)) assert.equal(row[key], value);
  }
});

test('a blocked scenario is observable, while bad arguments fail before producing JSON', () => {
  const blocked = invoke('--scenario', 'deadlock', '--json');
  assert.equal(blocked.status, 0, blocked.stderr);
  assert.equal(JSON.parse(blocked.stdout).status, 'blocked');
  for (const args of [['--scenario', 'constructor'], ['--decision', 'yes'], ['--org', 'generalists', '--compare']]) {
    const bad = invoke('--json', ...args);
    assert.equal(bad.status, 2);
    assert.equal(bad.stdout, '');
    assert.match(bad.stderr, /--help/);
  }
});
