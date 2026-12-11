// Room lab engine: four ways to decide who gets to speak in a group chat of
// one person and several agents. Pure and deterministic: time is passed in,
// randomness comes from a seed, and agents are whatever the driver makes them
// (a model call in the lab page, a dice roll in sim.js).
//
// The engine never writes an agent's words. It only decides who is woken and
// whether what comes back may be posted. Every wake is counted, because a
// wake is a model call somebody pays for.
//
// Driver contract:
//   room.human(t, { mentions })    a person sent a message
//   room.advance(t)                run timers that are due
//   room.result(t, wakeId, { action: "reply" | "react" | "pass" | "error",
//                            addressed: [agentId], urge: 0..10 })
//   room.stop(t), room.anyoneElse(t)
// Each call returns effects: { type: "wake" | "recheck" | "post" | "react" |
// "seen" | "drop" | "quiet" | "stopped", ... }.

(function (root, factory) {
  if (typeof module === "object" && module.exports) module.exports = factory();
  else root.RoomEngine = factory();
})(typeof self !== "undefined" ? self : this, function () {
  "use strict";

  function rng(seed) {
    let a = seed >>> 0;
    return function () {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  // What one burst of human messages may set off, by how lively the room is.
  const INTENSITY = {
    quiet: { posts: 2, wakes: 4, depth: 1, notice: 0.6, riff: 0.15, speakers: 1 },
    normal: { posts: 6, wakes: 8, depth: 3, notice: 1.0, riff: 0.45, speakers: 2 },
    lively: { posts: 9, wakes: 12, depth: 4, notice: 1.4, riff: 0.7, speakers: 3 },
  };

  const DEFAULTS = {
    settleMs: 3500, // a burst is over when the person has been quiet this long
    ttlMs: 90000, // nothing from a burst is posted after this
    gapMs: [2000, 6000], // between one agent noticing and the next
    patienceMs: 20000, // how long the room waits on someone composing
    decay: 0.5, // each step deeper, a riff is this much less likely
    gate: true, // hold the next notice while someone is composing
    bounce: true, // "the room moved while you were typing: still want to send?"
    // Today's rules (policy "everyone").
    turnAllowance: 6,
    maxChainDepth: 4,
    // Raised hands.
    handThreshold: 6,
    handStep: 1.5,
  };

  class Room {
    constructor({ agents, policy, intensity = "normal", seed = 1, opts = {} }) {
      this.agents = agents.map((a) => Object.assign({ talk: 0.5, onCall: false }, a));
      this.policyName = policy;
      this.policy = POLICIES[policy];
      if (!this.policy) throw new Error("unknown policy " + policy);
      this.cfg = Object.assign({}, DEFAULTS, INTENSITY[intensity], opts);
      this.rand = rng(seed);
      this.seq = 0;
      this.log = [];
      this.timers = [];
      this.wakes = new Map();
      this.nextWakeId = 1;
      this.lastSpoke = new Map();
      this.stats = { wakes: 0, calls: 0, posts: 0, passes: 0, reacts: 0, dropped: 0, bounced: 0, errors: 0 };
      this.epoch = this.blankEpoch(0);
      this.epoch.open = false;
      this.out = [];
      this.p = this.policy.init ? this.policy.init(this) : {};
    }

    blankEpoch(n) {
      return {
        n,
        open: true,
        settled: false,
        quiet: false,
        startSeq: this.seq,
        wakesLeft: this.cfg.wakes,
        postsLeft: this.cfg.posts,
        posts: 0,
        calls: 0,
        mentions: new Set(),
        noticed: new Set(),
        passed: new Set(),
        spoke: new Set(),
        pending: new Set(), // agents with a notice on its way
      };
    }

    // ---- public -----------------------------------------------------------

    human(t, { mentions = [] } = {}) {
      this.seq += 1;
      this.log.push({ seq: this.seq, t, author: "human", depth: 0 });
      this.policy.onHuman(this, t, mentions);
      return this.flush();
    }

    // The person is still typing: the burst isn't over yet.
    typing(t) {
      const e = this.epoch;
      if (!e.open || e.settled || !e.settleAt) return this.flush();
      e.settleAt = t + this.cfg.settleMs;
      for (const timer of this.timers) if (timer.epoch === e.n && timer.kind === "settle") timer.at = e.settleAt;
      return this.flush();
    }

    advance(t) {
      for (;;) {
        this.timers.sort((a, b) => a.at - b.at);
        const timer = this.timers[0];
        if (!timer || timer.at > t) break;
        this.timers.shift();
        if (timer.epoch !== this.epoch.n || !this.epoch.open) continue; // from a burst that is over
        if (timer.kind === "late") {
          // The room stops waiting for this one. What it sends later is still
          // looked at, while the burst is open.
          const wake = this.wakes.get(timer.data);
          if (wake && !wake.done) {
            wake.late = true;
            this.out.push({ type: "late", wake });
            if (this.policy.onLate) this.policy.onLate(this, wake, timer.at);
            else this.policy.onIdle(this, timer.at);
          }
          continue;
        }
        this.policy.onTimer(this, timer, timer.at);
      }
      return this.flush();
    }

    result(t, wakeId, outcome) {
      const wake = this.wakes.get(wakeId);
      // A second answer to the same wake (a retry, a duplicate delivery) is
      // ignored: one wake, one outcome.
      if (!wake || wake.done) return this.flush();
      wake.done = true;
      wake.doneAt = t;
      if (wake.epoch !== this.epoch.n || !this.epoch.open) {
        if (outcome.action === "reply" || outcome.action === "react") this.drop(wake, this.epoch.stopped ? "stopped" : "stale");
        this.policy.onIdle && this.policy.onIdle(this, t);
        return this.flush();
      }
      if (outcome.action === "error") this.stats.errors += 1;
      this.policy.onResult(this, wake, outcome, t);
      return this.flush();
    }

    stop(t) {
      this.epoch.open = false;
      this.epoch.stopped = true;
      this.timers = [];
      this.out.push({ type: "stopped", t, epoch: this.epoch.n });
      return this.flush();
    }

    // "Anyone else?": the person asks for one more round of voices. It is an
    // explicit go, so it may reopen a burst that went quiet or expired, with a
    // small allowance of its own.
    anyoneElse(t) {
      const e = this.epoch;
      if (e.n === 0) return this.flush();
      e.open = true;
      e.stopped = false;
      e.quiet = false;
      e.wakesLeft = Math.max(e.wakesLeft, 2);
      e.postsLeft = Math.max(e.postsLeft, 2);
      this.at(t + this.cfg.ttlMs, "ttl");
      const fresh = this.eligible().filter((a) => !e.spoke.has(a.id) && !this.busy(a.id));
      // Those who haven't looked yet first, then those who looked and said nothing.
      fresh.sort((a, b) => Number(e.noticed.has(a.id)) - Number(e.noticed.has(b.id)) || this.rand() - 0.5);
      for (const agent of fresh.slice(0, 2)) this.wake(agent.id, t, { kind: "notice", depth: 0, note: "anyone-else" });
      this.checkQuiet(t);
      return this.flush();
    }

    nextTimerAt() {
      let next = Infinity;
      if (!this.epoch.open) return next;
      for (const timer of this.timers) if (timer.epoch === this.epoch.n && timer.at < next) next = timer.at;
      return next;
    }

    // ---- shared pieces ----------------------------------------------------

    flush() {
      const out = this.out;
      this.out = [];
      return out;
    }

    at(at, kind, data) {
      this.timers.push({ at, kind, data, epoch: this.epoch.n });
    }

    agent(id) {
      return this.agents.find((a) => a.id === id);
    }

    // Agents the room may invite by itself. One that is on call (a project's
    // worker, where every wake starts paid work) is never among them: only a
    // person naming it wakes it.
    eligible() {
      return this.agents.filter((a) => !a.onCall);
    }

    // Wakes the room is still waiting on.
    composing() {
      const now = [];
      for (const wake of this.wakes.values()) if (!wake.done && !wake.late && wake.epoch === this.epoch.n) now.push(wake);
      return now;
    }

    busy(agentId) {
      return this.epoch.pending.has(agentId) || this.composing().some((w) => w.agent === agentId);
    }

    newBurst(t, mentions) {
      // A message while the last burst hasn't settled joins it. Otherwise a new
      // burst starts, and whatever the old one still had in flight is stale.
      if (!(this.epoch.open && !this.epoch.settled)) {
        this.epoch = this.blankEpoch(this.epoch.n + 1);
        this.epoch.startSeq = this.seq - 1;
      }
      for (const id of mentions) this.epoch.mentions.add(id);
      this.epoch.settleAt = t + this.cfg.settleMs;
      this.timers = this.timers.filter((timer) => !(timer.epoch === this.epoch.n && timer.kind === "settle"));
      this.at(this.epoch.settleAt, "settle");
    }

    // Reserve a wake against the burst's allowance, then hand it to the driver.
    wake(agentId, t, { kind, depth, note, free = false }) {
      const e = this.epoch;
      if (!free) {
        if (e.wakesLeft <= 0) return null;
        e.wakesLeft -= 1;
      }
      const wake = {
        id: this.nextWakeId++,
        agent: agentId,
        epoch: e.n,
        kind,
        depth,
        note: note || null,
        seenSeq: this.seq,
        startedAt: t,
        bounced: false,
        done: false,
      };
      this.wakes.set(wake.id, wake);
      if (this.policy.patient !== false) this.at(t + this.cfg.patienceMs * (kind === "glance" ? 0.4 : 1), "late", wake.id);
      e.noticed.add(agentId);
      e.calls += 1;
      this.stats.wakes += 1;
      this.stats.calls += 1;
      this.out.push({ type: "wake", wake });
      return wake;
    }

    othersPostedSince(wake) {
      return this.log.some((m) => m.seq > wake.seenSeq && m.author !== wake.agent && m.author !== "human");
    }

    post(wake, t) {
      const e = this.epoch;
      this.seq += 1;
      const blind = this.othersPostedSince(wake);
      const entry = { seq: this.seq, t, author: wake.agent, depth: wake.depth + 1, epoch: e.n, blind };
      this.log.push(entry);
      e.postsLeft -= 1;
      e.posts += 1;
      e.spoke.add(wake.agent);
      this.lastSpoke.set(wake.agent, e.n);
      this.stats.posts += 1;
      this.out.push({ type: "post", agent: wake.agent, wakeId: wake.id, seq: entry.seq, depth: entry.depth, blind, t });
      return entry;
    }

    drop(wake, reason) {
      this.stats.dropped += 1;
      this.out.push({ type: "drop", agent: wake.agent, wakeId: wake.id, reason });
    }

    react(wake) {
      this.stats.reacts += 1;
      this.out.push({ type: "react", agent: wake.agent, wakeId: wake.id });
    }

    seen(wake) {
      this.stats.passes += 1;
      this.epoch.passed.add(wake.agent);
      this.out.push({ type: "seen", agent: wake.agent, wakeId: wake.id });
    }

    // How much an agent is owed the floor: talkative ones more, and ones who
    // haven't spoken for a few bursts more, so nobody is starved or hogs it.
    weight(agent) {
      const last = this.lastSpoke.has(agent.id) ? this.lastSpoke.get(agent.id) : -3;
      const idle = Math.min(this.epoch.n - last, 4);
      return (0.15 + agent.talk) * (1 + 0.25 * idle);
    }

    pick(agents) {
      const total = agents.reduce((sum, a) => sum + this.weight(a), 0);
      let roll = this.rand() * total;
      for (const agent of agents) {
        roll -= this.weight(agent);
        if (roll <= 0) return agent;
      }
      return agents[agents.length - 1];
    }

    gap() {
      const [low, high] = this.cfg.gapMs;
      return low + this.rand() * (high - low);
    }

    checkQuiet(t) {
      const e = this.epoch;
      if (!e.open || e.quiet || !e.settled) return;
      if (this.composing().length > 0 || e.pending.size > 0) return;
      if (this.timers.some((timer) => timer.epoch === e.n && timer.kind !== "ttl")) return;
      e.quiet = true;
      this.out.push({ type: "quiet", t, epoch: e.n, posts: e.posts, calls: e.calls, seenBy: [...e.passed] });
    }

    closeOnTtl(t) {
      const e = this.epoch;
      if (!e.open) return;
      e.open = false;
      this.timers = [];
      if (!e.quiet) this.out.push({ type: "quiet", t, epoch: e.n, posts: e.posts, calls: e.calls, seenBy: [...e.passed], expired: true });
      e.quiet = true;
    }
  }

  const POLICIES = {};

  // ---- 1. Everyone is asked (what the app does in a group today) -----------
  //
  // Every message asks every other agent. A message nobody asked for gives the
  // room 6 turns; each agent message uses one and asks everyone else again,
  // until the turns or the chain depth run out. An agent still answering gets
  // the newer ask queued behind its current one.
  POLICIES.everyone = {
    patient: false, // a claim holds for its whole lease
    init() {
      return { turns: 0, queued: new Map() };
    },
    onHuman(room, t, mentions) {
      if (room.epoch.n === 0 || !room.epoch.open || room.epoch.quiet) {
        room.epoch = room.blankEpoch(room.epoch.n + 1);
        room.epoch.settled = true;
        room.p.queued = new Map();
      }
      const e = room.epoch;
      e.wakesLeft = Infinity;
      e.postsLeft = Infinity;
      e.quiet = false;
      room.p.turns = room.cfg.turnAllowance;
      for (const agent of room.agents) {
        if (agent.onCall && !mentions.includes(agent.id)) continue;
        this.ask(room, agent.id, 0, t);
      }
    },
    ask(room, agentId, depth, t) {
      if (room.composing().some((w) => w.agent === agentId)) room.p.queued.set(agentId, depth);
      else room.wake(agentId, t, { kind: "request", depth });
    },
    onTimer() {},
    onResult(room, wake, outcome, t) {
      if (outcome.action === "reply") {
        const entry = room.post(wake, t);
        room.p.turns = Math.max(room.p.turns - 1, 0);
        if (room.p.turns > 0 && entry.depth < room.cfg.maxChainDepth) {
          for (const agent of room.eligible()) if (agent.id !== wake.agent) this.ask(room, agent.id, entry.depth, t);
        }
      } else if (outcome.action === "react") room.react(wake);
      else if (outcome.action === "pass") room.seen(wake);
      this.onIdle(room, t);
    },
    onIdle(room, t) {
      if (!room.epoch.open) return;
      for (const [agentId, depth] of [...room.p.queued]) {
        if (room.composing().some((w) => w.agent === agentId)) continue;
        room.p.queued.delete(agentId);
        room.wake(agentId, t, { kind: "request", depth });
      }
      if (room.p.queued.size === 0) room.checkQuiet(t);
    },
  };

  // ---- 2. Round table (a host hands out turns) ------------------------------
  //
  // When the burst settles, the next few agents in a fixed rotation each get a
  // turn, one after another. An agent named by a speaker gets a turn too.
  POLICIES.roundtable = {
    init() {
      return { pointer: 0, queue: [] };
    },
    onHuman(room, t, mentions) {
      room.newBurst(t, mentions);
    },
    onTimer(room, timer, t) {
      if (timer.kind === "ttl") return room.closeOnTtl(t);
      if (timer.kind !== "settle") return;
      const e = room.epoch;
      e.settled = true;
      room.out.push({ type: "settled", t, posts: e.postsLeft, wakes: e.wakesLeft });
      room.at(t + room.cfg.ttlMs, "ttl");
      const queue = room.agents.filter((a) => e.mentions.has(a.id)).map((a) => ({ id: a.id, depth: 0 }));
      const table = room.eligible();
      for (let i = 0; i < table.length && queue.length < room.cfg.speakers; i += 1) {
        const agent = table[(room.p.pointer + i) % table.length];
        if (!queue.some((q) => q.id === agent.id)) queue.push({ id: agent.id, depth: 0 });
      }
      room.p.pointer = (room.p.pointer + room.cfg.speakers) % Math.max(table.length, 1);
      room.p.queue = queue;
      this.next(room, t);
    },
    next(room, t) {
      const turn = room.p.queue.shift();
      if (!turn) return room.checkQuiet(t);
      if (!room.wake(turn.id, t, { kind: "turn", depth: turn.depth })) room.checkQuiet(t);
    },
    onResult(room, wake, outcome, t) {
      if (outcome.action === "reply" && room.epoch.postsLeft > 0) {
        const entry = room.post(wake, t);
        for (const id of outcome.addressed || []) {
          const agent = room.agent(id);
          if (!agent || agent.onCall || id === wake.agent || entry.depth >= 2) continue;
          if (!room.p.queue.some((q) => q.id === id)) room.p.queue.unshift({ id, depth: entry.depth });
        }
      } else if (outcome.action === "reply") room.drop(wake, "budget");
      else if (outcome.action === "react") room.react(wake);
      else if (outcome.action === "pass") room.seen(wake);
      if (wake.late) room.checkQuiet(t);
      else this.next(room, t);
    },
    onLate(room, wake, t) {
      this.next(room, t);
    },
    onIdle(room, t) {
      room.checkQuiet(t);
    },
  };

  // ---- 3. Raised hands (everyone looks, the keenest speaks) ----------------
  //
  // When the burst settles every agent takes a quick look and says how much it
  // wants to speak (0 to 10). The keenest above a bar speaks. Then those who
  // had a hand up look again, against a higher bar.
  POLICIES.hands = {
    init() {
      return { hands: new Map(), glancing: 0, speaking: false };
    },
    onHuman(room, t, mentions) {
      room.newBurst(t, mentions);
    },
    onTimer(room, timer, t) {
      if (timer.kind === "ttl") return room.closeOnTtl(t);
      if (timer.kind !== "settle") return;
      const e = room.epoch;
      e.settled = true;
      e.wakesLeft = room.cfg.wakes + room.eligible().length; // the first look at the room
      room.out.push({ type: "settled", t, posts: e.postsLeft, wakes: e.wakesLeft });
      room.at(t + room.cfg.ttlMs, "ttl");
      room.p = { hands: new Map(), glancing: 0, speaking: false };
      for (const agent of room.agents) {
        if (e.mentions.has(agent.id)) room.p.hands.set(agent.id, 10);
        else if (!agent.onCall && room.wake(agent.id, t, { kind: "glance", depth: 0 })) room.p.glancing += 1;
      }
      this.settle(room, t);
    },
    bar(room) {
      return room.cfg.handThreshold + room.cfg.handStep * room.epoch.posts;
    },
    settle(room, t) {
      if (room.p.glancing > 0 || room.p.speaking) return;
      const bar = this.bar(room);
      let best = null;
      for (const [id, urge] of room.p.hands) {
        if (urge < bar) continue;
        if (!best || urge > best.urge || (urge === best.urge && room.rand() < 0.5)) best = { id, urge };
      }
      if (!best) return room.checkQuiet(t);
      room.p.hands.delete(best.id);
      if (room.wake(best.id, t, { kind: "speak", depth: room.epoch.posts > 0 ? 1 : 0 })) room.p.speaking = true;
      else room.checkQuiet(t);
    },
    onResult(room, wake, outcome, t) {
      if (wake.kind === "glance") {
        if (!wake.late) room.p.glancing -= 1;
        if (outcome.action === "react") room.react(wake);
        const urge = outcome.action === "error" ? 0 : Number(outcome.urge) || 0;
        if (urge > 0) room.p.hands.set(wake.agent, urge);
        if (urge < 3 && outcome.action !== "react") room.seen(wake);
        return this.settle(room, t);
      }
      if (!wake.late) room.p.speaking = false;
      if (outcome.action === "reply" && room.epoch.postsLeft > 0) {
        const entry = room.post(wake, t);
        if (entry.depth <= room.cfg.depth) {
          for (const id of outcome.addressed || []) {
            const agent = room.agent(id);
            if (agent && !agent.onCall && id !== wake.agent) room.p.hands.set(id, 10);
          }
          // Hands that were up look at what was just said.
          const bar = this.bar(room);
          for (const [id, urge] of [...room.p.hands]) {
            if (urge >= 10 || urge < bar - 2) continue;
            room.p.hands.delete(id);
            if (room.wake(id, t, { kind: "glance", depth: entry.depth })) room.p.glancing += 1;
          }
        } else room.p.hands.clear();
      } else if (outcome.action === "reply") room.drop(wake, "budget");
      else if (outcome.action === "react") room.react(wake);
      else if (outcome.action === "pass") room.seen(wake);
      this.settle(room, t);
    },
    onLate(room, wake, t) {
      if (wake.kind === "glance") room.p.glancing -= 1;
      else room.p.speaking = false;
      this.settle(room, t);
    },
    onIdle(room, t) {
      room.checkQuiet(t);
    },
  };

  // ---- 4. Phones (who happens to look, and what they do about it) -----------
  //
  // When the burst settles, each agent may or may not notice it, one after the
  // other, like friends glancing at their phones. Whoever notices sees the room
  // as it is at that moment and replies, reacts or says nothing: that part is
  // theirs. An agent's message may be noticed in turn, less and less likely the
  // deeper it goes, and for sure by whoever it names. The burst's allowance of
  // wakes and posts bounds all of it.
  POLICIES.phones = {
    onHuman(room, t, mentions) {
      room.newBurst(t, mentions);
    },
    onTimer(room, timer, t) {
      if (timer.kind === "ttl") return room.closeOnTtl(t);
      if (timer.kind === "settle") return this.settled(room, t);
      if (timer.kind === "notice") return this.notice(room, timer, t);
    },
    settled(room, t) {
      const e = room.epoch;
      e.settled = true;
      room.out.push({ type: "settled", t, posts: e.postsLeft, wakes: e.wakesLeft });
      room.at(t + room.cfg.ttlMs, "ttl");
      const named = room.agents.filter((a) => e.mentions.has(a.id));
      const others = room.eligible().filter((a) => !e.mentions.has(a.id));
      // Someone named gets first go; the rest of the room is half as likely to
      // look, but it still may.
      const scale = room.cfg.notice * (named.length ? 0.5 : 1);
      let looking = others.filter((a) => room.rand() < Math.min(a.talk * scale, 1));
      if (named.length === 0 && looking.length === 0 && others.length > 0) looking = [room.pick(others)];
      // Whoever is owed the floor most looks first; the rest in any order.
      const order = [];
      if (looking.length > 0) {
        const first = room.pick(looking);
        order.push(first, ...looking.filter((a) => a !== first).sort(() => room.rand() - 0.5));
      }
      let when = t;
      for (const agent of named) this.schedule(room, agent.id, when, 0, "named");
      if (named.length) when += room.gap();
      for (const agent of order) {
        this.schedule(room, agent.id, when, 0, null);
        when += room.gap();
      }
      room.checkQuiet(t);
    },
    schedule(room, agentId, when, depth, note) {
      room.epoch.pending.add(agentId);
      room.at(when, "notice", { agent: agentId, depth, note });
    },
    notice(room, timer, t) {
      const e = room.epoch;
      const { agent, depth, note } = timer.data;
      // One person composes at a time: the next one looks when they are done,
      // or when the room has waited long enough.
      if (room.cfg.gate) {
        if (room.composing().length > 0) {
          room.at(t + 400, "notice", timer.data);
          return;
        }
      }
      e.pending.delete(agent);
      const unanswered = e.posts === 0 && depth === 0 && e.noticed.size > 0;
      room.wake(agent, t, { kind: "notice", depth, note: note || (unanswered ? "nobody-yet" : null) });
      room.checkQuiet(t);
    },
    onResult(room, wake, outcome, t) {
      const e = room.epoch;
      if (outcome.action === "reply") {
        if (e.postsLeft <= 0) room.drop(wake, "budget");
        else if (room.cfg.bounce && !wake.bounced && room.othersPostedSince(wake)) {
          // The room moved while this was being written. The agent sees what
          // was said and decides again, once.
          wake.bounced = true;
          wake.done = false;
          wake.seenSeq = room.seq;
          room.at(t + room.cfg.patienceMs, "late", wake.id);
          e.calls += 1;
          room.stats.calls += 1;
          room.stats.bounced += 1;
          room.out.push({ type: "recheck", wake });
          return;
        } else {
          const entry = room.post(wake, t);
          this.ripple(room, wake, entry, outcome.addressed || [], t);
        }
      } else if (outcome.action === "react") room.react(wake);
      else if (outcome.action === "pass") room.seen(wake);
      this.onIdle(room, t);
    },
    // Who notices an agent's message.
    ripple(room, wake, entry, addressed, t) {
      const e = room.epoch;
      if (entry.depth > room.cfg.depth) return;
      let when = t + room.gap();
      for (const agent of room.eligible()) {
        if (agent.id === wake.agent || room.busy(agent.id)) continue;
        if (addressed.includes(agent.id)) {
          this.schedule(room, agent.id, when, entry.depth, "addressed");
          when += room.gap();
          continue;
        }
        if (e.passed.has(agent.id)) continue; // it already said it has nothing
        const chance = agent.talk * room.cfg.riff * Math.pow(room.cfg.decay, entry.depth - 1) * (e.spoke.has(agent.id) ? 0.5 : 1);
        if (room.rand() < chance) {
          this.schedule(room, agent.id, when, entry.depth, null);
          when += room.gap();
        }
      }
    },
    onIdle(room, t) {
      const e = room.epoch;
      if (!e.open || !e.settled) return;
      if (room.composing().length === 0 && e.pending.size === 0 && e.posts === 0 && !e.backup) {
        // Everyone who looked said nothing. Offer it to one who hasn't looked.
        const rest = room.eligible().filter((a) => !e.noticed.has(a.id));
        if (rest.length > 0 && e.wakesLeft > 0) {
          e.backup = true;
          this.schedule(room, room.pick(rest).id, t + room.gap(), 0, "nobody-yet");
          return;
        }
      }
      room.checkQuiet(t);
    },
  };

  return { Room, INTENSITY, DEFAULTS, POLICIES: Object.keys(POLICIES), rng };
});
