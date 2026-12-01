//! AWD-76: saving the workspace as a template, or removing a saved one.
//! Only a person who manages the workspace's settings and roles saves one,
//! through an app acting for them; an agent acting as itself never does.
//! Templates are listed and used through the directory like any package
//! (directory_list, package_preview, package_install; AWD-205).

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    McpPrincipal,
    common::{ToolResult, parse_id, project_role},
};
use crate::{
    AppState,
    error::AppError,
    roles::{self, Auditor},
    workspace_templates::{self as templates, SaveOutcome, TemplateView},
};

const HELD_TO_ONE_SPACE: &str = "This connection is held to one space, so it can't use or save workspace templates. Reconnect it for your whole account.";
const MANAGERS_USE_TEMPLATES: &str = "Only people who manage the workspace's settings and roles use or save templates. Suggest one to a workspace owner or admin instead.";

/// The workspace of the project a call names, once the caller is checked
/// to be in that project.
async fn workspace_of(
    state: &AppState,
    principal: &McpPrincipal,
    project: &str,
) -> Result<Option<Uuid>, AppError> {
    if parse_id(project) != Some(principal.project_id) {
        return Ok(None);
    }
    if project_role(state, principal, principal.project_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    Ok(
        sqlx::query_scalar::<_, Uuid>("SELECT organization_id FROM projects WHERE id = $1")
            .bind(principal.project_id)
            .fetch_optional(crate::db::scoped(&state.pool))
            .await?,
    )
}

// ---------------------------------------------------------------------------
// workspace_template_save

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkspaceTemplateSaveArguments {
    /// A project in the workspace: its ID, link or key.
    pub project_id: String,
    /// The new template's name, 1 to 60 characters. Leave it out with
    /// remove.
    #[serde(default)]
    pub name: Option<String>,
    /// What it's for, on one line.
    #[serde(default)]
    pub description: Option<String>,
    /// True to carry the project named by projectId as the template's
    /// starter project, with its channels and collections. Default false.
    #[serde(default)]
    pub include_project: Option<bool>,
    /// A saved template to remove, by ID or name. Built-in templates stay.
    #[serde(default)]
    pub remove: Option<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceTemplateSaveValue {
    /// saved or removed.
    pub done: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateView>,
}

pub(crate) async fn workspace_template_save(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: WorkspaceTemplateSaveArguments,
) -> ToolResult<WorkspaceTemplateSaveValue> {
    if !principal.can_write() {
        return ToolResult::read_only();
    }
    // A template reaches the whole workspace; a connection held to one
    // space can't.
    if crate::access::Caller::of_principal(principal, None)
        .confined_space
        .is_some()
    {
        return ToolResult::denied(HELD_TO_ONE_SPACE);
    }
    let result = async {
        let Some(organization_id) = workspace_of(state, principal, &arguments.project_id).await?
        else {
            return Ok(ToolResult::not_found("That project"));
        };
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let caller = roles::standing(&mut transaction, organization_id, principal.actor_id).await?;
        if !templates::may_use(caller) {
            return Ok(ToolResult::denied(MANAGERS_USE_TEMPLATES));
        }
        let auditor = Auditor::App(principal);
        if let Some(reference) = arguments.remove.as_deref() {
            if arguments.name.is_some() {
                return Ok(ToolResult::invalid(
                    "remove",
                    "Save one template or remove one, not both at once.",
                ));
            }
            let found = templates::find(&mut transaction, organization_id, reference).await?;
            let Some(template_id) = found
                .filter(|template| !template.built_in)
                .and_then(|template| Uuid::parse_str(&template.id).ok())
            else {
                return Ok(ToolResult::not_found("That saved template"));
            };
            templates::remove(&mut transaction, &auditor, organization_id, template_id).await?;
            transaction.commit().await?;
            return Ok(ToolResult::ok(WorkspaceTemplateSaveValue {
                done: "removed".to_owned(),
                template: None,
            }));
        }
        let Some(name) = arguments
            .name
            .as_deref()
            .and_then(templates::normalize_name)
        else {
            return Ok(ToolResult::invalid(
                "name",
                "Give the template a name of 1 to 60 characters.",
            ));
        };
        let Some(description) =
            templates::normalize_description(arguments.description.as_deref().unwrap_or(""))
        else {
            return Ok(ToolResult::invalid(
                "description",
                "Keep the description to 300 characters.",
            ));
        };
        let project_id = arguments
            .include_project
            .unwrap_or(false)
            .then_some(principal.project_id);
        match templates::save(
            &mut transaction,
            &auditor,
            caller,
            organization_id,
            &name,
            &description,
            project_id,
        )
        .await?
        {
            SaveOutcome::Saved(template) => {
                transaction.commit().await?;
                Ok(ToolResult::ok(WorkspaceTemplateSaveValue {
                    done: "saved".to_owned(),
                    template: Some(*template),
                }))
            }
            SaveOutcome::NameTaken => Ok(ToolResult::invalid(
                "name",
                "A template already has that name. Pick another.",
            )),
            SaveOutcome::Full => Ok(ToolResult::conflict(format!(
                "This workspace has {} saved templates. Remove one first.",
                templates::MAX_SAVED
            ))),
        }
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "workspace_template_save"))
}
