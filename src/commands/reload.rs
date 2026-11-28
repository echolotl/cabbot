use chrono::Utc;
use log::info;
use serenity::{
    all::{ChannelId, CommandInteraction, Context, Permissions},
    builder::{CreateCommand, EditInteractionResponse},
};

use crate::{
    commands::{CabbotCommandError, birthday},
    utils::{
        data::{Data, GuildMutationLocks, Settings, write_lock},
        scheduler::check_and_announce_birthdays,
    },
};

/// RELOAD COMMAND
/// /reload
pub fn register() -> CreateCommand {
    CreateCommand::new("reload")
        .description("Reload birthday and settings data and reannounce today's birthdays")
        .default_member_permissions(Permissions::ADMINISTRATOR)
}

pub async fn run(
    ctx: &Context,
    interaction: &CommandInteraction,
) -> Result<(), CabbotCommandError> {
    if !interaction
        .member
        .as_ref()
        .and_then(|member| member.permissions)
        .is_some_and(|permissions| permissions.contains(Permissions::ADMINISTRATOR))
    {
        return Err(CabbotCommandError::InsufficientPermissions);
    }
    let guild_id = interaction
        .guild_id
        .ok_or(CabbotCommandError::GuildOnly)?
        .get();

    let (data, settings, guild_locks) = {
        let type_map = ctx.data.read().await;
        (
            type_map
                .get::<Data>()
                .cloned()
                .ok_or(CabbotCommandError::MissingState)?,
            type_map
                .get::<Settings>()
                .cloned()
                .ok_or(CabbotCommandError::MissingState)?,
            type_map
                .get::<GuildMutationLocks>()
                .cloned()
                .ok_or(CabbotCommandError::MissingState)?,
        )
    };

    interaction
        .defer_ephemeral(ctx)
        .await
        .map_err(CabbotCommandError::response_failed)?;

    // Hold the guild's mutation lock while reloading so a concurrent /birthday or /settings
    // write can't be clobbered by (or clobber) the data we're about to read from disk.
    let guild_lock = guild_locks.for_guild(guild_id).lock_owned().await;
    let reloaded = async {
        let reloaded_data = Data::get_async(guild_id)
            .await
            .map_err(CabbotCommandError::unknown)?;
        let reloaded_settings = Settings::get(guild_id).map_err(CabbotCommandError::unknown)?;
        write_lock(&data).insert(guild_id, reloaded_data.clone());
        write_lock(&settings).insert(guild_id, reloaded_settings.clone());
        Ok::<_, CabbotCommandError>((reloaded_data, reloaded_settings))
    }
    .await;
    drop(guild_lock);

    let message = match reloaded {
        Ok((reloaded_data, reloaded_settings)) => {
            let birthday_announced: bool;
            info!("Reloaded data and settings for guild {guild_id}");
            if reloaded_settings.birthday_channel == 0 {
                "Reloaded birthdays and settings. No birthday channel is set, so I didn't \
                 reannounce anything."
                    .to_string()
            } else {
                birthday_announced = check_and_announce_birthdays(
                    &reloaded_data,
                    ctx.http.clone(),
                    ChannelId::new(reloaded_settings.birthday_channel),
                    Utc::now().date_naive(),
                )
                .await;
                if birthday_announced {
                    "Reloaded birthdays and settings. Reannounced today's birthdays.".to_string()
                } else {
                    "Reloaded birthdays and settings.".to_string()
                }
            }
        }
        Err(error) => format!("{error} No data or settings were reloaded."),
    };

    interaction
        .edit_response(ctx, EditInteractionResponse::new().content(message))
        .await
        .map_err(CabbotCommandError::response_failed)?;
    Ok(())
}
