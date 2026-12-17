use std::sync::Arc;

use app_database::entity::accounts::{
    AccountPlace, AccountPlaceRef, AccountUser, AccountUserRef, Platform,
};
use serenity::{
    all::{Channel, ChannelId, ChannelType as C, GuildId, UserId},
    cache::Cache,
};

use super::super::discord_bot::DiscordBot;
use crate::cmd::_common::{
    account_refresh::{PlaceFetchFut, UserFetchFut},
    accounts::{MessageAccounts, PlacesSnapshot, UserSnapshot},
};

#[must_use]
pub fn user_from_author(author: &serenity::all::User) -> UserSnapshot {
    let id = author.id.to_string();
    let snapshot = AccountUser {
        platform: Platform::Discord,
        platform_id: id.clone(),
        username: Some(author.name.clone()),
        display_name: author.global_name.clone(),
        is_bot: Some(author.bot),
        last_seen: 0,
    };
    let reference = AccountUserRef {
        platform: Platform::Discord,
        id,
    };
    UserSnapshot {
        user: snapshot,
        reference,
    }
}

/// Resolve the channel + (when present) the guild from the cache, returning
/// snapshot rows ready to upsert. The channel's `parent_platform_id` is set
/// to the guild id when the message came from a guild channel.
///
/// Cache misses return only what's available from the message itself
/// (channel id + guild id) so the request never fails on metadata lookup.
pub fn places_from_cache(
    cache: &Cache,
    channel_id: ChannelId,
    guild_id: Option<GuildId>,
) -> PlacesSnapshot {
    let mut places = Vec::new();

    let channel_place = build_channel_place(cache, channel_id, guild_id);
    let reference = AccountPlaceRef {
        platform: Platform::Discord,
        id: channel_place.platform_id.clone(),
    };

    places.push(channel_place);

    if let Some(guild_id) = guild_id
        && let Some(guild) = cache.guild(guild_id)
    {
        places.push(AccountPlace {
            platform: Platform::Discord,
            platform_id: guild_id.to_string(),
            kind: Some("server".to_owned()),
            name: Some(guild.name.clone()),
            username: None,
            parent_platform_id: None,
            last_seen: 0,
        });
    }

    PlacesSnapshot { places, reference }
}

fn build_channel_place(
    cache: &Cache,
    channel_id: ChannelId,
    guild_id: Option<GuildId>,
) -> AccountPlace {
    if let Some(guild_id) = guild_id
        && let Some(guild) = cache.guild(guild_id)
        && let Some(channel) = guild.channels.get(&channel_id)
    {
        return AccountPlace {
            platform: Platform::Discord,
            platform_id: channel_id.to_string(),
            kind: Some(channel_kind_str(channel.kind).to_owned()),
            name: Some(channel.name.clone()),
            username: None,
            parent_platform_id: Some(guild_id.to_string()),
            last_seen: 0,
        };
    }
    AccountPlace {
        platform: Platform::Discord,
        platform_id: channel_id.to_string(),
        kind: guild_id
            .map(|_| "text".to_owned())
            .or_else(|| Some("dm".to_owned())),
        name: None,
        username: None,
        parent_platform_id: guild_id.map(|g| g.to_string()),
        last_seen: 0,
    }
}

const fn channel_kind_str(kind: serenity::all::ChannelType) -> &'static str {
    match kind {
        C::Text => "text",
        C::Private => "dm",
        C::Voice => "voice",
        C::GroupDm => "group",
        C::Category => "category",
        C::News => "news",
        C::NewsThread | C::PublicThread | C::PrivateThread => "thread",
        C::Stage => "stage",
        C::Forum => "forum",
        C::Directory => "directory",
        // serenity's ChannelType is #[non_exhaustive]; the wildcard arm is
        // required by the compiler.
        // semguard: -rust/no-wildcard-arm -- non_exhaustive foreign enum requires the wildcard arm
        _ => "other",
    }
}

pub fn from_message(msg: &serenity::all::Message, cache: &Cache) -> MessageAccounts {
    let user = if msg.author.bot {
        None
    } else {
        Some(user_from_author(&msg.author))
    };
    let PlacesSnapshot { places, reference } =
        places_from_cache(cache, msg.channel_id, msg.guild_id);
    MessageAccounts {
        user,
        places,
        reference: Some(reference),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AccountFetchError {
    #[error("invalid discord user id: {0}")]
    InvalidUserId(String),
    #[error("invalid discord place id: {0}")]
    InvalidPlaceId(String),
    #[error("get_user failed: {0}")]
    GetUser(#[source] Box<serenity::Error>),
    #[error("get_channel/get_guild failed: {0}")]
    GetPlace(#[source] Box<serenity::Error>),
}

pub fn fetch_user_fut(bot: Arc<DiscordBot>) -> impl Fn(&str) -> UserFetchFut<AccountFetchError> {
    move |platform_id| {
        let id = platform_id.to_string();
        let bot = bot.clone();
        Box::pin(async move { fetch_user_by_platform_id(&bot, &id).await })
    }
}

pub fn fetch_place_fut(bot: Arc<DiscordBot>) -> impl Fn(&str) -> PlaceFetchFut<AccountFetchError> {
    move |platform_id| {
        let id = platform_id.to_string();
        let bot = bot.clone();
        Box::pin(async move { fetch_place_by_platform_id(&bot, &id).await })
    }
}

pub async fn fetch_user_by_platform_id(
    bot: &DiscordBot,
    platform_id: &str,
) -> Result<AccountUser, AccountFetchError> {
    let id = platform_id
        .parse::<u64>()
        .map_err(|_| AccountFetchError::InvalidUserId(platform_id.to_string()))?;
    let user = bot
        .bot()
        .get_user(UserId::new(id))
        .await
        .map_err(|e| AccountFetchError::GetUser(Box::new(e)))?;
    Ok(user_from_author(&user).user)
}

pub async fn fetch_place_by_platform_id(
    bot: &DiscordBot,
    platform_id: &str,
) -> Result<AccountPlace, AccountFetchError> {
    let id = platform_id
        .parse::<u64>()
        .map_err(|_| AccountFetchError::InvalidPlaceId(platform_id.to_string()))?;
    let http = bot.bot();
    let channel_id = ChannelId::new(id);
    if let Ok(channel) = http.get_channel(channel_id).await {
        return Ok(place_from_channel(&channel));
    }
    let guild_id = GuildId::new(id);
    let guild = http
        .get_guild(guild_id)
        .await
        .map_err(|e| AccountFetchError::GetPlace(Box::new(e)))?;
    Ok(AccountPlace {
        platform: Platform::Discord,
        platform_id: guild_id.to_string(),
        kind: Some("server".to_owned()),
        name: Some(guild.name),
        username: None,
        parent_platform_id: None,
        last_seen: 0,
    })
}

fn place_from_channel(channel: &Channel) -> AccountPlace {
    if let Channel::Guild(guild_channel) = channel {
        return AccountPlace {
            platform: Platform::Discord,
            platform_id: guild_channel.id.to_string(),
            kind: Some(channel_kind_str(guild_channel.kind).to_owned()),
            name: Some(guild_channel.name.clone()),
            username: None,
            parent_platform_id: Some(guild_channel.guild_id.to_string()),
            last_seen: 0,
        };
    }
    if let Channel::Private(dm) = channel {
        return AccountPlace {
            platform: Platform::Discord,
            platform_id: dm.id.to_string(),
            kind: Some("dm".to_owned()),
            name: Some(dm.name()),
            username: None,
            parent_platform_id: None,
            last_seen: 0,
        };
    }
    AccountPlace {
        platform: Platform::Discord,
        platform_id: channel.id().to_string(),
        kind: Some("other".to_owned()),
        name: None,
        username: None,
        parent_platform_id: None,
        last_seen: 0,
    }
}
