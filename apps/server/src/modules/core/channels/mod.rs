//! The Channels module's registration. Its feature code lives where it
//! always has; this folder is how the server finds the module.

use crate::modules::registry::{CoreModule, ExportPart, ModuleFilter, Registrar};

pub struct Module;

pub static MODULE: Module = Module;

impl CoreModule for Module {
    fn manifest_source(&self) -> &'static str {
        include_str!("../../../../../../modules/channels.json")
    }

    fn register(&self, module: &mut Registrar<'_>) {
        module.routes(crate::conversations::router);
        module.operations(crate::conversations::thread_ops::register_channel_ops);
        module.operations(crate::conversations::channel_ops::register_ops);
        module.operations(crate::follows::ambient::register_ops);
        module.operations(crate::spaces::planning::register_ops);
        module.filter(ModuleFilter::Conversations { direct: false });
        module.export(ExportPart {
            name: "channels",
            describe: "Channels and their threads.",
        });
    }
}
