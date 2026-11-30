import assert from 'node:assert/strict';
import test from 'node:test';

import { organizations, plan, scenarios } from './fixtures.mjs';
import { Simulation } from './simulation.mjs';

function exercise(sim, team) {
  const snapshots = [];
  while (sim.state.status === 'running') {
    assert.ok(snapshots.length < 200, 'simulation should settle within 200 steps');
    sim.step();
    const state = structuredClone(sim.state);
    const tasks = new Map(state.tasks.map(task => [task.id, task]));
    assert.equal(tasks.size, state.tasks.length, 'each task has a unique id');
    const busy = new Set();

    for (const task of state.tasks) {
      for (const id of task.needs) {
        assert.ok(tasks.has(id), `${task.id} references missing dependency ${id}`);
        if (['working', 'review', 'awaiting_approval', 'done'].includes(task.phase)) {
          assert.equal(tasks.get(id).phase, 'done', `${task.id} started before ${id} finished`);
        }
      }
      if (task.phase === 'working') {
        const actor = team.actors.find(actor => actor.id === task.owner);
        assert.ok(actor?.skills.includes(task.skill), `${task.owner} cannot perform ${task.id}`);
      }
      const actor = task.phase === 'working' ? task.owner : task.phase === 'review' ? task.reviewer : null;
      if (actor) {
        assert.ok(!busy.has(actor), `${actor} is double-booked`);
        busy.add(actor);
      }
    }
    snapshots.push(state);
  }
  return snapshots;
}

function eventFor(events, kind, task) {
  const event = events.find(event => event.kind === kind && event.task === task);
  assert.ok(event, `expected ${kind} on ${task}`);
  return event;
}

test('the planner derives work and integration dependencies from the brief', () => {
  const tasks = plan({ deliverable: 'activity log', surfaces: ['cli', 'desktop'] });
  assert.deepEqual(tasks.map(task => task.id), ['contract', 'cli', 'desktop', 'verify', 'release']);
  assert.deepEqual(tasks.find(task => task.id === 'verify').needs, ['cli', 'desktop']);
  assert.deepEqual(tasks.find(task => task.id === 'release').needs, ['verify']);
  assert.ok(tasks.find(task => task.id === 'desktop').title.includes('activity log'));
  assert.throws(() => plan({ deliverable: 'activity log', surfaces: ['cli', 'cli'] }));
});

for (const [teamName, team] of Object.entries(organizations)) {
  test(`${teamName} can deliver after a crash, new dependency, and rejected review`, () => {
    const scenario = scenarios.combined;
    const sim = new Simulation(scenario, team);
    const snapshots = exercise(sim, team);
    assert.equal(sim.state.status, 'waiting');

    const { discover, crash, reject } = scenario.faults;
    const prerequisite = discover.prerequisite.id;
    const discovery = snapshots.findIndex(state => state.tasks.some(task => task.id === prerequisite));
    assert.ok(discovery > 0, 'new work should first appear after execution has started');
    const earlier = snapshots.slice(0, discovery);
    assert.ok(earlier.some(state => state.tasks.some(task => task.id === discover.task && task.phase === 'working')));
    const blockedTask = snapshots[discovery].tasks.find(task => task.id === discover.task);
    assert.ok(blockedTask.needs.includes(prerequisite));
    assert.equal(blockedTask.phase, 'queued');

    const { events } = sim.state;
    const assignment = eventFor(events, 'assigned', crash.task);
    const recovery = eventFor(events, 'recovered', crash.task);
    assert.notEqual(assignment.actor, recovery.actor);
    assert.ok(eventFor(events, 'expired', crash.task).tick <= recovery.tick);
    assert.equal(eventFor(events, 'stale_result', crash.task).actor, assignment.actor);
    assert.equal(eventFor(events, 'submitted', crash.task).actor, recovery.actor);

    const rejectedEvents = events.filter(event => event.task === reject.task);
    const changesAt = rejectedEvents.findIndex(event => event.kind === 'changes_requested');
    const acceptedAt = rejectedEvents.findIndex(event => event.kind === 'accepted');
    assert.ok(changesAt >= 0 && acceptedAt > changesAt);
    assert.ok(rejectedEvents.slice(changesAt + 1, acceptedAt).some(event => event.kind === 'submitted'));

    const authors = new Map();
    for (const event of events) {
      if (event.kind === 'submitted') authors.set(event.task, event.actor);
      if (event.kind === 'review_started') {
        assert.ok(authors.has(event.task), 'reviews require a submission');
        assert.notEqual(event.actor, authors.get(event.task), 'the author cannot review their own work');
        assert.ok(team.actors.find(actor => actor.id === event.actor)?.canReview);
      }
    }
    assert.ok(sim.state.metrics.reviews >= sim.state.tasks.length);
    assert.equal(sim.state.metrics.expirations, 1);
    assert.equal(sim.state.metrics.recoveries, 1);
    assert.equal(sim.state.metrics.reworks, 1);

    const gate = sim.state.request.task;
    assert.equal(sim.state.tasks.find(task => task.id === gate).phase, 'awaiting_approval');
    const paused = structuredClone(sim.state);
    sim.run();
    assert.deepEqual(sim.state, paused, 'the scheduler must wait for the decision');
    sim.decide(true);
    sim.run();
    assert.equal(sim.state.status, 'completed');
    assert.ok(sim.state.tasks.every(task => task.phase === 'done'));
    assert.equal(sim.state.request, null);
  });
}

test('the same organization and scenario replay to the same decision and outcome', () => {
  function replay() {
    const sim = new Simulation(scenarios.combined, organizations.generalists);
    sim.run();
    assert.equal(sim.state.status, 'waiting');
    const paused = structuredClone(sim.state);
    sim.decide(false);
    sim.run();
    assert.equal(sim.state.status, 'declined');
    assert.notEqual(sim.state.tasks.find(task => task.id === paused.request.task).phase, 'done');
    return { paused, declined: structuredClone(sim.state) };
  }
  assert.deepEqual(replay(), replay());
});

test('missing skills and missing independent reviewers produce a finite blocked run', () => {
  const solo = { ...organizations.generalists, actors: organizations.generalists.actors.slice(0, 1) };
  for (const [scenario, team] of [[scenarios.deadlock, organizations.specialists], [scenarios.baseline, solo]]) {
    const sim = new Simulation(scenario, team);
    exercise(sim, team);
    assert.equal(sim.state.status, 'blocked');
    assert.ok(sim.state.reason);
    assert.equal(sim.state.request, null);
    assert.ok(sim.state.tasks.some(task => task.phase !== 'done'));
  }
});

test('a newly discovered prerequisite cannot depend on the work it would block', () => {
  const scenario = structuredClone(scenarios.discovery);
  scenario.faults.discover.prerequisite.needs = ['verify'];
  assert.throws(() => new Simulation(scenario, organizations.specialists), /cycle/i);
});

test('the operator may resolve each outstanding approval once, using an explicit decision', () => {
  const sim = new Simulation(scenarios.baseline, organizations.generalists);
  assert.throws(() => sim.decide(true));
  sim.run();
  const request = structuredClone(sim.state.request);
  assert.throws(() => sim.decide('false'));
  assert.deepEqual(sim.state.request, request);
  assert.equal(sim.state.status, 'waiting');
  sim.decide(false);
  assert.throws(() => sim.decide(true));
  assert.equal(sim.state.status, 'declined');
});

test('changing review eligibility alone can unblock a prerequisite sooner', () => {
  const initial = new Simulation(scenarios.combined, organizations.specialists).run();
  const team = structuredClone(organizations.specialists);
  const engineer = team.actors.find(actor => actor.id === 'interface-engineer');
  engineer.canReview = true;
  const replay = new Simulation(scenarios.combined, team).run();
  const fixture = scenarios.combined.faults.discover.prerequisite.id;

  assert.equal(replay.status, 'waiting');
  assert.ok(eventFor(replay.events, 'accepted', fixture).tick < eventFor(initial.events, 'accepted', fixture).tick);
  assert.ok(replay.tick < initial.tick);
  assert.deepEqual(replay.metrics, initial.metrics);
});
