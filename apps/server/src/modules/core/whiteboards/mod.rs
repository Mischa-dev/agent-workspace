//! The Whiteboards module's registration. Its feature code lives where it
//! always has; this folder is how the server finds the module.

use crate::modules::registry::{CoreModule, ExportPart, IdRoute, ModuleFilter, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/whiteboards.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.routes(crate::whiteboards::router);
        module.operations(crate::whiteboards::ops::register_ops);
        module.operations(crate::whiteboards::facilitation::register_ops);
        module.id_route(IdRoute {
            prefix: "/api/v1/whiteboards/",
            param: "id",
            lookup: "SELECT project_id, organization_id FROM whiteboards WHERE id = $1",
        });
        // A comment sits on a document, so it works where the document's
        // module is on, whether or not the space has channels (someone's
        // own space has none).
        module.filter(ModuleFilter::AlsoServes(&[
            "comment_create",
            "comment_list",
            "comment_thread_update",
        ]));
        module.export(ExportPart {
            name: "whiteboards",
            describe: "Whiteboards as documents and images.",
        });
    }
}
