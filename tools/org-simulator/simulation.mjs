import { plan } from './fixtures.mjs';

const coordinator = 'coordinator';
const workTicks = 2;
const leaseTicks = 4;

function newTask(spec) {
  return {
    ...spec, needs: [...spec.needs], phase: 'queued', owner: null, reviewer: null,
    attempts: 0, artifact: null,
  };
}

function validateInputs(specs, actors, faults) {
  if (!Array.isArray(actors) || actors.some(a => !a.id || !Array.isArray(a.skills)) ||
      new Set(actors.map(a => a.id)).size !== actors.length) {
    throw new Error('Each actor needs a unique ID and a list of skills.');
  }
  const ids = new Set(specs.map(t => t.id));
  for (const [kind, fault] of Object.entries(faults)) {
    if (!['discover', 'crash', 'reject'].includes(kind) || !ids.has(fault?.task)) {
      throw new Error(`Unknown fault or target: ${kind} / ${fault?.task}.`);
    }
  }
  if (!faults.discover) return;
  const { task, prerequisite: extra } = faults.discover;
  if (!extra?.id || !extra.title || !extra.skill || !Array.isArray(extra.needs) ||
      ids.has(extra.id) || extra.needs.some(id => !ids.has(id))) {
    throw new Error('The discovered prerequisite needs a new ID and valid dependencies.');
  }
  // A prerequisite on the target or any of its descendants would create a cycle.
  const blocked = new Set([task]);
  for (const spec of specs) {
    if (spec.needs.some(id => blocked.has(id))) blocked.add(spec.id);
  }
  if (extra.needs.some(id => blocked.has(id))) throw new Error('Discovery would create a dependency cycle.');
}

export class Simulation {
  #actors;
  #faults;
  #injected = new Set();
  #leases = new Map();
  #late = [];
  #offline = new Set();
  #expiredOwner = new Map();
  #workload = new Map();

  constructor(scenario, organization) {
    const specs = plan(scenario.brief);
    this.#actors = structuredClone(organization.actors);
    this.#faults = structuredClone(scenario.faults ?? {});
    validateInputs(specs, this.#actors, this.#faults);
    this.state = {
      tick: 0, status: 'running', reason: 'The team has a plan and can claim ready work.',
      tasks: specs.map(newTask), events: [], request: null,
      metrics: { assignments: 0, reviews: 0, reworks: 0, expirations: 0, recoveries: 0 },
    };
    this.#log('planned', 'planner', null,
      `Split “${scenario.brief.deliverable}” into ${specs.length} tasks for ${scenario.brief.surfaces.join(', ')}.`);
  }

  #log(kind, actor, task, detail) {
    this.state.events.push({ tick: this.state.tick, kind, actor, task, detail });
  }

  #inject(kind, id) {
    if (this.#faults[kind]?.task !== id || this.#injected.has(kind)) return false;
    this.#injected.add(kind);
    return true;
  }

  #ready(task) {
    return task.needs.every(id => this.state.tasks.some(t => t.id === id && t.phase === 'done'));
  }

  #pick(eligible) {
    const busy = new Set(this.#offline);
    for (const t of this.state.tasks) {
      if (t.phase === 'working') busy.add(t.owner);
      if (t.phase === 'review') busy.add(t.reviewer);
    }
    // Stable roster order breaks ties. Count both implementation and review jobs.
    return this.#actors.filter(a => !busy.has(a.id) && eligible(a))
      .sort((a, b) => (this.#workload.get(a.id) ?? 0) - (this.#workload.get(b.id) ?? 0))[0];
  }

  #book(actor) {
    this.#workload.set(actor, (this.#workload.get(actor) ?? 0) + 1);
  }

  #assign() {
    const { tasks, tick, metrics } = this.state;
    // Give completed work a peer review before taking on another implementation.
    for (const t of tasks.filter(t => t.phase === 'review' && !t.reviewer)) {
      const actor = this.#pick(a => a.canReview && a.id !== t.owner);
      if (!actor) continue;
      t.reviewer = actor.id;
      this.#book(actor.id);
      this.#log('review_started', actor.id, t.id, `Reviewing ${t.owner}’s revision ${t.attempts}.`);
    }
    for (const t of tasks.filter(t => t.phase === 'queued' && this.#ready(t))) {
      const actor = this.#pick(a => a.skills.includes(t.skill));
      if (!actor) continue;
      const prior = this.#expiredOwner.get(t.id);
      t.phase = 'working';
      t.owner = actor.id;
      t.reviewer = null;
      t.artifact = null;
      t.attempts++;
      this.#book(actor.id);
      metrics.assignments++;
      this.#leases.set(t.id, { actor: actor.id, attempt: t.attempts, start: tick, lost: false });
      this.#log('assigned', actor.id, t.id, `Claimed attempt ${t.attempts} for ${t.skill} work.`);
      if (prior) {
        metrics.recoveries++;
        this.#expiredOwner.delete(t.id);
        this.#log('recovered', actor.id, t.id, `Resumed the task after ${prior}’s lease expired.`);
      }
    }
  }

  #acceptResult(t, actor, attempt, artifact) {
    const lease = this.#leases.get(t.id);
    if (!lease || lease.actor !== actor || lease.attempt !== attempt || lease.lost) {
      this.#log('stale_result', actor, t.id, `The coordinator discarded this late result from attempt ${attempt}.`);
      return;
    }
    this.#leases.delete(t.id);
    t.phase = 'review';
    t.artifact = artifact;
    this.#log('submitted', actor, t.id, `Submitted revision ${attempt} for independent review.`);
  }

  #artifact(t, lease) {
    // The artifacts and their evidence are synthetic. The reviewer inspects the
    // submitted revision, so a faulty draft and its repaired revision differ.
    const missingEvidence = this.#inject('reject', t.id);
    return {
      revision: lease.attempt, author: lease.actor, inputs: [...t.needs],
      evidence: missingEvidence ? [] : [`${t.id} acceptance check passed`],
    };
  }

  #advanceWork() {
    const { tick, metrics, tasks } = this.state;
    // Deliver the expired attempt while its replacement may still hold a claim.
    for (const late of this.#late.filter(result => result.due === tick)) {
      this.#acceptResult(late.task, late.actor, late.attempt, null);
      this.#offline.delete(late.actor);
      this.#log('online', late.actor, null, 'Available for new assignments.');
    }
    this.#late = this.#late.filter(result => result.due > tick);
    for (const t of tasks.filter(t => t.phase === 'working')) {
      const lease = this.#leases.get(t.id);
      const age = tick - lease.start;
      if (lease.lost) {
        if (age >= leaseTicks) {
          this.#leases.delete(t.id);
          this.#expiredOwner.set(t.id, lease.actor);
          metrics.expirations++;
          t.phase = 'queued';
          t.owner = null;
          this.#log('expired', coordinator, t.id, `Released ${lease.actor}’s claim on attempt ${lease.attempt}.`);
        }
      } else if (this.#inject('crash', t.id)) {
        lease.lost = true;
        this.#offline.add(lease.actor);
        this.#late.push({ task: t, actor: lease.actor, attempt: lease.attempt, due: lease.start + leaseTicks + 2 });
        this.#log('offline', lease.actor, t.id, 'Stopped reporting progress with a claim still outstanding.');
      } else if (this.#inject('discover', t.id)) {
        const extra = newTask(this.#faults.discover.prerequisite);
        tasks.push(extra);
        t.needs.push(extra.id);
        this.#leases.delete(t.id);
        t.phase = 'queued';
        this.#log('discovered', lease.actor, t.id,
          `Added prerequisite “${extra.title}” (${extra.id}) and released this task until it passes review.`);
        t.owner = null;
      } else if (age >= workTicks) {
        this.#acceptResult(t, lease.actor, lease.attempt, this.#artifact(t, lease));
      }
    }
  }

  #finishReviews() {
    const { tasks, metrics } = this.state;
    for (const t of tasks.filter(t => t.phase === 'review' && t.reviewer)) {
      metrics.reviews++;
      if (t.artifact.evidence.length === 0) {
        metrics.reworks++;
        this.#log('changes_requested', t.reviewer, t.id,
          `Revision ${t.attempts} lacks acceptance evidence. Rerun the check and attach its result.`);
        t.phase = 'queued';
        t.owner = null;
        t.reviewer = null;
      } else {
        this.#log('accepted', t.reviewer, t.id, `Accepted revision ${t.attempts} with its recorded check.`);
        if (t.gate) {
          t.phase = 'awaiting_approval';
          this.state.status = 'waiting';
          this.state.reason = 'A peer accepted the release candidate. The release decision is yours.';
          this.state.request = { task: t.id, question: `Release the candidate prepared by ${t.owner} and reviewed by ${t.reviewer}?` };
          this.#log('approval_requested', t.reviewer, t.id, this.state.request.question);
        } else {
          t.phase = 'done';
        }
      }
    }
  }

  #settle() {
    const s = this.state;
    if (s.status !== 'running') return;
    if (s.tasks.every(t => t.phase === 'done')) {
      s.status = 'completed';
      s.reason = 'All tasks passed peer review and the release was approved.';
      this.#log('completed', coordinator, null, s.reason);
      return;
    }
    if (this.#leases.size || this.#late.length || s.tasks.some(t => t.phase === 'review' && t.reviewer)) return;
    const review = s.tasks.find(t => t.phase === 'review');
    const unstaffed = s.tasks.find(t => t.phase === 'queued' && this.#ready(t));
    s.status = 'blocked';
    s.reason = review ? `No independent reviewer is available for ${review.id} (author: ${review.owner}).`
      : unstaffed ? `Nobody on this roster has the ${unstaffed.skill} skill required for ${unstaffed.id}.`
      : 'The remaining tasks are waiting on unfinished prerequisites.';
    this.#log('blocked', coordinator, review?.id ?? unstaffed?.id ?? null, s.reason);
  }

  step() {
    if (this.state.status !== 'running') return this.state;
    this.state.tick++;
    this.#finishReviews();
    this.#advanceWork();
    this.#assign();
    this.#settle();
    return this.state;
  }

  run() {
    while (this.state.status === 'running') this.step();
    return this.state;
  }

  decide(approved) {
    const s = this.state;
    if (s.status !== 'waiting' || !s.request || typeof approved !== 'boolean') {
      throw new Error('An outstanding approval request and a boolean decision are required.');
    }
    const t = s.tasks.find(t => t.id === s.request.task);
    s.request = null;
    t.phase = approved ? 'done' : 'failed';
    s.status = approved ? 'running' : 'declined';
    s.reason = approved ? 'Release approved.' : 'The operator declined the release.';
    this.#log(approved ? 'approved' : 'declined', 'operator', t.id, s.reason);
    this.#settle();
    return this.state;
  }
}
