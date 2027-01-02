//! The Agent homes module's registration. Its feature code lives in
//! `crate::agent_home` and `crate::machines`; this folder is how the server finds the module.

use crate::modules::registry::{CoreModule, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/agent_home.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.operations(crate::agent_home::ops::register_ops);
        module.operations(crate::machines::ops::register_ops);
    }
}
