import { organizations, scenarios } from './fixtures.mjs';
import { Simulation } from './simulation.mjs';

const byId = id => document.getElementById(id);
const scenarioSelect = byId('scenario');
const organizationSelect = byId('organization');
const actorSelect = byId('actor');
const customizedTeams = new Map();
const skillOptions = new Set(['desktop']);
for (const { actors } of Object.values(organizations)) {
  for (const actor of actors) {
    for (const skill of actor.skills) skillOptions.add(skill);
  }
}
let draftActors;

const statuses = {
  running: 'Simulation in progress',
  waiting: 'Waiting for your decision',
  completed: 'Project completed',
  blocked: 'Project blocked',
  declined: 'Approval declined',
};

const phases = {
  queued: 'Queued',
  working: 'In progress',
  review: 'Peer review',
  awaiting_approval: 'Awaiting approval',
  done: 'Done',
  failed: 'Failed',
};

const metrics = {
  assignments: 'Assignments',
  reviews: 'Peer reviews',
  reworks: 'Reworks',
  expirations: 'Expired leases',
  recoveries: 'Recoveries',
};

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function addOptions(select, catalog) {
  for (const [key, entry] of Object.entries(catalog)) {
    select.add(new Option(entry.name, key));
  }
}

function activeRoster() {
  return customizedTeams.get(organizationSelect.value) ?? organizations[organizationSelect.value].actors;
}

function sameRoster(left, right) {
  return left.every((actor, index) => {
    const other = right[index];
    return actor.canReview === other.canReview && actor.skills.length === other.skills.length &&
      actor.skills.every(skill => other.skills.includes(skill));
  });
}

function updateRosterButtons() {
  const edited = !sameRoster(draftActors, activeRoster());
  byId('apply-roster').disabled = !edited;
  byId('restore-roster').disabled = !edited && !customizedTeams.has(organizationSelect.value);
}

function selectedActor() {
  return draftActors.find(actor => actor.id === actorSelect.value);
}

function showActor() {
  const actor = selectedActor();
  const labels = [...skillOptions].sort().map(skill => {
    const box = element('input');
    box.type = 'checkbox';
    box.checked = actor.skills.includes(skill);
    box.addEventListener('change', () => {
      if (box.checked) actor.skills.push(skill);
      else actor.skills = actor.skills.filter(current => current !== skill);
      updateRosterButtons();
    });
    const label = element('label');
    label.append(box, skill);
    return label;
  });
  byId('skills').replaceChildren(...labels);
  byId('can-review').checked = actor.canReview;
}

function resetRosterEditor() {
  const previous = actorSelect.value;
  draftActors = structuredClone(activeRoster());
  actorSelect.replaceChildren(...draftActors.map(actor => new Option(actor.id, actor.id)));
  if (draftActors.some(actor => actor.id === previous)) actorSelect.value = previous;
  showActor();
  updateRosterButtons();
  byId('roster-title').textContent = customizedTeams.has(organizationSelect.value)
    ? 'Team roster · customized' : 'Team roster';
}

function applyRoster() {
  const key = organizationSelect.value;
  if (sameRoster(draftActors, organizations[key].actors)) customizedTeams.delete(key);
  else customizedTeams.set(key, structuredClone(draftActors));
  reset();
  actorSelect.focus();
}

function renderTask(task) {
  const row = element('article', undefined, 'task');
  row.id = 'task-' + task.id;

  const title = element('div', undefined, 'task-title');
  title.append(element('span', task.id, 'task-id'), element('h3', task.title));

  const dependencies = element('div', undefined, 'task-field');
  dependencies.append(element('small', 'Depends on'));
  if (!task.needs.length) dependencies.append('None');
  task.needs.forEach((dependency, index) => {
    if (index) dependencies.append(', ');
    const link = element('a', dependency);
    link.href = '#task-' + encodeURIComponent(dependency);
    dependencies.append(link);
  });

  const assignment = element('div', undefined, 'task-field');
  assignment.append(element('small', 'Skill · ' + task.skill));
  if (task.owner) assignment.append(element('div', 'Worker · ' + task.owner));
  if (task.reviewer) assignment.append(element('div', 'Reviewer · ' + task.reviewer));
  if (!task.owner && !task.reviewer) {
    assignment.append(element('div', task.attempts ? 'No active assignment' : 'Unassigned'));
  }
  const phase = element('span', phases[task.phase] ?? task.phase, 'phase');
  phase.dataset.phase = task.phase;
  row.append(title, dependencies, assignment, phase);
  return row;
}

function renderEvent(event) {
  const line = element('li', undefined, 'event');
  const actor = element('div');
  actor.append(element('strong', event.actor), element('small', event.kind.replaceAll('_', ' ')));
  const detail = element('div', event.detail, 'event-detail');
  if (event.task) detail.append(element('small', event.task));
  line.append(element('span', 'Tick ' + event.tick, 'log-tick'), actor, detail);
  return line;
}

let simulation;
let shownEvents = 0;

function render() {
  const { tick, status, reason, tasks, events, request } = simulation.state;
  const canAdvance = status === 'running';
  byId('tick').textContent = 'Tick ' + tick;
  byId('status').textContent = statuses[status] ?? status;
  byId('reason').textContent = reason;
  byId('step').disabled = !canAdvance;
  byId('run').disabled = !canAdvance;
  byId('approval').hidden = !request;
  byId('question').textContent = request?.question ?? '';

  const completed = tasks.filter(task => task.phase === 'done').length;
  byId('task-count').textContent = completed + ' of ' + tasks.length + ' done';
  byId('empty-tasks').hidden = tasks.length > 0;
  byId('task-list').replaceChildren(...tasks.map(renderTask));
  for (const key of Object.keys(metrics)) {
    byId('metric-' + key).textContent = simulation.state.metrics[key];
  }

  byId('event-count').textContent = events.length + (events.length === 1 ? ' event' : ' events');
  byId('empty-log').hidden = events.length > 0;
  const logWindow = byId('log-window');
  logWindow.hidden = !events.length;
  const wasAtEnd = logWindow.scrollHeight - logWindow.clientHeight - logWindow.scrollTop < 4;
  for (const event of events.slice(shownEvents)) byId('log').append(renderEvent(event));
  if (wasAtEnd) logWindow.scrollTop = logWindow.scrollHeight;
  shownEvents = events.length;
}

function reset() {
  const scenario = scenarios[scenarioSelect.value];
  const organization = organizations[organizationSelect.value];
  simulation = new Simulation(scenario, { ...organization, actors: activeRoster() });
  byId('scenario-description').textContent = scenario.description;
  byId('organization-description').textContent = customizedTeams.has(organizationSelect.value)
    ? 'This run uses the skills and review permissions you set for this team.' : organization.description;
  resetRosterEditor();
  shownEvents = 0;
  byId('log').replaceChildren();
  render();
}

function advance(operation) {
  const hadRequest = Boolean(simulation.state.request);
  operation();
  render();
  if (simulation.state.request && !hadRequest) byId('approval-heading').focus();
  else if (simulation.state.status !== 'running') byId('reset').focus();
  else if (hadRequest) byId('run').focus();
}

addOptions(scenarioSelect, scenarios);
addOptions(organizationSelect, organizations);
scenarioSelect.value = 'combined';

for (const [key, label] of Object.entries(metrics)) {
  const counter = element('div');
  const value = element('dd');
  value.id = 'metric-' + key;
  counter.append(element('dt', label), value);
  byId('metrics').append(counter);
}
scenarioSelect.addEventListener('change', reset);
organizationSelect.addEventListener('change', reset);
actorSelect.addEventListener('change', showActor);
byId('can-review').addEventListener('change', event => {
  selectedActor().canReview = event.target.checked;
  updateRosterButtons();
});
byId('apply-roster').addEventListener('click', applyRoster);
byId('restore-roster').addEventListener('click', () => {
  customizedTeams.delete(organizationSelect.value);
  reset();
  actorSelect.focus();
});
byId('reset').addEventListener('click', reset);
byId('step').addEventListener('click', () => advance(() => simulation.step()));
byId('run').addEventListener('click', () => advance(() => simulation.run()));
byId('approve').addEventListener('click', () => advance(() => simulation.decide(true)));
byId('decline').addEventListener('click', () => advance(() => simulation.decide(false)));

reset();
