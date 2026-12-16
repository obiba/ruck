//! OpalRegistry: self-registration of this node as an app in Opal (`opal.server`), with
//! `node.server` as its address. Registered 5 s after a successful start, retried every 10 s
//! (RServerService.registryCheck) until Opal accepts it; unregistered at shutdown.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ruck_core::state;

static REGISTERED: AtomicBool = AtomicBool::new(false);

fn opal() -> Option<(&'static str, Option<&'static str>)> {
    let c = &state().config;
    let server = c.opal_server.as_deref().filter(|s| !s.is_empty())?;
    Some((server, c.opal_token.as_deref().filter(|t| !t.is_empty())))
}

/// One call to `{opal.server}/ws/apps` with the app JSON; `Err` is what Rock logs.
async fn call(method: reqwest::Method) -> Result<(), String> {
    let Some((server, token)) = opal() else {
        return Ok(());
    };
    // OkHttp's defaults: no proxy from the environment, 10 s connect/read/write timeouts.
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client
        .request(method, format!("{server}/ws/apps"))
        .header("Content-Type", "application/json; charset=utf-8")
        .body(state().config.node.as_opal_app_json());
    if let Some(token) = token {
        req = req.header("X-App-Auth", token);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(resp.text().await.unwrap_or_default())
    }
}

async fn register() {
    let Some((server, _)) = opal() else { return };
    if REGISTERED.load(Ordering::SeqCst) {
        return;
    }
    if state()
        .config
        .node
        .server
        .as_deref()
        .is_none_or(str::is_empty)
    {
        eprintln!("Cannot register in Opal without the node's server address configured");
        return;
    }
    match call(reqwest::Method::POST).await {
        Ok(()) => {
            REGISTERED.store(true, Ordering::SeqCst);
            eprintln!("Service registered in Opal {server}");
        }
        Err(e) => {
            REGISTERED.store(false, Ordering::SeqCst);
            eprintln!("Unable to register service in Opal {server}: {e}");
        }
    }
}

/// The 10 s retry loop, and the 5 s registration after a successful start.
pub fn spawn() {
    tokio::spawn(async {
        loop {
            register().await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    if ruck_core::rserver::is_running() {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            register().await;
        });
    }
}

pub async fn unregister() {
    let Some((server, _)) = opal() else { return };
    if !REGISTERED.load(Ordering::SeqCst) {
        return;
    }
    match call(reqwest::Method::DELETE).await {
        Ok(()) => eprintln!("Service unregistered from Opal {server}"),
        Err(e) => eprintln!("Unable to unregister service from Opal {server}: {e}"),
    }
    REGISTERED.store(false, Ordering::SeqCst);
}
