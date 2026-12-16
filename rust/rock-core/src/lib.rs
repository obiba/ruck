pub mod auth;
pub mod config;
pub mod java;
pub mod media;
pub mod mime;
pub mod models;
pub mod packages;
pub mod port;
pub mod rserver;
pub mod sessions;
pub mod web;

use std::sync::OnceLock;

/// What the server knows once started: its configuration and the users who may log in.
pub struct State {
    pub config: config::Config,
    pub accounts: auth::Accounts,
}

static STATE: OnceLock<State> = OnceLock::new();

/// Loads and checks the configuration once at startup, so a bad one stops the server.
pub fn init() -> Result<(), String> {
    let config = config::Config::from_process()?;
    let accounts = auth::Accounts::new(&config.users)?;
    let _ = STATE.set(State { config, accounts });
    Ok(())
}

pub fn state() -> &'static State {
    // INFALLIBLE: the server calls init() before serving any request.
    STATE.get().expect("rock_core::init not called")
}
