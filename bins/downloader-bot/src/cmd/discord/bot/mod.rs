use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use clap::Parser;
use serde::{Deserialize, Serialize};
use serenity::{
    all::{CreateMessage, GuildId, Interaction, Message as SerenityMessage, Ready, ResumedEvent},
    prelude::*,
};
use tracing::{debug, info, trace, warn};

use crate::{
    build_info,
    cmd::{
        _common::capabilities::{CapabilityKind, fetch, render},
        discord::{
            bot::discord_bot::{DiscordBot, DiscordBotKey},
            broadcaster::{
                Broadcast, BroadcastData, ChannelBroadcast, EditBroadcast, MessageBroadcaster,
                ReactionBroadcast, ReplyBroadcast,
            },
        },
    },
    peering::rpc::RpcClient,
};

pub mod discord_bot;
pub mod handlers;
pub mod helpers;

pub struct EventRouter {
    is_loop_running: AtomicBool,
    about_text: String,
    broadcaster: MessageBroadcaster,
    rpc: Arc<RpcClient>,
}

pub struct EventRouterConfig {
    pub about_text: String,
    pub broadcaster: MessageBroadcaster,
    pub rpc: Arc<RpcClient>,
}

impl EventRouter {
    pub fn new(config: EventRouterConfig) -> Self {
        Self {
            is_loop_running: AtomicBool::new(false),
            about_text: config.about_text,
            broadcaster: config.broadcaster,
            rpc: config.rpc,
        }
    }

    async fn discord_bot(ctx: &Context) -> Arc<DiscordBot> {
        ctx.data
            .read()
            .await
            .get::<DiscordBotKey>()
            .cloned()
            .expect("DiscordBot present in TypeMap")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Parser)]
#[command(
    multicall = true,
    disable_help_flag = true,
    disable_version_flag = true
)]
pub struct BotCommandWrapper {
    #[command(subcommand)]
    pub command: BotCommand,
}

#[derive(Debug, Clone, Serialize, Deserialize, Parser)]
pub enum BotCommand {
    /// Ping the bot to check if it is alive.
    /// Should always just respond with "Pong!"
    Ping,

    /// Print the about message for the bot.
    About,

    /// Download and fix the given URLs.
    /// You can specify multiple URLs by separating them with a space.
    /// The bot will download all supported files from the URLs and fix them up using the available fixers.
    /// The resulting files will be sent as a reply to the message that triggered the command.
    #[clap(visible_aliases = ["df"])]
    DownloadAndFix(DownloadAndFixArgs),

    /// List the available extractors (URL handlers).
    ListExtractors,

    /// List the available downloaders.
    ListDownloaders,

    /// List the available fixers (post-processors).
    ListFixers,
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize, Parser)]
pub struct DownloadAndFixArgs {
    #[debug("{:?}", urls.iter().map(url::Url::as_str).collect::<Vec<_>>())]
    pub urls: Vec<url::Url>,
}
impl BotCommand {
    pub fn parse(s: &str) -> Result<Self, clap::Error> {
        let Some(args) = shlex::split(s) else {
            return Err(clap::Error::new(
                clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand,
            ));
        };

        let matches = BotCommandWrapper::try_parse_from(args)?;

        Ok(matches.command)
    }
}

#[serenity::async_trait]
impl EventHandler for EventRouter {
    async fn ready(&self, ctx: Context, ready: Ready) {
        info!(id = %ready.user.id, user = ?ready.user.name, shard = ?ready.shard, "Discord bot ready");

        trace!("Setting activity");
        ctx.shard
            .set_activity(Some(serenity::all::ActivityData::custom(
                build_info::NAME_WITH_VERSION,
            )));
        trace!("Activity set");
    }

    async fn cache_ready(&self, ctx: Context, _guilds: Vec<GuildId>) {
        debug!(?_guilds, "Cache ready");

        if self.is_loop_running.load(Ordering::Relaxed) {
            return;
        }

        let ctx = Arc::new(ctx);
        let broadcaster = self.broadcaster.clone();
        let rpc = Arc::clone(&self.rpc);
        let bot = Self::discord_bot(&ctx).await;

        tokio::task::spawn(async move {
            // One-shot startup scan: recover in-progress/delivering requests as
            // supervised per-request watchers. Per-request watches own their
            // own lifecycles now; there is no persistent snapshot loop.
            handlers::work_request::startup_scan(&rpc, &bot).await;
        });

        tokio::task::spawn(broadcast_loop(broadcaster, ctx.clone()));

        self.is_loop_running.store(true, Ordering::Relaxed);
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        handlers::interaction::handle_interaction(&ctx, &self.rpc, interaction).await;
    }

    async fn resume(&self, _ctx: Context, _: ResumedEvent) {
        info!("Discord bot resumed");
    }

    async fn message(&self, ctx: Context, msg: SerenityMessage) {
        if msg.author.bot {
            trace!("Message is from a bot");
            return;
        }

        let bot_id = ctx.cache.current_user().id;

        if msg.author.id == bot_id {
            return;
        }

        if msg.guild_id.is_some() && !msg.mentions_me(&ctx).await.is_ok_and(|x| x) {
            trace!("Message is not a private message and does not mention bot");
            return;
        }

        let clean_content = msg.content.replace(&format!("<@{}>", bot_id), "");
        let clean_content = clean_content.trim();
        let clean_content = if let Some(c) = clean_content.chars().next() {
            if c.is_alphanumeric() {
                format!("/{}", clean_content)
            } else {
                format!("/{}", &clean_content[1..])
            }
        } else {
            trace!("Message is empty");
            return;
        };

        let urls = handlers::message::urls_in_message(&msg);

        let cmd = match BotCommand::parse(&clean_content) {
            Ok(x) => x,
            Err(e) => {
                if !urls.is_empty() {
                    trace!("Parse failed but message has URLs, treating as free-form download");
                    let bot = Self::discord_bot(&ctx).await;
                    handlers::message::handle_download_request(&ctx, &msg, &bot, &self.rpc, urls)
                        .await;
                    return;
                }

                self.broadcaster.send_message(Broadcast::from_data((
                    msg.channel_id,
                    CreateMessage::new().content(format!("```\n{}\n```", e)),
                )));
                return;
            }
        };

        match cmd {
            BotCommand::Ping => {
                _ = msg.reply(&ctx, "Pong!").await;
            }
            BotCommand::About => {
                _ = msg.reply(&ctx, self.about_text.clone()).await;
            }
            BotCommand::DownloadAndFix(cmd_urls) => {
                let DownloadAndFixArgs { urls: cmd_urls } = cmd_urls;
                let combined_urls = if cmd_urls.is_empty() { urls } else { cmd_urls };
                let bot = Self::discord_bot(&ctx).await;
                handlers::message::handle_download_request(
                    &ctx,
                    &msg,
                    &bot,
                    &self.rpc,
                    combined_urls,
                )
                .await;
            }
            BotCommand::ListExtractors => {
                let text = handle_list_command(&self.rpc, CapabilityKind::Extractors).await;
                _ = msg.reply(&ctx, text).await;
            }
            BotCommand::ListDownloaders => {
                let text = handle_list_command(&self.rpc, CapabilityKind::Downloaders).await;
                _ = msg.reply(&ctx, text).await;
            }
            BotCommand::ListFixers => {
                let text = handle_list_command(&self.rpc, CapabilityKind::Fixers).await;
                _ = msg.reply(&ctx, text).await;
            }
        }
    }
}

async fn handle_list_command(rpc: &RpcClient, kind: CapabilityKind) -> String {
    fetch(rpc).await.map_or_else(
        || "Failed to fetch capabilities from central.".to_string(),
        |summary| render(kind, &summary),
    )
}

async fn broadcast_loop(broadcaster: MessageBroadcaster, ctx: Arc<Context>) {
    loop {
        debug!("Starting to watch message broadcaster");
        let mut broadcast_iter = broadcaster.recv();
        while let Ok(broadcast) = broadcast_iter.recv().await {
            let Err(broadcast_err) = handle_broadcast(broadcast.clone(), ctx.clone()).await else {
                continue;
            };

            if !matches!(
                broadcast_err.as_ref(),
                serenity::Error::Io(_) | serenity::Error::ExceededLimit(_, _)
            ) {
                continue;
            }

            warn!(?broadcast, ?broadcast_err, "Failed to handle broadcast");
            let broadcaster = broadcaster.clone();
            tokio::task::spawn(async move {
                let delay = 1000 + rand::random_range(0..=1000);
                let delay = std::time::Duration::from_millis(delay);
                debug!(?broadcast, ?delay, "Repeating broadcast after delay");
                tokio::time::sleep(delay).await;
                trace!(?broadcast, "Sending broadcast");
                broadcaster.send_message(broadcast);
            });
        }

        let about_two_seconds = 2000 + rand::random_range(0..2000);
        let about_two_seconds = std::time::Duration::from_millis(about_two_seconds);

        debug!(time = ?about_two_seconds, "Message broadcaster stream finished. Sleeping for a random amount of time...");

        tokio::time::sleep(about_two_seconds).await;
    }
}

async fn handle_broadcast(
    broadcast: Broadcast,
    ctx: Arc<Context>,
) -> Result<(), Box<serenity::Error>> {
    match broadcast.data.as_ref() {
        BroadcastData::Global(msg) => {
            trace!(?msg, "Global message");
        }
        BroadcastData::ToChannel(ChannelBroadcast {
            channel_id,
            message,
        }) => {
            trace!(?channel_id, ?message, "To channel message");
            channel_id.send_message(&ctx, message.clone()).await?;
        }
        BroadcastData::Reply(ReplyBroadcast { message, reply }) => {
            trace!(?message, ?reply, "Reply message");
            let reply = reply.clone().reference_message(message);
            message.channel_id.send_message(&ctx, reply).await?;
        }
        BroadcastData::Edit(EditBroadcast { message, edit }) => {
            trace!(?message, ?edit, "Edit message");
            let mut message = message.clone();
            message.edit(&ctx, edit.clone()).await?;
        }
        BroadcastData::Reaction(ReactionBroadcast { message, reaction }) => {
            trace!(?message, ?reaction, "Reaction message");
            message.react(&ctx, reaction.clone()).await?;
        }
    }

    Ok(())
}
