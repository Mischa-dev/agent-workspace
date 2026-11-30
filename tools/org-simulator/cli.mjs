import { parseArgs } from 'node:util';
import { organizations, scenarios } from './fixtures.mjs';
import { Simulation } from './simulation.mjs';

const usage = `Run a simulated software team

  node tools/org-simulator/cli.mjs [options]

  --scenario NAME     ${Object.keys(scenarios).join(', ')} (default combined)
  --org NAME          ${Object.keys(organizations).join(', ')} (default specialists)
  --compare           Run the selected scenario with every roster
  --decision CHOICE   approve or decline a pending simulated release request
  --json              Print the run state or a compact comparison as JSON
  --help              Print this help

Without a decision the run pauses at its first approval request. Rerunning
with the same options reproduces it. One tick is a simulated time step.
Exit codes are 0 for any simulated outcome, 1 for a simulator failure, and
2 for invalid arguments.`;

function readOptions() {
  const { values } = parseArgs({
    options: {
      scenario: { type: 'string', default: 'combined' },
      org: { type: 'string' },
      decision: { type: 'string' },
      compare: { type: 'boolean' },
      json: { type: 'boolean' },
      help: { type: 'boolean', short: 'h' },
    },
  });
  if (values.help) return values;
  if (!Object.hasOwn(scenarios, values.scenario)) {
    throw new Error(`Unknown scenario "${values.scenario}". Choose ${Object.keys(scenarios).join(', ')}.`);
  }
  if (values.org !== undefined && !Object.hasOwn(organizations, values.org)) {
    throw new Error(`Unknown organization "${values.org}". Choose ${Object.keys(organizations).join(', ')}.`);
  }
  if (values.compare && values.org !== undefined) {
    throw new Error('--compare uses every roster. Omit --org or --compare.');
  }
  if (values.decision !== undefined && !['approve', 'decline'].includes(values.decision)) {
    throw new Error('--decision accepts approve or decline.');
  }
  return values;
}

function run(scenario, organization, decision) {
  const sim = new Simulation(scenarios[scenario], organizations[organization]);
  sim.run();
  if (sim.state.status === 'waiting' && decision !== undefined) {
    sim.decide(decision === 'approve');
    sim.run();
  }
  return { scenario, organization, ...sim.state };
}

function comparisonRow({ organization, status, reason, tick, metrics }) {
  return { organization, status, reason, tick, ...metrics };
}

function printComparison(scenario, rows) {
  console.log(scenarios[scenario].name);
  const table = {};
  for (const { organization, reason, ...measures } of rows) {
    for (const [measure, value] of Object.entries(measures)) {
      table[measure] ??= {};
      table[measure][organization] = value;
    }
  }
  console.table(table);
  for (const row of rows) console.log(`${organizations[row.organization].name} | ${row.reason}`);
}

function printRun(result) {
  console.log(`${scenarios[result.scenario].name} | ${organizations[result.organization].name}`);
  for (const { tick, actor, task, detail } of result.events) {
    const subject = task ? ` [${task}]` : '';
    console.log(`${String(tick).padStart(3)}  ${actor}${subject}  ${detail}`);
  }
  console.log(`\n${result.status} after ${result.tick} ticks. ${result.reason}`);
  if (result.request) {
    console.log(`${result.request.question}\nRerun with --decision approve or --decision decline.`);
  }
}

function main() {
  let options;
  try {
    options = readOptions();
  } catch (error) {
    console.error(`${error.message}\nUse --help to see options.`);
    return 2;
  }
  if (options.help) {
    console.log(usage);
    return 0;
  }

  const { scenario, decision } = options;
  if (options.compare) {
    const results = Object.keys(organizations).map(key => comparisonRow(run(scenario, key, decision)));
    if (options.json) {
      console.log(JSON.stringify({ scenario, results }, null, 2));
    } else printComparison(scenario, results);
  } else {
    const result = run(scenario, options.org ?? 'specialists', decision);
    if (options.json) console.log(JSON.stringify(result, null, 2));
    else printRun(result);
  }
  return 0;
}

process.exitCode = main();
