//! The Artifacts module's registration. Its feature code lives in
//! `crate::artifacts`; this folder is how the server finds the module.

use crate::modules::registry::{CoreModule, ExportPart, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/artifacts.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.operations(crate::artifacts::ops::register_ops);
        module.export(ExportPart {
            name: "artifacts",
            describe: "Artifacts with every saved design, their files and what they collected.",
        });
    }
}
