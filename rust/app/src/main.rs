mod jetty;
mod opal;
mod units;

use std::net::SocketAddr;

use axum::serve::ListenerExt;

#[tokio::main]
async fn main() {
    if let Err(e) = rock_core::init() {
        eprintln!("Rock configuration error: {e}");
        std::process::exit(2);
    }
    // RServerService.afterPropertiesSet: Rserve starts before the server listens.
    tokio::task::spawn_blocking(rock_core::rserver::start)
        .await
        .expect("starting Rserve");
    rock_core::rserver::spawn_auto_restart();
    rock_core::sessions::spawn_expiry();
    // Uploads up to Rock's 5 GB (spring.servlet.multipart.max-file-size): no axum body limit.
    // The guard wraps the whole router, so it sees what axum adds after a handler (Allow).
    let app = axum::Router::new()
        .fallback_service(units::router())
        .layer(axum::middleware::from_fn(jetty::guard))
        .layer(axum::extract::DefaultBodyLimit::disable());
    // server.port: `--server.port=`, application.yml, else 8085 (ADR-010).
    let port = rock_core::state().config.port;
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port)))
        .await
        .expect("binding the port");
    let listener = listener.tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    // registryCheck starts once the server is up.
    opal::spawn();
    let serving = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());
    tokio::select! {
        served = std::future::IntoFuture::into_future(serving) => served.expect("serving"),
        () = async {
            shutdown_signal().await;
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        } => {}
    }
    // RServerService.destroy.
    tokio::task::spawn_blocking(rock_core::rserver::stop)
        .await
        .expect("stopping Rserve");
    opal::unregister().await;
}

/// SIGTERM or Ctrl-C.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("a SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
