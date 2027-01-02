//! Which modules are on.
//!
//! A workspace switches each module with a `module_installs` row (M1.2;
//! no row, it's on). A module is on when its switch is and every module it
//! needs is on too, so turning Projects off turns Channels, Tasks and the
//! rest off with it. A space can narrow that with rows of its own (only
//! ever off), and roles narrow it further for the people who hold them.
//! Off means hidden, never deleted: nothing is removed, and turning a
//! module back on brings everything back.

use std::collections::BTreeMap;

use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::{
    manifest::{self, Manifest},
    registry::Registry,
};
use crate::{error::AppError, spaces::SpaceKind};

/// Where a module switch is kept: the workspace's own, or a narrowing in
/// one of its spaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwitchScope {
    Workspace,
    Space(Uuid),
}

impl SwitchScope {
    fn space_id(self) -> Option<Uuid> {
        match self {
            Self::Workspace => None,
            Self::Space(space) => Some(space),
        }
    }
}

/// A fixed number of 64-bit words, one bit per index.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Bits<const WORDS: usize>([u64; WORDS]);

impl<const WORDS: usize> Bits<WORDS> {
    pub const EMPTY: Self = Self([0; WORDS]);

    /// The first `count` indexes.
    pub fn filled(count: usize) -> Self {
        let mut bits = Self::EMPTY;
        for index in 0..count.min(WORDS * 64) {
            bits = bits.with(index);
        }
        bits
    }

    pub fn has(self, index: usize) -> bool {
        index < WORDS * 64 && self.0[index / 64] & (1 << (index % 64)) != 0
    }

    pub fn with(mut self, index: usize) -> Self {
        if index < WORDS * 64 {
            self.0[index / 64] |= 1 << (index % 64);
        }
        self
    }

    pub fn without(mut self, index: usize) -> Self {
        if index < WORDS * 64 {
            self.0[index / 64] &= !(1 << (index % 64));
        }
        self
    }

    pub fn union(mut self, other: Self) -> Self {
        for (word, other) in self.0.iter_mut().zip(other.0) {
            *word |= other;
        }
        self
    }

    pub fn intersect(mut self, other: Self) -> Self {
        for (word, other) in self.0.iter_mut().zip(other.0) {
            *word &= other;
        }
        self
    }
}

/// A set of core modules, one bit each over the registry's order (as many
/// words as `build.rs` counts modules for, so there's no cap).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModuleSet(Bits<{ super::core::CORE_WORDS }>);

impl Default for ModuleSet {
    fn default() -> Self {
        Self::all()
    }
}

impl ModuleSet {
    const NONE: Self = Self(Bits::EMPTY);

    pub fn all() -> Self {
        Self(Bits::filled(manifest::core().len()))
    }

    /// Only the modules that can't be switched off.
    pub fn always_on() -> Self {
        let mut set = Self::NONE;
        for (index, module) in manifest::core().iter().enumerate() {
            if !module.switchable {
                set.0 = set.0.with(index);
            }
        }
        set
    }

    /// Whether a module is in the set. A module this server doesn't know
    /// counts as on: switches fail open, so they never hide more than meant.
    pub fn contains(self, module: &str) -> bool {
        manifest::index_of(module).is_none_or(|index| self.0.has(index))
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0.union(other.0))
    }

    pub fn intersect(self, other: Self) -> Self {
        Self(self.0.intersect(other.0))
    }

    fn without(self, index: usize) -> Self {
        Self(self.0.without(index))
    }

    /// The modules that are on, in manifest order.
    pub fn on(self) -> impl Iterator<Item = &'static Manifest> {
        manifest::core()
            .iter()
            .enumerate()
            .filter(move |(index, _)| self.0.has(*index))
            .map(|(_, module)| module)
    }

    /// The modules that are off, in manifest order.
    pub fn off(self) -> impl Iterator<Item = &'static Manifest> {
        manifest::core()
            .iter()
            .enumerate()
            .filter(move |(index, _)| !self.0.has(*index))
            .map(|(_, module)| module)
    }

    pub fn is_all(self) -> bool {
        self == Self::all()
    }

    /// The set a workspace's switches give: every module whose switch isn't
    /// off and whose needs are all on. Modules that can't be switched off
    /// are always on.
    pub fn from_switches(switched_off: impl Fn(&str) -> bool) -> Self {
        let mut set = Self::all();
        for (index, module) in manifest::core().iter().enumerate() {
            if module.switchable && switched_off(&module.id) {
                set = set.without(index);
            }
        }
        set.closed()
    }

    /// Turns off every module that needs one that's off, until nothing
    /// changes.
    pub fn closed(mut self) -> Self {
        loop {
            let before = self;
            for (index, module) in manifest::core().iter().enumerate() {
                if module.switchable && module.needs.iter().any(|need| !self.contains(need)) {
                    self = self.without(index);
                }
            }
            if self == before {
                return self.union(Self::always_on());
            }
        }
    }

    /// Whether an agent tool may be listed and called.
    pub fn allows_tool(self, tool: &str) -> bool {
        // AWD-75: a tool another module also serves (threads work in DMs and
        // groups too) is on wherever either module is, as the call is.
        manifest::of_tool(tool).is_none_or(|module| self.contains(&module.id))
            || Registry::global()
                .also_serving(tool)
                .any(|module| self.contains(module))
    }

    pub fn allows_part(self, part: &str) -> bool {
        manifest::of_part(part).is_none_or(|module| self.contains(&module.id))
    }

    /// Whether a setting shows: one that belongs to a module that's off
    /// doesn't (a Friends workspace names no run settings).
    pub fn allows_setting(self, key: &str) -> bool {
        manifest::of_setting(key).is_none_or(|module| self.contains(&module.id))
    }

    pub fn allows_setup_step(self, step: &str) -> bool {
        manifest::of_setup_step(step).is_none_or(|module| self.contains(&module.id))
    }

    pub fn allows_notification(self, kind: &str) -> bool {
        manifest::of_notification(kind).is_none_or(|module| self.contains(&module.id))
    }

    /// Whether conversations of a project of this kind show: the module
    /// that governs conversations there (`ModuleFilter::Conversations`) is
    /// on. DMs and groups (in the hidden direct project) follow one module,
    /// a project's channels and threads the other.
    pub fn allows_conversations_in(self, project_kind: &str) -> bool {
        Registry::global()
            .conversation_module(project_kind == "direct")
            .is_none_or(|module| self.contains(module))
    }

    /// The modules on in a space of this kind (AWD-96, K4.10). A project
    /// needs Projects on for anything in it, Pages included, which doesn't
    /// need Projects itself; a kind with a starting shape
    /// (`SpaceKind::starting_modules`) holds only those modules.
    pub fn in_project(self, kind: SpaceKind) -> Self {
        if kind == SpaceKind::Project && !self.contains("projects") {
            return Self::always_on();
        }
        match kind.starting_modules() {
            Some(modules) => {
                let shape = modules
                    .iter()
                    .filter_map(|module| manifest::index_of(module))
                    .fold(Self::NONE, |set, index| {
                        set.union(Self(Bits::EMPTY.with(index)))
                    });
                self.intersect(shape.union(Self::always_on()))
            }
            None => self,
        }
    }

    /// The modules on in a stored space kind: `in_project` for a space,
    /// the set as it is for the hidden project direct messages live in,
    /// which is no space.
    pub fn in_stored(self, kind: &str) -> Self {
        SpaceKind::from_stored(kind).map_or(self, |kind| self.in_project(kind))
    }

    /// Why a module is off in this set, in words, or none when it's on.
    pub fn why_off(self, module: &Manifest, switched_off: bool) -> Option<String> {
        if self.contains(&module.id) {
            return None;
        }
        if switched_off {
            return Some(format!("{} is turned off in this workspace.", module.name));
        }
        if let Some(need) = module
            .needs
            .iter()
            .filter_map(|need| manifest::get(need))
            .find(|need| !self.contains(&need.id))
        {
            return Some(format!(
                "{} needs {}, which is off in this workspace.",
                module.name, need.name
            ));
        }
        Some(format!("{} is off for your role.", module.name))
    }
}

/// A workspace's stored switches: module id to on or off, with each
/// setting's version.
#[derive(Clone, Debug, Default)]
pub struct Switches {
    pub values: BTreeMap<String, (bool, i64)>,
}

impl Switches {
    pub fn is_off(&self, module: &str) -> bool {
        self.values.get(module).is_some_and(|(on, _)| !on)
    }

    pub fn version(&self, module: &str) -> i64 {
        self.values.get(module).map_or(0, |(_, version)| *version)
    }

    pub fn set(&self) -> ModuleSet {
        ModuleSet::from_switches(|module| self.is_off(module))
    }
}

#[derive(FromRow)]
struct SwitchRow {
    workspace_id: Uuid,
    module_key: String,
    state: String,
    version: i64,
}

/// The switches stored for some workspaces (their own, not their spaces').
async fn switches_of(
    connection: &mut PgConnection,
    organization_ids: &[Uuid],
) -> Result<BTreeMap<Uuid, Switches>, AppError> {
    let rows = sqlx::query_as::<_, SwitchRow>(
        r#"
        SELECT workspace_id, module_key, state, version
        FROM module_installs
        WHERE workspace_id = ANY($1) AND space_id IS NULL
        "#,
    )
    .bind(organization_ids)
    .fetch_all(&mut *connection)
    .await?;
    Ok(collect_switches(organization_ids, rows))
}

fn collect_switches(organization_ids: &[Uuid], rows: Vec<SwitchRow>) -> BTreeMap<Uuid, Switches> {
    let mut found: BTreeMap<Uuid, Switches> = organization_ids
        .iter()
        .map(|id| (*id, Switches::default()))
        .collect();
    for row in rows {
        found
            .entry(row.workspace_id)
            .or_default()
            .values
            .insert(row.module_key, (row.state == "on", row.version));
    }
    found
}

/// The switches a space keeps of its own: only narrowings (off) count.
pub async fn space_switches(
    connection: &mut PgConnection,
    organization_id: Uuid,
    space_id: Uuid,
) -> Result<Switches, AppError> {
    let rows = sqlx::query_as::<_, SwitchRow>(
        r#"
        SELECT workspace_id, module_key, state, version
        FROM module_installs
        WHERE workspace_id = $1 AND space_id = $2
        "#,
    )
    .bind(organization_id)
    .bind(space_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(collect_switches(&[organization_id], rows)
        .remove(&organization_id)
        .unwrap_or_default())
}

/// Modules every workspace starts without: each came with a migration that
/// turned it off in the workspaces there were. A module with no switch counts
/// as on, so a workspace from before the module that arrives later, in an
/// archive, is turned off for it the same way ([`start_off`]).
const START_OFF: [&str; 3] = ["agent_home", "knowledge", "opportunities"];

/// Turns off each of [`START_OFF`] that the server `workspace` comes from
/// didn't have (`had`), unless it has a switch for it. One that server had
/// stays as it was there, on without a switch included.
pub async fn start_off(
    connection: &mut PgConnection,
    workspace: Uuid,
    had: impl Fn(&str) -> bool,
) -> Result<(), AppError> {
    let new = START_OFF
        .into_iter()
        .filter(|module| !had(module))
        .collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO module_installs (id, workspace_id, module_key, state) \
         SELECT gen_random_uuid(), $1, module, 'off' FROM unnest($2::text[]) module \
         ON CONFLICT (workspace_id, module_key) WHERE space_id IS NULL DO NOTHING",
    )
    .bind(workspace)
    .bind(new)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Write one switch: on or off, in the workspace or a space. Returns
/// whether it changed. The caller checks who may and audits.
pub async fn write_switch(
    connection: &mut PgConnection,
    organization_id: Uuid,
    scope: SwitchScope,
    module: &str,
    on: bool,
    actor_id: Uuid,
) -> Result<bool, AppError> {
    let conflict = match scope {
        SwitchScope::Workspace => "(workspace_id, module_key) WHERE space_id IS NULL",
        SwitchScope::Space(_) => "(workspace_id, space_id, module_key) WHERE space_id IS NOT NULL",
    };
    let changed = sqlx::query_scalar::<_, Uuid>(&format!(
        r#"
        INSERT INTO module_installs (
            id, workspace_id, space_id, module_key, state, changed_by_actor_id
        ) VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT {conflict} DO UPDATE
        SET state = EXCLUDED.state,
            version = module_installs.version + 1,
            changed_by_actor_id = EXCLUDED.changed_by_actor_id,
            changed_at = now()
        WHERE module_installs.state <> EXCLUDED.state
        RETURNING id
        "#
    ))
    .bind(Uuid::now_v7())
    .bind(organization_id)
    .bind(scope.space_id())
    .bind(module)
    .bind(if on { "on" } else { "off" })
    .bind(actor_id)
    .fetch_optional(&mut *connection)
    .await?;
    if changed.is_some() {
        // Every instance forgets once this commits (K5.5).
        super::gate::forget_everywhere(connection, organization_id).await?;
    }
    Ok(changed.is_some())
}

/// A workspace's switches.
pub async fn switches(
    connection: &mut PgConnection,
    organization_id: Uuid,
) -> Result<Switches, AppError> {
    Ok(switches_of(connection, &[organization_id])
        .await?
        .remove(&organization_id)
        .unwrap_or_default())
}

/// The modules on in a workspace.
pub async fn workspace(
    connection: &mut PgConnection,
    organization_id: Uuid,
) -> Result<ModuleSet, AppError> {
    Ok(switches(connection, organization_id).await?.set())
}

/// The modules on in one space: the workspace's switches narrowed by the
/// space's own (a space can only turn modules off). What follows a space's
/// events (webhooks, automations) reads this, not the workspace alone
/// (AWD-186).
pub async fn in_space(
    connection: &mut PgConnection,
    organization_id: Uuid,
    space_id: Uuid,
) -> Result<ModuleSet, AppError> {
    let workspace = workspace(connection, organization_id).await?;
    let space = space_switches(connection, organization_id, space_id).await?;
    Ok(workspace.intersect(space.set()))
}

/// The modules off for the holders of the role a membership holds, from
/// `workspace_roles.modules_off` (AWD-75 on AWD-74's roles). `{org}` and
/// `{membership}` are SQL aliases, as in `roles::held_role_join`.
const HELD_MODULES_OFF: &str = "COALESCE((SELECT held.modules_off FROM workspace_roles held \
     WHERE held.organization_id = {org} AND (held.id = {membership}.role_id \
     OR ({membership}.role_id IS NULL AND held.key = {membership}.role))), '{}')";

/// The modules a space's own rows turn off there; `{space}` is the SQL
/// alias of its `projects` row.
fn space_modules_off(space: &str) -> String {
    format!(
        "ARRAY(SELECT space_switch.module_key FROM module_installs space_switch \
         WHERE space_switch.workspace_id = {space}.organization_id \
           AND space_switch.space_id = {space}.id AND space_switch.state = 'off')"
    )
}

fn held_modules_off(organization: &str, membership: &str) -> String {
    HELD_MODULES_OFF
        .replace("{org}", organization)
        .replace("{membership}", membership)
}

/// A workspace's switches narrowed by a role's modules off: on when the
/// switch and the role both leave it on, and everything it needs is on.
pub fn narrowed(switches: &Switches, role_off: &[String]) -> ModuleSet {
    ModuleSet::from_switches(|module| {
        switches.is_off(module) || role_off.iter().any(|off| off == module)
    })
}

/// The modules someone's workspace role turns off, if they're a member.
async fn workspace_role_off(
    connection: &mut PgConnection,
    organization_id: Uuid,
    actor_id: Uuid,
) -> Result<Vec<String>, AppError> {
    Ok(sqlx::query_scalar::<_, Vec<String>>(&format!(
        r#"
        SELECT {off} FROM organization_memberships membership
        WHERE membership.organization_id = $1 AND membership.actor_id = $2 AND membership.enabled
        "#,
        off = held_modules_off("membership.organization_id", "membership"),
    ))
    .bind(organization_id)
    .bind(actor_id)
    .fetch_optional(&mut *connection)
    .await?
    .unwrap_or_default())
}

/// The modules on for someone in a workspace: the workspace's, narrowed by
/// their role there.
pub async fn for_member(
    connection: &mut PgConnection,
    organization_id: Uuid,
    actor_id: Uuid,
) -> Result<ModuleSet, AppError> {
    let switches = switches(connection, organization_id).await?;
    let role_off = workspace_role_off(connection, organization_id, actor_id).await?;
    Ok(narrowed(&switches, &role_off))
}

#[derive(FromRow)]
struct ProjectRow {
    id: Uuid,
    organization_id: Uuid,
    kind: String,
    /// The modules off here for the holder: the space's own narrowing,
    /// and what their role turns off (the project role when they're in the
    /// project, the one that counts there, else the workspace role; the
    /// hidden project DMs live in follows the workspace role).
    role_off: Vec<String>,
}

/// Projects with their workspace, kind and the role narrowing for `actor_id`.
async fn project_rows(
    connection: &mut PgConnection,
    actor_id: Uuid,
    projects: &[Uuid],
) -> Result<Vec<ProjectRow>, AppError> {
    Ok(sqlx::query_as::<_, ProjectRow>(&format!(
        r#"
        SELECT project.id, project.organization_id, project.kind,
               COALESCE(
                   -- The hidden project DMs live in follows the workspace role.
                   (SELECT {project_off} FROM project_memberships membership
                    WHERE membership.project_id = project.id AND membership.actor_id = $2
                      AND membership.enabled AND project.kind <> 'workspace'),
                   (SELECT {workspace_off} FROM organization_memberships membership
                    WHERE membership.organization_id = project.organization_id
                      AND membership.actor_id = $2 AND membership.enabled),
                   '{{}}'
               ) || {space_off} AS role_off
        FROM projects project
        WHERE project.id = ANY($1)
        "#,
        project_off = held_modules_off("project.organization_id", "membership"),
        workspace_off = held_modules_off("membership.organization_id", "membership"),
        space_off = space_modules_off("project"),
    ))
    .bind(projects)
    .bind(actor_id)
    .fetch_all(&mut *connection)
    .await?)
}

/// The modules on for someone in a project (their project role narrows the
/// workspace's switches); none when there's no such project.
pub async fn for_project(
    connection: &mut PgConnection,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<Option<ModuleSet>, AppError> {
    let Some(row) = project_rows(connection, actor_id, &[project_id])
        .await?
        .pop()
    else {
        return Ok(None);
    };
    let switches = switches(connection, row.organization_id).await?;
    Ok(Some(
        narrowed(&switches, &row.role_off).in_stored(&row.kind),
    ))
}

/// The modules on for someone in each workspace they're an active member
/// of, narrowed by their workspace role.
pub async fn by_workspace(
    connection: &mut PgConnection,
    actor_id: Uuid,
) -> Result<BTreeMap<Uuid, ModuleSet>, AppError> {
    let memberships = sqlx::query_as::<_, (Uuid, Vec<String>)>(&format!(
        r#"
        SELECT membership.organization_id, {off}
        FROM organization_memberships membership
        WHERE membership.actor_id = $1 AND membership.enabled
        "#,
        off = held_modules_off("membership.organization_id", "membership"),
    ))
    .bind(actor_id)
    .fetch_all(&mut *connection)
    .await?;
    let organizations = memberships.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let switches = switches_of(connection, &organizations).await?;
    Ok(memberships
        .into_iter()
        .map(|(organization_id, role_off)| {
            let found = switches.get(&organization_id).cloned().unwrap_or_default();
            (organization_id, narrowed(&found, &role_off))
        })
        .collect())
}

/// Modules on for someone in at least one of their workspaces or projects:
/// what an agent's tool list follows. A project role can leave on there what
/// the workspace role turns off.
pub async fn anywhere(
    connection: &mut PgConnection,
    actor_id: Uuid,
) -> Result<ModuleSet, AppError> {
    let sets = by_workspace(connection, actor_id).await?;
    if sets.is_empty() {
        return Ok(ModuleSet::all());
    }
    let projects = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT membership.project_id FROM project_memberships membership
        JOIN projects project ON project.id = membership.project_id
        WHERE membership.actor_id = $1 AND membership.enabled AND project.archived_at IS NULL
          AND project.kind <> 'workspace'
        "#,
    )
    .bind(actor_id)
    .fetch_all(&mut *connection)
    .await?;
    let in_projects = ProjectModules::load(connection, actor_id, &projects).await?;
    Ok(sets
        .into_values()
        .chain(in_projects.projects.iter().map(|(_, set, _)| *set))
        .fold(ModuleSet::always_on(), ModuleSet::union))
}

/// The modules on for someone in each of some projects (each project's
/// switches narrowed by their role there), with each project's kind
/// (`direct` for the hidden project DMs live in, `standard` otherwise).
#[derive(Clone, Debug, Default)]
pub struct ProjectModules {
    projects: Vec<(Uuid, ModuleSet, bool)>,
    /// The workspace's own spaces among them, with what the workspace has
    /// on for the account before the space's shape narrows it: a notice
    /// about something elsewhere (an automation in a project its maker has
    /// left) is filed there, and follows the module it is about.
    homes: Vec<(Uuid, ModuleSet)>,
}

impl ProjectModules {
    pub async fn load(
        connection: &mut PgConnection,
        actor_id: Uuid,
        projects: &[Uuid],
    ) -> Result<Self, AppError> {
        if projects.is_empty() {
            return Ok(Self::default());
        }
        let rows = project_rows(connection, actor_id, projects).await?;
        let mut organizations = rows
            .iter()
            .map(|row| row.organization_id)
            .collect::<Vec<_>>();
        organizations.sort();
        organizations.dedup();
        let switches = switches_of(connection, &organizations).await?;
        let homes = rows
            .iter()
            .filter(|row| SpaceKind::from_stored(&row.kind) == Some(SpaceKind::Workspace))
            .map(|row| {
                let found = switches
                    .get(&row.organization_id)
                    .cloned()
                    .unwrap_or_default();
                (row.id, narrowed(&found, &row.role_off))
            })
            .collect::<Vec<_>>();
        let mut found_projects = rows
            .iter()
            .map(|row| {
                let found = switches
                    .get(&row.organization_id)
                    .cloned()
                    .unwrap_or_default();
                (
                    row.id,
                    narrowed(&found, &row.role_off).in_stored(&row.kind),
                    false,
                )
            })
            .collect::<Vec<_>>();
        // DMs and groups live in no space (K4.17): there, what any of the
        // account's workspaces has on for them.
        if projects.contains(&crate::spaces::DIRECT) {
            let direct = by_workspace(connection, actor_id)
                .await?
                .into_values()
                .fold(ModuleSet::always_on(), ModuleSet::union);
            found_projects.push((crate::spaces::DIRECT, direct, true));
        }
        Ok(Self {
            projects: found_projects,
            homes,
        })
    }

    /// Whether every module is on in all of them.
    pub fn all_on(&self) -> bool {
        self.projects.iter().all(|(_, set, _)| set.is_all())
    }

    /// Of `projects`, in their order, the ones where `keep` says yes given
    /// the modules on there and whether it's the direct project.
    pub fn keep(&self, projects: &[Uuid], keep: impl Fn(ModuleSet, bool) -> bool) -> Vec<Uuid> {
        projects
            .iter()
            .copied()
            .filter(|id| {
                self.projects
                    .iter()
                    .find(|(project, _, _)| project == id)
                    .is_none_or(|(_, set, direct)| keep(*set, *direct))
            })
            .collect()
    }

    /// Of `projects`, the ones whose workspace has `module` on. For a
    /// project-level module (tasks, pages, ...) the direct project never
    /// counts; for the one that lives in the direct space only it does.
    pub fn with(&self, projects: &[Uuid], module: &str) -> Vec<Uuid> {
        let in_direct = Registry::global().lives_in_direct_space(module);
        self.keep(projects, |set, direct| {
            set.contains(module) && direct == in_direct
        })
    }

    /// Of `projects`, the ones whose conversations show: the direct project
    /// with Messages on, others with Channels on.
    pub fn with_conversations(&self, projects: &[Uuid]) -> Vec<Uuid> {
        self.keep(projects, |set, direct| {
            set.allows_conversations_in(if direct { "direct" } else { "standard" })
        })
    }

    /// Of `projects`, the ones that show as places of their own.
    pub fn with_places(&self, projects: &[Uuid]) -> Vec<Uuid> {
        self.with(projects, "projects")
    }

    /// The modules on in one of them; all when it isn't one of them.
    pub fn of(&self, project_id: Uuid) -> ModuleSet {
        self.projects
            .iter()
            .find(|(project, _, _)| *project == project_id)
            .map(|(_, set, _)| *set)
            .unwrap_or_default()
    }

    /// Whether a notification of `kind` in a project shows: its module is
    /// on there, and for conversations, the one its project's kind needs.
    pub fn allows_notification(&self, project_id: Uuid, kind: &str) -> bool {
        let Some((_, set, direct)) = self
            .projects
            .iter()
            .find(|(project, _, _)| *project == project_id)
        else {
            return true;
        };
        match manifest::of_notification(kind) {
            Some(module) if Registry::global().governs_conversations(&module.id) => {
                set.allows_conversations_in(if *direct { "direct" } else { "standard" })
            }
            Some(module) => {
                set.contains(&module.id)
                    || self
                        .homes
                        .iter()
                        .find(|(home, _)| *home == project_id)
                        .is_some_and(|(_, unshaped)| unshaped.contains(&module.id))
            }
            None => true,
        }
    }
}

/// The switches a module needs on, by module id: its own and, through its
/// needs, every module below it.
pub fn required_switches(module: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut queue = vec![module.to_owned()];
    while let Some(next) = queue.pop() {
        let Some(manifest) = manifest::get(&next) else {
            continue;
        };
        let key = manifest.id.clone();
        if manifest.switchable && !found.contains(&key) {
            found.push(key);
        }
        queue.extend(manifest.needs.iter().cloned());
    }
    found.sort();
    found
}

fn sql_array(keys: &[String]) -> String {
    if keys.is_empty() {
        return "ARRAY[]::text[]".to_owned();
    }
    let quoted = keys
        .iter()
        // Ids come from the compiled-in manifests: lower-case letters,
        // digits and underscores only (the registry checks module ids).
        .map(|key| format!("'{}'", key.replace('\'', "")))
        .collect::<Vec<_>>()
        .join(", ");
    format!("ARRAY[{quoted}]::text[]")
}

/// A SQL condition, for notification reads, that is true when the
/// notification `n`'s module is on for its recipient: switched on in its
/// project's workspace and not narrowed off in the project itself (and so
/// for every module that one needs), and not turned off by the recipient's
/// role there (their project role, or in the direct space
/// and where they hold none, their workspace role, as `project_rows` reads
/// it). Generated once from the manifests.
pub fn notification_switches_sql() -> &'static str {
    static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SQL.get_or_init(|| {
        let mut cases = String::new();
        for module in manifest::core() {
            for kind in &module.notifications {
                let kind = kind.replace('\'', "");
                let registry = Registry::global();
                let keys = if registry.governs_conversations(&module.id) {
                    let switches = |direct| {
                        registry
                            .conversation_module(direct)
                            .map(required_switches)
                            .unwrap_or_default()
                    };
                    // A DM's notification has no space row, so only a
                    // space's conversations reach here (K4.17). Like pages,
                    // a project's channels need Projects; the workspace
                    // space's don't (K4.25).
                    let mut in_projects = switches(false);
                    in_projects.extend(required_switches("projects"));
                    format!(
                        "CASE WHEN module_project.kind = '{}' THEN {} ELSE {} END",
                        SpaceKind::Project.stored(),
                        sql_array(&in_projects),
                        sql_array(&switches(false)),
                    )
                } else if module.id == "pages" {
                    // AWD-96: a project's pages need Projects; the
                    // workspace space's don't.
                    let mut in_projects = required_switches("pages");
                    in_projects.extend(required_switches("projects"));
                    format!(
                        "CASE WHEN module_project.kind = '{}' THEN {} ELSE {} END",
                        SpaceKind::Project.stored(),
                        sql_array(&in_projects),
                        sql_array(&required_switches("pages")),
                    )
                } else {
                    sql_array(&required_switches(&module.id))
                };
                cases.push_str(&format!(" WHEN '{kind}' THEN {keys}"));
            }
        }
        format!(
            r#"NOT EXISTS (
                SELECT 1
                FROM projects module_project
                JOIN module_installs module_switch
                  ON module_switch.workspace_id = module_project.organization_id
                 AND (module_switch.space_id IS NULL OR module_switch.space_id = module_project.id)
                 AND module_switch.state = 'off'
                WHERE module_project.id = n.project_id
                  AND module_switch.module_key = ANY(CASE n.kind{cases} ELSE ARRAY[]::text[] END)
            )
            AND NOT EXISTS (
                SELECT 1
                FROM projects module_project
                WHERE module_project.id = n.project_id
                  AND COALESCE(
                      (SELECT {project_off} FROM project_memberships membership
                       WHERE membership.project_id = module_project.id
                         AND membership.actor_id = n.recipient_actor_id
                         AND membership.enabled AND module_project.kind <> 'workspace'),
                      (SELECT {workspace_off} FROM organization_memberships membership
                       WHERE membership.organization_id = module_project.organization_id
                         AND membership.actor_id = n.recipient_actor_id AND membership.enabled),
                      '{{}}'
                  ) && (CASE n.kind{cases} ELSE ARRAY[]::text[] END)
            )"#,
            project_off = held_modules_off("module_project.organization_id", "membership"),
            workspace_off = held_modules_off("membership.organization_id", "membership"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::ModuleSet;
    use crate::spaces::SpaceKind;

    #[test]
    fn module_switch_sql_names_every_notification_kind() {
        let sql = super::notification_switches_sql();
        assert!(sql.contains("WHEN 'assigned' THEN ARRAY['projects', 'tasks']::text[]"));
        // A mention in a project's channel needs Projects; in the workspace
        // space's, only chat (K4.25).
        assert!(sql.contains(
            "WHEN 'mention' THEN CASE WHEN module_project.kind = 'standard' THEN ARRAY["
        ));
        // The recipient's role narrows it too: their project role, or their
        // workspace role in the direct space.
        assert!(sql.contains("held.modules_off"));
        // A space's own narrowing counts as the workspace's does.
        assert!(sql.contains("module_switch.space_id = module_project.id"));
        assert!(sql.contains("membership.actor_id = n.recipient_actor_id"));
        assert!(sql.contains("module_project.kind <> 'workspace'"));
        assert_eq!(
            super::required_switches("runs"),
            ["channels", "code", "messages", "projects", "runs", "tasks"]
        );
    }

    #[test]
    fn needs_carry_switches_down() {
        let set = ModuleSet::from_switches(|module| module == "projects");
        for module in [
            "tasks",
            "whiteboards",
            "collections",
            "sheets",
            "runs",
            "code",
            "automations",
        ] {
            assert!(
                !set.contains(module),
                "{module} should be off with projects"
            );
        }
        for module in ["workspace", "messages", "agents", "inbox", "suggestions"] {
            assert!(set.contains(module), "{module} should stay on");
        }
        // K4.25: channels don't need Projects either. A chat-only workspace
        // talks in its own space's channels; a project's go with Projects.
        assert!(set.contains("channels"));
        assert!(set.in_project(SpaceKind::Workspace).contains("channels"));
        assert!(!set.in_project(SpaceKind::Project).contains("channels"));
        // AWD-96: pages don't need Projects. They stay on for the
        // workspace's own pages and go with Projects inside a project.
        assert!(set.contains("pages"));
        assert!(set.in_project(SpaceKind::Workspace).contains("pages"));
        assert!(!set.in_project(SpaceKind::Project).contains("pages"));
        assert!(!set.in_project(SpaceKind::Workspace).contains("tasks"));
        assert_eq!(
            set.in_stored("standard"),
            set.in_project(SpaceKind::Project)
        );
        assert_eq!(set.in_stored("direct"), set);
    }

    /// A module whose migration turns it off in every workspace there is
    /// also starts off in one imported from before it.
    #[test]
    fn every_module_a_migration_turns_off_starts_off_on_import() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let mut turned_off = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(folder).expect("migrations") {
            let sql = std::fs::read_to_string(entry.expect("entry").path()).expect("a migration");
            for install in sql.split("INSERT INTO module_installs").skip(1) {
                let statement = install.split(';').next().unwrap_or_default();
                let quoted = statement.split('\'').skip(1).step_by(2).collect::<Vec<_>>();
                if let [module, "off"] = quoted[..] {
                    turned_off.insert(module.to_owned());
                }
            }
        }
        assert_eq!(
            turned_off.iter().map(String::as_str).collect::<Vec<_>>(),
            super::START_OFF
        );
    }

    #[test]
    fn the_workspace_is_always_on_and_unknown_modules_fail_open() {
        let set = ModuleSet::from_switches(|_| true);
        assert!(set.contains("workspace"));
        assert!(!set.contains("messages"));
        assert!(set.contains("a-module-this-server-has-never-heard-of"));
    }

    #[test]
    fn thread_tools_are_listed_where_dms_are_on() {
        let set = ModuleSet::from_switches(|module| module == "channels");
        assert!(set.allows_tool("thread_start"));
        assert!(set.allows_tool("thread_update"));
        assert!(!set.allows_tool("channel_create"));
        let set = ModuleSet::from_switches(|module| matches!(module, "channels" | "messages"));
        assert!(!set.allows_tool("thread_start"));
        assert!(!set.allows_tool("thread_update"));
    }

    #[test]
    fn tools_and_parts_follow_their_module() {
        let set = ModuleSet::from_switches(|module| module == "tasks");
        assert!(!set.allows_tool("task_create"));
        assert!(!set.allows_tool("run_start"), "runs need tasks");
        assert!(set.allows_tool("message_send"));
        assert!(set.allows_tool("module_list"));
        assert!(!set.allows_part("area.board"));
        assert!(set.allows_part("area.pages"));
        assert!(!set.allows_notification("assigned"));
        assert!(set.allows_notification("mention"));
    }

    #[test]
    fn conversations_follow_messages_and_channels() {
        let no_channels = ModuleSet::from_switches(|module| module == "channels");
        assert!(no_channels.allows_conversations_in("direct"));
        assert!(!no_channels.allows_conversations_in("standard"));
        let no_messages = ModuleSet::from_switches(|module| module == "messages");
        assert!(!no_messages.allows_conversations_in("direct"));
        // Channels need messages, so they go too.
        assert!(!no_messages.allows_conversations_in("standard"));
    }
}
