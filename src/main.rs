mod config;
mod domain;
mod house;
mod matrix;
mod outgoing;
mod parse;
mod people;
mod places;
mod preview;
mod reminders;
mod render;
mod store;
mod web;

use std::sync::Arc;

use anyhow::{Context, Result};
use mxbot_common::{
    directory::Directory,
    settings::Settings,
    supervise::{supervise, supervise_ticking},
    Bot,
};
use tracing::{info, warn};

use crate::{
    config::Config,
    house::{House, Parts},
    people::People,
    places::Places,
};

#[tokio::main]
async fn main() -> Result<()> {
    mxbot_common::health::check_if_asked();
    mxbot_common::logging::init("houseops_bot");

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--web-preview") {
        return preview::run(preview::args(&args[1..])?).await;
    }

    let config: Config =
        mxbot_common::config::load_toml(&mxbot_common::config::config_path_from_args())?;
    config.house.validate()?;
    if let Some(web) = &config.web {
        web.validate()?;
    }
    // the model first: a building that does not validate stops the start
    let places = match &config.building {
        Some(building) => Some(Arc::new(Places::load(&building.model)?)),
        None => {
            info!("No [building] model: places are words, no floor plans");
            None
        }
    };
    let proxy_secret = match &config.web {
        Some(_) => Some(web::proxy_secret_from_env()?),
        None => None,
    };
    let directory = config
        .directory
        .as_ref()
        .map(Directory::new)
        .transpose()
        .context("[directory]")?;
    let store_path = mxbot_common::config::store_path_from_env();

    let settings = Settings::load(
        store_path.join("settings.json"),
        config::Settings::from_config(&config.reminders),
    )
    .await?;

    let bot = Bot::builder("houseops-bot", env!("CARGO_PKG_VERSION"))
        .store_path(&store_path)
        .settings(settings.store().clone())
        .admin_help(config::ADMIN_HELP)
        .start(&config.matrix, &config.security)
        .await?;

    let db = store::open(&store_path.join("houseops.sqlite3"))
        .await
        .context("Opening the database")?;
    let people = People::default();
    let house = House::new(Parts {
        bot: Some(bot.clone()),
        db,
        config: config.house,
        public_url: config.web.as_ref().map(|w| w.public_url()),
        settings,
        places,
        people: people.clone(),
        photos: store_path.join("photos"),
        outbox_policy: None,
    })
    .await?;

    matrix::inbound(&house).start().await?;

    info!("Starting sync...");
    bot.initial_sync().await;
    if house.room().is_none() {
        warn!(
            "The bot is not in the house room {} yet: invite it there",
            house.room_id()
        );
    }

    let website = match (config.web, proxy_secret) {
        (Some(cfg), Some(secret)) => {
            let server = bot.user_id.server_name().to_string();
            Some((
                web::Web::new(house.clone(), &cfg, secret, &server)?,
                cfg.bind_addr,
            ))
        }
        _ => {
            info!("No [web] section, website disabled");
            None
        }
    };
    spawn_background(&house, website, directory.map(|d| (d, people)));

    bot.run().await
}

/// The website, the reminders, the cards' and messages' outbox, the direct messages and the
/// directory, supervised: if one ends, fails or panics, the bot exits and the container is
/// restarted, instead of running on without it.
fn spawn_background(
    house: &House,
    web: Option<(web::Web, String)>,
    directory: Option<(Directory, People)>,
) {
    if let Some((web, bind)) = web {
        supervise("website", async move { web::serve(web, &bind).await });
    }
    let house_now = house.clone();
    supervise_ticking("reminders", reminders::STALLED_AFTER, |alive| {
        reminders::run(house_now, alive)
    });
    if let Some(cards) = house.cards() {
        // card posts and edits, direct messages, also those that had to wait
        supervise("cards and messages", cards.clone().run());
        supervise("direct messages", house.clone().run_notices());
    }
    if let Some((directory, people)) = directory {
        supervise_ticking(
            "directory",
            directory.config().refresh() * 3,
            |alive| async move {
                people::run(directory, people, alive).await;
            },
        );
    }
}

#[cfg(test)]
mod inbound_tests;
#[cfg(test)]
mod reminders_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_website_and_the_reminders_are_supervised() {
        let dir = tempfile::tempdir().unwrap();
        let house = preview::house(None, dir.path()).await.unwrap();
        let web = web::Web::preview(house.clone(), preview::visitor(false), "http://localhost");
        spawn_background(&house, Some((web, "127.0.0.1:0".to_owned())), None);
        let tasks: Vec<String> = mxbot_common::supervise::snapshot()
            .into_iter()
            .map(|task| task.name)
            .collect();
        for name in ["website", "reminders"] {
            assert!(tasks.iter().any(|t| t == name), "{name} in {tasks:?}");
        }
    }
}
