mod config;
mod house;
mod matrix;
mod model;
mod outgoing;
mod parse;
mod reminders;
mod render;
mod store;
mod web;

use anyhow::{Context, Result};
use mxbot_common::{
    settings::Settings,
    supervise::{supervise, supervise_ticking},
    Bot,
};
use tracing::{info, warn};

use crate::{config::Config, house::House, store::Store};

#[tokio::main]
async fn main() -> Result<()> {
    mxbot_common::health::check_if_asked();
    mxbot_common::logging::init("houseops_bot");

    let config: Config =
        mxbot_common::config::load_toml(&mxbot_common::config::config_path_from_args())?;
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

    let store = Store::open(&store_path)
        .await
        .context("Opening the task store")?;
    let public_url = config
        .web
        .as_ref()
        .map(|w| w.public_url.trim_end_matches('/').to_owned());
    let house = House::new(
        bot.clone(),
        store,
        config.house,
        public_url,
        settings,
        house::cards_outbox(&store_path.join("live-outbox.json"))?,
    )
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

    spawn_background(&house, config.web);

    bot.run().await
}

/// The web interface and the reminders, supervised: if either ends, fails or panics, the bot
/// exits and the container is restarted, instead of running on without it.
fn spawn_background(house: &House, web: Option<config::WebConfig>) {
    if let Some(web) = web {
        supervise("web interface", web::run(house.clone(), web.bind_addr));
    } else {
        info!("No [web] section, web interface disabled");
    }
    let house_now = house.clone();
    supervise_ticking("reminders", reminders::STALLED_AFTER, |alive| {
        reminders::run(house_now, alive)
    });
    if let Some(cards) = house.live_cards() {
        // card posts and edits that had to wait (the homeserver away): when it is back
        supervise("card updates", cards.clone().run());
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
    async fn the_web_interface_and_the_reminders_are_supervised() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let config = toml::from_str("room_id = \"!room:example.org\"").unwrap();
        let house = House::offline(store, config, None).await;
        let web = config::WebConfig {
            bind_addr: "127.0.0.1:0".to_owned(),
            public_url: "https://house.example.org".to_owned(),
        };
        spawn_background(&house, Some(web));
        let tasks: Vec<String> = mxbot_common::supervise::snapshot()
            .into_iter()
            .map(|task| task.name)
            .collect();
        for name in ["web interface", "reminders"] {
            assert!(tasks.iter().any(|t| t == name), "{name} in {tasks:?}");
        }
    }
}
