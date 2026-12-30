mod discovery;
pub mod instance;
mod listener;
mod tls;
pub(crate) use listener::serve;

use crate::{App, Db, http::router};
use anyhow::{Context, Result, ensure};
use ash_cloud_accounts::Accounts;
use ash_cloud_auth::{Credentials, Pairing, new_token};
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
    let app = App {
        maintenance: Arc::new(crate::admin::maintenance::Maintenance::new(
            dir.canonicalize()?,
        )),
        network: Arc::new(network),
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
    let running = instance::Running::register(dir, port, lan)?;
    let backups = crate::backup::schedule(dir);
    let stopping = running.wait_for_stop();
    let signal = shutdown_signal();
    tokio::pin!(stopping, signal);
    let mut cleanup = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _= &mut signal => break,
            _= &mut stopping => break,
            Some(status)=servers.join_next()=> {status??; anyhow::bail!("Listener stopped unexpectedly")},
            _=cleanup.tick()=>{if app.db.clean().await.is_err(){eprintln!("Automatic cleanup failed")}}
        }
    }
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
    Ok(())
}
