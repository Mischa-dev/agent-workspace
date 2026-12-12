// Runs the four room policies against dice-roll agents, thousands of bursts
// each, and prints what the room would feel like in numbers: how often the
// person is answered, how many messages and model calls a burst sets off, how
// many replies were written without seeing one posted just before, and how
// long the room takes to answer and to fall quiet.
//
//   node examples/room-lab/sim.js            the comparison table
//   node examples/room-lab/sim.js --ablate   phones with the gate and the
//                                             bounce turned off in turn
//   node examples/room-lab/sim.js --check    only the hard bounds (exit 1 on a breach)
//
// The agents here are not models. Each is a few numbers: how fast it answers,
// how often it fails to show up, and how likely it is to speak given how many
// replies it can already see. Two temperaments are run, because the research
// says models are bad at staying silent: "measured" speaks less the more has
// been said, "eager" nearly always speaks.

"use strict";
const { Room, INTENSITY } = require("./engine.js");

const AGENTS = [
  { id: "juno", talk: 0.8, latency: [3000, 7000], noShow: 0 },
  { id: "rook", talk: 0.5, latency: [4000, 9000], noShow: 0 },
  { id: "pixel", talk: 0.7, latency: [2000, 5000], noShow: 0 },
  { id: "sage", talk: 0.3, latency: [25000, 60000], noShow: 0 }, // a slow runner
  { id: "dash", talk: 0.5, latency: [4000, 9000], noShow: 0.2 }, // drops one wake in five
  { id: "builder", talk: 0.5, latency: [30000, 60000], noShow: 0, onCall: true }, // a project's worker
];

const TEMPERAMENTS = {
  measured: { base: 0.85, fall: 0.5, react: 0.35, address: 0.3 },
  eager: { base: 0.97, fall: 0.9, react: 0.1, address: 0.5 },
};

function runBurst({ policy, intensity, temperament, seed, opts, scenario }) {
  const room = new Room({ agents: AGENTS, policy, intensity, seed, opts });
  const dice = require("./engine.js").rng(seed * 7919 + 13);
  const temper = TEMPERAMENTS[temperament];
  const events = []; // { at, run }
  const posts = [];
  const breaches = [];
  let calls = 0;
  let quietAt = null;
  let stoppedAt = null;
  let humanAt = 0;
  let now = 0;

  const decide = (wake, agent) => {
    const seen = room.log.filter((m) => m.seq > room.epoch.startSeq && m.seq <= wake.seenSeq && m.author !== "human").length;
    const addressed = wake.note === "named" || wake.note === "addressed";
    if (wake.kind === "glance") {
      const keen = dice() < temper.base * Math.pow(temper.fall, seen);
      return { action: "pass", urge: keen ? 6 + Math.floor(dice() * 5) : Math.floor(dice() * 6) };
    }
    let speak = temper.base * Math.pow(temper.fall, seen);
    if (addressed || wake.kind === "turn" || wake.kind === "speak") speak = 0.95;
    if (wake.note === "nobody-yet" || wake.note === "anyone-else") speak = Math.max(speak, 0.9);
    if (dice() < speak) {
      const others = AGENTS.filter((a) => a.id !== agent.id && !a.onCall);
      const names = dice() < temper.address ? [others[Math.floor(dice() * others.length)].id] : [];
      return { action: "reply", addressed: names };
    }
    return { action: dice() < temper.react ? "react" : "pass" };
  };

  const handle = (effects) => {
    for (const effect of effects) {
      if (effect.type === "wake" || effect.type === "recheck") {
        calls += 1;
        const wake = effect.wake;
        const agent = AGENTS.find((a) => a.id === wake.agent);
        if (dice() < agent.noShow) continue; // never answers
        const [low, high] = agent.latency;
        const speed = wake.kind === "glance" ? 0.4 : 1;
        const at = now + (low + dice() * (high - low)) * speed;
        events.push({ at, run: () => handle(room.result(at, wake.id, decide(wake, agent))) });
      } else if (effect.type === "post") {
        posts.push({ at: now, agent: effect.agent, blind: effect.blind });
        const agent = AGENTS.find((a) => a.id === effect.agent);
        if (stoppedAt !== null) breaches.push("a post after Stop");
        if (agent.onCall && !scenario.mention) breaches.push("an on-call agent spoke without being named");
      } else if (effect.type === "quiet") quietAt = now;
    }
  };

  // The person: a burst of short messages, then perhaps a stop.
  const mention = scenario.mention ? [scenario.mention] : [];
  for (let i = 0; i < scenario.messages; i += 1) {
    const at = i * 1500;
    humanAt = at;
    events.push({ at, run: () => handle(room.human(at, { mentions: i === 0 ? mention : [] })) });
  }
  if (scenario.stopAfter) {
    const at = humanAt + scenario.stopAfter;
    events.push({ at, run: () => { stoppedAt = at; handle(room.stop(at)); } });
  }

  for (let guard = 0; guard < 100000; guard += 1) {
    events.sort((a, b) => a.at - b.at);
    const nextEvent = events.length ? events[0].at : Infinity;
    const nextTimer = room.nextTimerAt();
    if (nextEvent === Infinity && nextTimer === Infinity) break;
    if (nextTimer <= nextEvent) {
      now = nextTimer;
      handle(room.advance(now));
    } else {
      now = nextEvent;
      events.shift().run();
    }
    if (guard === 99999) breaches.push("did not end");
  }

  if (policy !== "everyone") {
    const budget = INTENSITY[intensity];
    const allowed = budget.wakes + (policy === "hands" ? AGENTS.filter((a) => !a.onCall).length : 0);
    if (posts.length > budget.posts) breaches.push(`${posts.length} posts over the allowance of ${budget.posts}`);
    if (room.stats.wakes > allowed) breaches.push(`${room.stats.wakes} wakes over the allowance of ${allowed}`);
  }
  return {
    posts: posts.length,
    calls,
    blind: posts.filter((p) => p.blind).length,
    first: posts.length ? posts[0].at - humanAt : null,
    last: posts.length ? posts[posts.length - 1].at - humanAt : null,
    quiet: quietAt === null ? null : quietAt - humanAt,
    breaches,
  };
}

function summarize(runs) {
  const sorted = (key) => runs.map((r) => r[key]).filter((v) => v !== null).sort((a, b) => a - b);
  const mean = (key) => runs.reduce((sum, r) => sum + r[key], 0) / runs.length;
  const at = (list, q) => (list.length ? list[Math.min(list.length - 1, Math.floor(list.length * q))] : null);
  const posts = sorted("posts");
  const totalPosts = runs.reduce((sum, r) => sum + r.posts, 0);
  return {
    answered: runs.filter((r) => r.posts > 0).length / runs.length,
    posts: mean("posts"),
    postsP95: at(posts, 0.95),
    postsMax: posts[posts.length - 1],
    calls: mean("calls"),
    callsMax: Math.max(...runs.map((r) => r.calls)),
    blind: totalPosts ? runs.reduce((sum, r) => sum + r.blind, 0) / totalPosts : 0,
    first: at(sorted("first"), 0.5),
    quiet: at(sorted("quiet"), 0.5),
    last: at(sorted("last"), 0.5),
    lastP95: at(sorted("last"), 0.95),
    breaches: runs.flatMap((r) => r.breaches),
  };
}

function row(label, s) {
  const pct = (v) => `${Math.round(v * 100)}%`.padStart(4);
  const num = (v) => v.toFixed(1).padStart(4);
  const sec = (v) => (v === null ? "   -" : `${Math.round(v / 1000)}s`.padStart(4));
  return `${label.padEnd(30)} ${pct(s.answered)}  ${num(s.posts)} ${String(s.postsP95).padStart(3)} ${String(s.postsMax).padStart(3)}   ${num(s.calls)} ${String(s.callsMax).padStart(3)}   ${pct(s.blind)}   ${sec(s.first)} ${sec(s.last)} ${sec(s.lastP95)}`;
}

const HEADER = `${"".padEnd(30)} answ  posts p95 max  calls max  blind  first last  p95`;
const RUNS = 4000;

function compare(scenario, title, variants) {
  console.log(`\n${title}`);
  console.log(HEADER);
  let breaches = [];
  for (const variant of variants) {
    const runs = [];
    for (let seed = 1; seed <= RUNS; seed += 1) runs.push(runBurst({ intensity: "normal", opts: {}, ...variant, seed, scenario }));
    const summary = summarize(runs);
    breaches = breaches.concat(summary.breaches.map((b) => `${variant.label}: ${b}`));
    console.log(row(variant.label, summary));
  }
  return breaches;
}

function main() {
  const flag = process.argv[2];
  const policies = ["everyone", "roundtable", "hands", "phones"];
  let breaches = [];
  if (flag === "--ablate") {
    const variants = [];
    for (const temperament of ["measured", "eager"]) {
      variants.push({ label: `gate + bounce, ${temperament}`, policy: "phones", temperament });
      variants.push({ label: `gate only, ${temperament}`, policy: "phones", temperament, opts: { bounce: false } });
      variants.push({ label: `bounce only, ${temperament}`, policy: "phones", temperament, opts: { gate: false } });
      variants.push({ label: `neither, ${temperament}`, policy: "phones", temperament, opts: { gate: false, bounce: false } });
    }
    breaches = compare({ messages: 3 }, "Phones, three quick messages: what the gate and the bounce each buy", variants);
  } else {
    const variants = (temperament, intensity = "normal") => policies.map((policy) => ({ label: `${policy}, ${temperament}`, policy, temperament, intensity }));
    const quiet = flag === "--check";
    const log = console.log;
    if (quiet) console.log = () => {};
    breaches = breaches.concat(
      compare({ messages: 3 }, "Three quick messages, nobody named", [...variants("measured"), ...variants("eager")]),
      compare({ messages: 1 }, "One message, nobody named", [...variants("measured"), ...variants("eager")]),
      compare({ messages: 5 }, "Five quick messages, nobody named", variants("eager")),
      compare({ messages: 1, mention: "rook" }, "One message naming one agent", variants("measured")),
      compare({ messages: 1, mention: "builder" }, "One message naming the project's worker", variants("measured")),
      compare({ messages: 2, stopAfter: 9000 }, "Two messages, then Stop nine seconds later", variants("eager")),
      compare({ messages: 3 }, "Three quick messages, quiet room", variants("eager", "quiet")),
      compare({ messages: 3 }, "Three quick messages, lively room", variants("eager", "lively")),
    );
    console.log = log;
  }
  console.log(
    "\nansw: bursts that got at least one reply. posts: agent messages per burst (mean, 95th, most).\ncalls: model calls per burst (mean, most). blind: replies written without seeing one posted before them.\nfirst, last: median seconds from the last human message to the first and the last reply (p95: the slow tail).",
  );
  if (breaches.length) {
    console.log(`\nBREACHES (${breaches.length}):`);
    for (const breach of [...new Set(breaches)]) console.log(`  ${breach}`);
    process.exit(1);
  }
  console.log(`\nNo breach of a bound in ${RUNS} bursts per row.`);
}

main();
