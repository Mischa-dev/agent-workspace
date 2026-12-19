//! The Knowledge module's registration: private notes each account keeps
//! about itself (`crate::knowledge`).

use crate::modules::registry::{CoreModule, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/knowledge.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.operations(crate::knowledge::ops::register_ops);
    }
}
