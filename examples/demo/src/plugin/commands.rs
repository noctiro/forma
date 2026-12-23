use super::{Request, Showcase};
use crate::demo::DemoPage;
use pumpkin::{
    command::{
        argument_builder::{ArgumentBuilder, command, literal},
        context::command_context::CommandContext,
        node::{CommandExecutor, CommandExecutorResult},
    },
    plugin::Context,
};
use pumpkin_util::{
    permission::{Permission, PermissionDefault},
    text::TextComponent,
};
use std::sync::{Arc, Weak};

pub(super) const EDIT_SCORE: &str = "forma-demo:score.edit";
const PERMISSION: &str = "forma-demo:open";
const DESCRIPTION: &str = "Open Forma menus, controls and canvas examples";

pub(super) fn register(context: &Arc<Context>, demo: &Arc<Showcase>) -> Result<(), String> {
    context.register_permission(Permission::new(
        PERMISSION,
        DESCRIPTION,
        PermissionDefault::Allow,
    ))?;
    context.register_permission(Permission::new(
        EDIT_SCORE,
        "Change the shared match score",
        PermissionDefault::Allow,
    ))?;
    let executor = |request| Open {
        demo: Arc::downgrade(demo),
        plugin: Arc::downgrade(context),
        request,
    };
    let open = |page| executor(Request::Open(page));
    let mut demos = literal("demo").executes(open(DemoPage::Lab));
    for &page in DemoPage::ALL {
        demos = demos.then(literal(page.metadata().key).executes(open(page)));
    }
    demos = demos.then(literal("clear").executes(executor(Request::Clear)));
    let root = command("forma", DESCRIPTION)
        .executes(open(DemoPage::Home))
        .then(literal("showroom").executes(executor(Request::Showroom)))
        .then(demos);
    context.register_command(root, PERMISSION);
    Ok(())
}

struct Open {
    demo: Weak<Showcase>,
    plugin: Weak<Context>,
    request: Request,
}
impl CommandExecutor for Open {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let player = context.source.player_or_err()?;
        let Some(demo) = self.demo.upgrade() else {
            return Ok(0);
        };
        if let Err(error) = demo.request(player, self.request) {
            if let Some(plugin) = self.plugin.upgrade() {
                plugin.log(format_args!("Forma Demo command: {error}"));
            }
            let catalog = &crate::msg::CATALOG;
            let locale = demo
                .ui
                .localizer(player, catalog)
                .unwrap_or_else(|_| catalog.resolve(&player.config.load().locale));
            let key = match self.request {
                Request::Open(_) => crate::msg::menu_failed(),
                Request::Clear | Request::Showroom => crate::msg::surface_failed(),
            };
            context
                .source
                .send_message(TextComponent::text(locale.text(key)));
            return Ok(0);
        }
        Ok(1)
    }
}
