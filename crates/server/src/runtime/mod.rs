mod discovery;
pub mod instance;
mod listener;
mod tls;
pub(crate) use listener::serve;

use crate::{App, Db, http::router};
use anyhow::{Context, Result, ensure};
use ash_cloud_accounts::Accounts;
use ash_cloud_auth::{Credentials, Pairing, new_token};
use ash_cloud_collaboration::{Collaboration, MediaMode, TOKEN as COLLAB_TOKEN};
use ash_cloud_share::WriteLimits;
use axum_server::tls_rustls::RustlsConfig;
use std::{
    collections::HashMap,
    fs,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tls::{local_tls, write_key};
use tokio::task::JoinSet;

pub(crate) struct Network {
    pub ip: Ipv4Addr,
    pub port: u16,
    pub tls: Option<RustlsConfig>,
    pub pairing: Option<Pairing>,
    pub sites: Mutex<HashMap<u16, axum_server::Handle<SocketAddr>>>,
}

fn validate_mobile_origins(web: &str, relay: &str) -> Result<()> {
    ensure!(
        web != relay,
        "Mobile Web and relay require separate origins"
    );
    for origin in [web, relay] {
        let url = url::Url::parse(origin)?;
        ensure!(
            url.scheme() == "https"
                && url.origin().ascii_serialization() == origin
                && url.port() != Some(0)
                && !matches!(url.host_str(), Some("0.0.0.0" | "[::]")),
            "Expected a dedicated HTTPS origin without a path"
        );
    }
    Ok(())
}

pub async fn start_mobile_relay(port: u16, origin: String, client: String) -> Result<()> {
    validate_mobile_origins(&client, &origin)?;
    serve_mobile(port, origin, crate::http::mobile::relay(client)).await
}

pub async fn start_mobile_web(
    port: u16,
    origin: String,
    relay: String,
    assets: std::path::PathBuf,
) -> Result<()> {
    validate_mobile_origins(&origin, &relay)?;
    let assets = assets.canonicalize()?;
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(assets.join("web-version.json")).context("Missing Ash Web build manifest")?,
    )?;
    ensure!(
        manifest["mobileProtocol"] == "ash-mobile-v2"
            && manifest["appServer"] == true
            && assets.join("browser/sessions/sessions.html").is_file()
            && assets.join("assets").is_dir(),
        "Expected the connected Ash Web build from pnpm run build:web:full"
    );
    serve_mobile(port, origin, crate::http::mobile::web(assets, relay)).await
}

async fn serve_mobile(port: u16, origin: String, service: axum::Router) -> Result<()> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let handle = axum_server::Handle::new();
    let server = listener::serve_proxy(socket, service, handle.clone(), origin);
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => result?,
        _ = shutdown_signal() => {
            handle.shutdown();
            server.await?;
        }
    }
    Ok(())
}

async fn shutdown_signal() {
    let interrupt = async {
        // Windows background processes may have no attached console.
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    if let Ok(mut signal) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = interrupt => {},
            _ = signal.recv() => {},
        }
        return;
    }
    interrupt.await;
}

fn collaboration_token(dir: &Path, keys: &Credentials) -> Result<String> {
    let path = dir.join(COLLAB_TOKEN);
    let seed = std::env::var_os("ASH_COLLABORATION_BEARER_TOKEN")
        .map(|s| {
            s.into_string()
                .map_err(|_| anyhow::anyhow!("Invalid collaboration credential"))
        })
        .transpose()?;
    let existing = path.try_exists()?;
    let value = if existing {
        let value = fs::read_to_string(&path)?.trim().to_owned();
        ensure!(
            seed.as_ref().is_none_or(|s| *s == value),
            "ASH_COLLABORATION_BEARER_TOKEN differs from collaboration.token"
        );
        value
    } else {
        seed.unwrap_or_else(new_token)
    };
    ensure!(
        ash_cloud_collaboration::valid_token(&value) && !keys.is_master(&value),
        "Use a separate collaboration credential of at least 32 visible ASCII bytes"
    );
    if !existing {
        write_key(&path, &value)?;
    }
    Ok(value)
}

pub async fn start(dir: &Path, lan: Option<Ipv4Addr>, port: u16) -> Result<()> {
    ensure!((1024..65535).contains(&port), "Invalid port");
    if let Some(ip) = lan {
        ensure!(ip.is_private(), "Use a specific private LAN IPv4 address")
    }
    instance::prepare(dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("cloud.lock"))?;
    lock.try_lock().context("Data directory in use")?;
    let token_path = dir.join("admin.token");
    if !token_path.exists() {
        write_key(&token_path, &new_token())?
    }
    let token = fs::read_to_string(&token_path)?.trim().to_owned();
    let keys = Credentials::new(token).context("Invalid admin token")?;
    let db = Db::open(&dir.join(crate::storage::DATABASE_FILE))?;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (tls, pairing) = if let Some(ip) = lan {
        let (tls, pairing) = local_tls(dir, ip).await?;
        (Some(tls), Some(pairing))
    } else {
        (None, None)
    };
    let network = Network {
        ip: lan.unwrap_or(Ipv4Addr::LOCALHOST),
        port,
        tls,
        pairing,
        sites: Mutex::default(),
    };
    let collaboration = Collaboration::open(dir, collaboration_token(dir, &keys)?)
        .await
        .context("Opening collaboration service")?;
    let app = App {
        collaboration,
        maintenance: Arc::new(crate::admin::maintenance::Maintenance::new(
            dir.canonicalize()?,
        )),
        network: Arc::new(network),
        execution: Default::default(),
        accounts: Accounts::new(db.clone(), keys),
        db,
        limits: Arc::new(WriteLimits::default()),
        uploads: Arc::new(tokio::sync::Semaphore::new(3)),
    };
    app.db
        .clean()
        .await
        .map_err(|_| anyhow::anyhow!("Database cleanup failed"))?;
    let mut servers = JoinSet::new();
    let mut handles = Vec::new();
    if let Some(proxy) = app.collaboration.proxy() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, proxy.port)).with_context(|| {
            format!(
                "Cannot bind collaboration proxy on 127.0.0.1:{}",
                proxy.port
            )
        })?;
        let handle = axum_server::Handle::new();
        servers.spawn(listener::serve_proxy(
            listener,
            crate::http::collaboration_proxy(&app),
            handle.clone(),
            proxy.origin.clone(),
        ));
        handles.push(handle);
    }
    for (ip, tls) in std::iter::once((Ipv4Addr::LOCALHOST, None))
        .chain(lan.map(|ip| (ip, app.network.tls.clone())))
    {
        for private in [false, true] {
            let port = port + u16::from(private);
            let listener = TcpListener::bind((ip, port))
                .with_context(|| format!("Cannot bind {ip}:{port}"))?;
            let handle = axum_server::Handle::new();
            servers.spawn(serve(
                listener,
                tls.clone(),
                router(app.clone(), private, ip.is_loopback()),
                handle.clone(),
            ));
            handles.push(handle);
        }
    }
    ash_cloud_sites::resume(&app.db, &app)
        .await
        .context("Restoring published sites")?;
    println!(
        "Local console http://127.0.0.1:{port}/\nShare {}\nPrivate Share {}\nAdmin key file {}",
        app.url(""),
        app.origin(port + 1),
        token_path.display()
    );
    let discovery = lan.map(|ip| {
        tokio::spawn(async move {
            if let Err(error) = discovery::listen(ip, port).await {
                eprintln!(
                    "LAN discovery unavailable ({error}). Enter the HTTPS address in Ash manually."
                );
            }
        })
    });
    let mut recovery = JoinSet::new();
    if matches!(app.collaboration.media_mode(), MediaMode::Always) {
        app.collaboration.start_media().await;
    }
    if matches!(
        app.collaboration.media_mode(),
        MediaMode::Always | MediaMode::OnDemand
    ) {
        let service = app.collaboration.clone();
        recovery.spawn(async move { service.supervise_media().await });
    }
    let running = instance::Running::register(dir, port, lan)?;
    let backups = crate::backup::schedule(dir);
    if app.collaboration.calls_enabled() {
        let service = app.collaboration.clone();
        recovery.spawn(async move { service.recover().await });
    }
    let stopping = running.wait_for_stop();
    let signal = shutdown_signal();
    tokio::pin!(stopping, signal);
    let mut cleanup = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _= &mut signal => break,
            _= &mut stopping => break,
            Some(status)=recovery.join_next()=> {status?; anyhow::bail!("Collaboration worker stopped unexpectedly")},
            Some(status)=servers.join_next()=> {status??; anyhow::bail!("Listener stopped unexpectedly")},
            _=cleanup.tick()=>{if app.db.clean().await.is_err(){eprintln!("Automatic cleanup failed")}
                if app.collaboration.clean_meetings().await.is_err(){eprintln!("Meeting cleanup failed")}}
        }
    }
    recovery.shutdown().await;
    if let Some(task) = backups {
        task.abort();
    }
    if let Some(task) = discovery {
        task.abort();
    }
    for h in handles {
        h.graceful_shutdown(Some(Duration::from_secs(5)))
    }
    while let Some(status) = servers.join_next().await {
        status??
    }
    app.collaboration.shutdown().await;
    Ok(())
}
