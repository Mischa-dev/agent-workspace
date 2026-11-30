// A structured brief selects the deliverable and its delivery surfaces. Sharing
// the contract lets the team implement several surfaces in parallel.
const surfaces = {
  api: { skill: 'backend', title: subject => `Implement the ${subject} endpoint` },
  web: { skill: 'frontend', title: subject => `Build the ${subject} screen` },
  cli: { skill: 'backend', title: subject => `Implement the ${subject} command` },
  desktop: { skill: 'desktop', title: subject => `Add ${subject} to the desktop client` },
};

export function plan(brief) {
  if (typeof brief?.deliverable !== 'string' || !brief.deliverable.trim()) {
    throw new Error('The project brief needs a deliverable name.');
  }
  if (!Array.isArray(brief.surfaces) || brief.surfaces.length === 0) {
    throw new Error('The project brief needs at least one delivery surface.');
  }

  const subject = brief.deliverable.trim();
  const tasks = [{ id: 'contract', title: `Define the ${subject} contract`, skill: 'design', needs: [] }];
  const implementations = [];
  for (const surface of brief.surfaces) {
    if (typeof surface !== 'string' || !Object.hasOwn(surfaces, surface)) {
      throw new Error(`Unknown delivery surface: ${surface}`);
    }
    if (implementations.includes(surface)) {
      throw new Error(`Duplicate delivery surface: ${surface}`);
    }
    const { skill, title } = surfaces[surface];
    implementations.push(surface);
    tasks.push({ id: surface, title: title(subject), skill, needs: ['contract'] });
  }
  tasks.push(
    { id: 'verify', title: `Verify the ${subject} contract end to end`, skill: 'test', needs: implementations },
    { id: 'release', title: `Package ${subject} for release`, skill: 'release', needs: ['verify'], gate: true },
  );
  return tasks;
}

// Both teams have four contributors. The specialist team routes reviews
// through two people; the generalist team allows each peer to review.
export const organizations = {
  specialists: {
    name: 'Specialist team',
    description: 'Four specialists share two reviewers. The release engineer can also take over backend work.',
    actors: [
      { id: 'service-engineer', skills: ['design', 'backend'], canReview: false },
      { id: 'interface-engineer', skills: ['frontend'], canReview: false },
      { id: 'test-engineer', skills: ['test'], canReview: true },
      { id: 'release-engineer', skills: ['release', 'backend'], canReview: true },
    ],
  },
  generalists: {
    name: 'Generalist team',
    description: 'Four peers can take any standard assignment and review one another’s work.',
    actors: ['alder', 'birch', 'cedar', 'elm'].map(id => ({
      id,
      skills: ['design', 'backend', 'frontend', 'test', 'release'],
      canReview: true,
    })),
  },
};

function taskExport(name, description, faults = {}, deliverySurfaces = ['api', 'web']) {
  return { name, description, brief: { deliverable: 'task export', surfaces: deliverySurfaces }, faults };
}

function discoverLegacyFormat() {
  return {
    task: 'web',
    prerequisite: {
      id: 'format-fixture',
      title: 'Capture a legacy timestamp fixture',
      skill: 'test',
      needs: ['contract'],
    },
  };
}

export const scenarios = {
  baseline: taskExport('Task export', 'Deliver a task export through an API and a web screen.'),
  discovery: taskExport(
    'Unexpected dependency',
    'While building the export screen, its owner discovers a legacy timestamp format that needs a test fixture.',
    { discover: discoverLegacyFormat() },
  ),
  turnover: taskExport(
    'Worker disappears',
    'The owner of the export endpoint goes offline during its first assignment.',
    { crash: { task: 'api' } },
  ),
  review: taskExport(
    'Review requests changes',
    'The first end-to-end verification is sent back by a peer for another pass.',
    { reject: { task: 'verify' } },
  ),
  combined: taskExport(
    'Interrupted delivery',
    'The endpoint owner disappears, the screen needs a legacy fixture, and a reviewer requests changes.',
    { crash: { task: 'api' }, discover: discoverLegacyFormat(), reject: { task: 'verify' } },
  ),
  deadlock: taskExport(
    'Unstaffed desktop client',
    'Deliver the export through a desktop client as well. Neither roster has desktop experience.',
    {},
    ['api', 'web', 'desktop'],
  ),
};
