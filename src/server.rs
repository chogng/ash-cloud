use crate::{App, Db, RustlsConfig, router, share, sites, valid_token};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{ConnectInfo, Request},
    http::StatusCode,
    middleware::{self, Next},
    response::IntoResponse,
};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use time::OffsetDateTime;
use tokio::task::JoinSet;

pub(crate) struct Network {
    pub ip: Ipv4Addr,
    pub port: u16,
    pub tls: Option<RustlsConfig>,
    pub sites: Mutex<HashMap<u16, axum_server::Handle<SocketAddr>>>,
}

fn write_key(path: &Path, body: &str) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(body.as_bytes())?;
    Ok(())
}

// A persistent, installation-specific trust root. Never modify a system trust store.
async fn local_tls(dir: &Path, ip: Ipv4Addr) -> Result<RustlsConfig> {
    let ca_path = dir.join("ash-cloud-ca.crt");
    let key_path = dir.join("ca.key");
    let key = if key_path.exists() {
        KeyPair::from_pem(&fs::read_to_string(&key_path)?)?
    } else {
        ensure!(!ca_path.exists(), "CA key missing, restore it from backup");
        let key = KeyPair::generate()?;
        write_key(&key_path, &key.serialize_pem())?;
        key
    };
    let mut root = CertificateParams::default();
    root.distinguished_name = DistinguishedName::new();
    root.distinguished_name.push(
        DnType::CommonName,
        format!(
            "Ash Cloud Local CA {}",
            &crate::db::digest(key.public_key_pem())[..10]
        ),
    );
    root.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    if !ca_path.exists() {
        fs::write(&ca_path, root.self_signed(&key)?.pem())?;
    }
    let issuer = Issuer::new(root, key);
    let mut leaf = CertificateParams::new(vec![ip.to_string()])?;
    leaf.distinguished_name = DistinguishedName::new();
    leaf.distinguished_name
        .push(DnType::CommonName, "Ash Cloud");
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.use_authority_key_identifier_extension = true;
    leaf.not_before = OffsetDateTime::now_utc() - time::Duration::days(1);
    leaf.not_after = OffsetDateTime::now_utc() + time::Duration::days(365);
    let key = KeyPair::generate()?;
    let cert = leaf.signed_by(&key, &issuer)?;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    Ok(RustlsConfig::from_der(vec![cert.der().to_vec()], key.serialize_der()).await?)
}

pub(crate) async fn serve(
    listener: TcpListener,
    tls: Option<RustlsConfig>,
    router: Router,
    handle: axum_server::Handle<SocketAddr>,
) -> std::io::Result<()> {
    let addr = listener.local_addr()?;
    let router = router.layer(middleware::from_fn(
        move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next| async move {
            let host = req
                .uri()
                .authority()
                .map(|v| v.as_str())
                .or_else(|| req.headers().get("host").and_then(|v| v.to_str().ok()));
            let valid = host == Some(&addr.to_string())
                || (addr.ip().is_loopback() && host == Some(&format!("localhost:{}", addr.port())));
            let local =
                matches!(peer.ip(),std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback());
            if !valid || !local {
                return StatusCode::FORBIDDEN.into_response();
            }
            next.run(req).await
        },
    ));
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    listener.set_nonblocking(true)?;
    if let Some(tls) = tls {
        axum_server::from_tcp_rustls(listener, tls)?
            .handle(handle)
            .serve(service)
            .await
    } else {
        axum_server::from_tcp(listener)?
            .handle(handle)
            .serve(service)
            .await
    }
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
    crate::control::prepare(dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("cloud.lock"))?;
    lock.try_lock().context("Data directory in use")?;
    let token_path = dir.join("admin.token");
    if !token_path.exists() {
        write_key(&token_path, &hex::encode(rand::random::<[u8; 32]>()))?
    }
    let token = fs::read_to_string(&token_path)?.trim().to_owned();
    ensure!(valid_token(&token), "Invalid admin token");
    let db = Db::open(&dir.join("cloud.sqlite3"))?;
    let tls = if let Some(ip) = lan {
        Some(local_tls(dir, ip).await?)
    } else {
        None
    };
    let network = Network {
        ip: lan.unwrap_or(Ipv4Addr::LOCALHOST),
        port,
        tls,
        sites: Mutex::default(),
    };
    let app = App {
        network: Arc::new(network),
        token: token.into(),
        db,
        limits: Arc::new(share::WriteLimits::default()),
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
                router(app.clone(), private),
                handle.clone(),
            ));
            handles.push(handle);
        }
    }
    sites::resume(&app)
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
            if let Err(error) = crate::discovery::listen(ip, port).await {
                eprintln!(
                    "LAN discovery unavailable ({error}). Enter the HTTPS address in Ash manually."
                );
            }
        })
    });
    let running = crate::control::Running::register(dir, port, lan)?;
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
