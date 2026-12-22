//! Ready-made teammates: a researcher, a reviewer and a project manager.
//!
//! A teammate is an ordinary agent account that starts with a name, a
//! handle, a line saying what it does and its job, so the first agent
//! someone adds is useful in its first conversation. What runs it (a
//! program on someone's computer, a hosted agent, the workspace's own
//! model) is chosen the way it is for any agent, and nothing it may do
//! comes from being one of these.
//!
//! They are data, `modules/teammates/<id>.json`. The job goes in the
//! account's instructions (`agent_settings_set`), which it reads whenever
//! it is asked something, and its people can rewrite there.

use std::sync::OnceLock;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted},
    replies::agents::MAX_INSTRUCTIONS,
};

/// One ready-made teammate, as its file says it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Teammate {
    /// Pass it as `teammate` when making the agent.
    pub id: String,
    /// The name it starts with.
    pub name: String,
    /// The handle it starts with.
    pub handle: String,
    /// What it does, in a line. Shown on its profile.
    pub title: String,
    /// What it does for you, in a sentence or two.
    pub summary: String,
    /// Whether it is the one to offer when a project is being planned.
    #[serde(default)]
    pub plans_projects: bool,
    /// Things to say to it first.
    pub starters: Vec<String>,
    /// Its job, which it reads whenever it is asked something.
    pub instructions: String,
}

/// Every ready-made teammate, in the order people see them.
pub fn all() -> &'static [Teammate] {
    static ALL: OnceLock<Vec<Teammate>> = OnceLock::new();
    ALL.get_or_init(|| {
        [
            include_str!("../../../../modules/teammates/project_manager.json"),
            include_str!("../../../../modules/teammates/researcher.json"),
            include_str!("../../../../modules/teammates/reviewer.json"),
        ]
        .into_iter()
        // A test reads each file; one that doesn't read isn't offered.
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect()
    })
}

/// The teammate with this id.
pub fn find(id: &str) -> Option<&'static Teammate> {
    all().iter().find(|teammate| teammate.id == id)
}

/// What an agent starts with, worked out from what its maker passed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub title: Option<String>,
    pub instructions: Option<String>,
}

/// The start a `teammate` and `instructions` ask for. Instructions given in
/// words win over the teammate's own.
pub fn start(teammate: Option<&str>, instructions: Option<&str>) -> Result<Start, OpError> {
    let teammate = match teammate {
        None => None,
        Some(id) => Some(find(id).ok_or_else(|| {
            let known = all()
                .iter()
                .map(|teammate| teammate.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            OpError::Invalid {
                field: "teammate".into(),
                message: format!("Use one of {known}.").into(),
            }
        })?),
    };
    let instructions = instructions.map(str::trim).filter(|text| !text.is_empty());
    if instructions.is_some_and(|text| text.chars().count() > MAX_INSTRUCTIONS) {
        return Err(OpError::Invalid {
            field: "instructions".into(),
            message: format!("Keep instructions to {MAX_INSTRUCTIONS} characters.").into(),
        });
    }
    Ok(Start {
        title: teammate.map(|teammate| teammate.title.clone()),
        instructions: instructions
            .map(str::to_owned)
            .or_else(|| teammate.map(|teammate| teammate.instructions.clone())),
    })
}

/// Give an account made in this transaction its start.
pub async fn give(
    transaction: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    start: &Start,
) -> Result<(), AppError> {
    if let Some(instructions) = &start.instructions {
        sqlx::query("UPDATE actors SET wake_guidance = $2 WHERE id = $1")
            .bind(account_id)
            .bind(instructions)
            .execute(&mut **transaction)
            .await?;
    }
    if let Some(title) = &start.title {
        sqlx::query(
            "INSERT INTO account_profiles (account_id, title) VALUES ($1, $2) \
             ON CONFLICT (account_id) DO UPDATE SET title = $2, updated_at = now()",
        )
        .bind(account_id)
        .bind(title)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

/// The ready-made teammates someone can add.
pub struct TeammateList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeammateListInput {}

impl Targeted for TeammateListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeammateListOutput {
    pub teammates: Vec<Teammate>,
}

impl Operation for TeammateList {
    const NAME: &'static str = "teammate_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List ready-made teammates";
    const DESCRIPTION: &'static str = "List the ready-made teammates you can add: what each does, \
        the name and handle it starts with, its instructions and things to say to it first. Add \
        one with agent_create and its id as teammate. Each handle here is free in this workspace.";

    type Input = TeammateListInput;
    type Output = TeammateListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        _input: TeammateListInput,
    ) -> Result<TeammateListOutput, OpError> {
        let workspace_id = call.ctx.workspace_id;
        let tx = call.tx().await?;
        let mut teammates = all().to_vec();
        for teammate in &mut teammates {
            teammate.handle =
                crate::hosts::builtin::assistant::free_handle(tx, workspace_id, &teammate.handle)
                    .await?;
        }
        Ok(TeammateListOutput { teammates })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_teammate_reads_and_fits_what_an_account_keeps() {
        assert_eq!(all().len(), 3, "a teammate's file doesn't read");
        for teammate in all() {
            assert!(
                crate::workspace::normalize_handle(&teammate.handle)
                    .is_ok_and(|handle| handle == teammate.handle),
                "{}",
                teammate.id
            );
            assert!(
                teammate.instructions.chars().count() <= MAX_INSTRUCTIONS,
                "{}'s instructions are too long",
                teammate.id
            );
            assert!(teammate.title.chars().count() <= crate::profiles::MAX_TITLE);
            assert!(!teammate.starters.is_empty());
        }
        // Exactly one is offered for planning a new project.
        assert_eq!(all().iter().filter(|one| one.plans_projects).count(), 1);
    }

    #[test]
    fn words_given_win_over_the_teammates_own() {
        let own = start(Some("reviewer"), None).expect("a start");
        assert_eq!(
            own.instructions.as_deref(),
            find("reviewer").map(|one| one.instructions.as_str())
        );
        let given = start(Some("reviewer"), Some(" Only look at copy. ")).expect("a start");
        assert_eq!(given.instructions.as_deref(), Some("Only look at copy."));
        assert_eq!(given.title, own.title);
        assert_eq!(start(None, Some("  ")).expect("a start"), Start::default());
        assert!(start(Some("nobody"), None).is_err());
        assert!(start(None, Some(&"a".repeat(MAX_INSTRUCTIONS + 1))).is_err());
    }
}
