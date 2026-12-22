//! The Agents module's registration. Its feature code lives where it
//! always has; this folder is how the server finds the module.

use crate::modules::registry::{CoreModule, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/agents.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.routes(crate::external_agents::router);
        module.operations(crate::external_agents::ops::register_ops);
        module.routes(crate::delivery::http::router);
        module.operations(crate::delivery::ops::register_ops);
        module.operations(crate::connected_apps::ops::register_ops);
        module.operations(crate::schedules::ops::register_ops);
        module.operations(crate::guards::ops::register_ops);
        module.routes(crate::agent_profiles::router);
        module.routes(crate::agent_sessions::router);
        module.routes(crate::hosts::routes::router);
        module.operations(crate::hosts::ops::register_ops);
        module.operations(crate::machines::ops::register_ops);
        module.operations(crate::hosts::register::register_ops);
        module.operations(crate::hosts::builtin::assistant::register_ops);
        module.routes(crate::agent_setup_links::router);
        module.routes(crate::agent_plugin::router);
        module.routes(crate::computer_link::router);
        module.operations(crate::agent_plugin::register_ops);
        module.operations(crate::accounts::ops::register_ops);
        module.operations(crate::replies::agents::register_ops);
        module.operations(crate::runs::tool_ops::register_agent_ops);
        module.operations(crate::accounts::refs::register_ops);
        module.operations(crate::statuses::ops::register_agent_ops);
        module.operations(crate::packages::ops::register_agent_ops);
    }
}
