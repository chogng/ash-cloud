//! Use the existing out-of-band pairing proof. Never put a bearer or pairing
//! code in an argument, URL, redirect, proxy request or debug representation.
use anyhow::{Context, Result, bail, ensure};
use ash_cloud_protocol::{
    PairingInvite,
    execution::{Directory, FRAME},
};
use ash_secrets::{FileSecretStore, SecretKey, SecretStore, SecretValue};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, redirect::Policy};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{net::SocketAddrV4, path::Path, sync::Arc, time::Duration};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const CONNECT: Duration = Duration::from_secs(12);
pub(super) const IDLE: Duration = Duration::from_secs(75);

#[derive(Serialize, Deserialize)]
pub struct Connection {
    addr: SocketAddrV4,
    ca: String,
    token: String,
    id: String,
}

fn store(dir: &Path) -> Result<(FileSecretStore, SecretKey)> {
    Ok((
        FileSecretStore::open(dir.join("device"))?,
        SecretKey::new("cloud-device-v1")?,
    ))
}

fn client() -> reqwest::ClientBuilder {
    Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(CONNECT)
        .tls_built_in_root_certs(false)
}

async fn json<T: DeserializeOwned>(mut response: Response, limit: usize) -> Result<T> {
    match response.status().as_u16() {
        200 => {}
        401 => {
            response
                .error_for_status_ref()
                .context("Device credential or invitation is no longer valid")?;
        }
        409 => bail!("Device name already exists in this account. Revoke it or use a new name."),
        code => bail!("Cloud rejected the request (HTTP {code})"),
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= limit,
            "Oversized Cloud response"
        );
        data.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&data)?)
}

impl Connection {
    pub async fn pair(dir: &Path, origin: &str) -> Result<Self> {
        let (store, key) = store(dir)?;
        ensure!(
            store.load(&key)?.is_none(),
            "Already connected. Use device disconnect before switching accounts."
        );
        eprintln!("Enter the single-use device code for {origin}");
        let mut code = String::new();
        std::io::stdin().read_line(&mut code)?;
        let saved = Self::enroll(origin, &code).await?;
        store.store(&key, &SecretValue::new(serde_json::to_vec(&saved)?))?;
        Ok(saved)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.addr.ip().is_private()
                && ash_cloud_auth::valid_token(&self.token)
                && self.id.len() == 32
                && self.id.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid device credential"
        );
        Ok(())
    }

    pub async fn enroll(origin: &str, code: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Challenge {
            ca: String,
            proof: String,
        }
        #[derive(Deserialize)]
        struct Grant {
            token: String,
            #[serde(rename = "deviceId")]
            id: String,
        }
        let origin = origin.strip_suffix('/').unwrap_or(origin);
        let addr: SocketAddrV4 = origin
            .strip_prefix("https://")
            .context("Use the HTTPS address shown by ash-cloud pair")?
            .parse()?;
        let code = code
            .trim()
            .replace('-', "")
            .to_ascii_uppercase()
            .replace('O', "0")
            .replace(['I', 'L'], "1");
        let invite = PairingInvite::new(*addr.ip(), addr.port(), &code)
            .context("Invalid LAN address or device code")?;
        ensure!(invite.origin() == origin, "Use the exact LAN HTTPS address");
        // Anonymous, single-use client. A fresh handshake using only the
        // authenticated installation CA is mandatory before sending the code.
        let response = client()
            .danger_accept_invalid_certs(true)
            .tls_info(true)
            .build()?
            .get(format!("{origin}/v1/pair"))
            .send()
            .await?;
        let cert = response
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .and_then(|t| t.peer_certificate())
            .context("Missing TLS peer")?;
        let leaf = ash_cloud_storage::digest(cert);
        let challenge: Challenge = json(response, 16384).await?;
        ensure!(
            ash_cloud_auth::verify_challenge(&code, origin, &leaf, &challenge.ca, &challenge.proof),
            "Pairing proof failed. Check the server and the device code."
        );
        let response = client()
            .add_root_certificate(reqwest::Certificate::from_pem(challenge.ca.as_bytes())?)
            .build()?
            .post(format!("{origin}/v1/pair/device"))
            .json(&serde_json::json!({"code":code}))
            .send()
            .await?;
        let grant: Grant = json(response, 16384).await?;
        ensure!(
            ash_cloud_auth::valid_token(&grant.token),
            "Invalid device grant"
        );
        let saved = Self {
            addr,
            ca: challenge.ca,
            token: grant.token,
            id: grant.id,
        };
        saved.validate()?;
        Ok(saved)
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let (store, key) = store(dir)?;
        let saved = store
            .load(&key)?
            .context("Connect first using ash-cloud device connect https://ADDRESS:PORT")?;
        let conn: Self = serde_json::from_slice(saved.expose())?;
        conn.validate()?;
        Ok(conn)
    }

    pub async fn disconnect(&self, dir: &Path) -> Result<()> {
        self.revoke().await?;
        Self::forget(dir)
    }

    pub async fn revoke(&self) -> Result<()> {
        let response = self
            .https()?
            .delete(format!("https://{}/v1/execution/device", self.addr))
            .bearer_auth(&self.token)
            .send()
            .await?;
        ensure!(
            matches!(response.status().as_u16(), 204 | 401),
            "Device revocation failed"
        );
        Ok(())
    }

    pub fn forget(dir: &Path) -> Result<()> {
        let (store, key) = store(dir)?;
        store.delete(&key)?;
        Ok(())
    }

    fn https(&self) -> Result<Client> {
        Ok(client()
            .add_root_certificate(reqwest::Certificate::from_pem(self.ca.as_bytes())?)
            .build()?)
    }

    pub fn unauthorized(error: &anyhow::Error) -> bool {
        error
            .downcast_ref::<reqwest::Error>()
            .and_then(reqwest::Error::status)
            == Some(reqwest::StatusCode::UNAUTHORIZED)
    }

    pub async fn directory(&self) -> Result<Directory> {
        let response = self
            .https()?
            .get(format!("https://{}/v1/execution/devices", self.addr))
            .bearer_auth(&self.token)
            .send()
            .await?;
        let list: Directory = json(response, 1024 * 1024).await?;
        ensure!(list.me.id == self.id, "Cloud device identity changed");
        Ok(list)
    }

    pub async fn socket(&self, endpoint: &str) -> Result<Socket> {
        let mut request =
            format!("wss://{}/v1/execution/{endpoint}", self.addr).into_client_request()?;
        let mut token = format!("Bearer {}", self.token).parse::<reqwest::header::HeaderValue>()?;
        token.set_sensitive(true);
        request.headers_mut().insert("authorization", token);
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(self.ca.as_bytes())?)?;
        let tls = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let config = WebSocketConfig::default()
            .max_message_size(Some(FRAME))
            .max_frame_size(Some(FRAME));
        // One connection to the exact paired address, no WebSocket redirects.
        timeout(CONNECT, async {
            let stream = TcpStream::connect(self.addr).await?;
            stream.set_nodelay(true)?;
            let result = client_async_tls_with_config(
                request,
                stream,
                Some(config),
                Some(Connector::Rustls(Arc::new(tls))),
            )
            .await;
            match result {
                Ok((socket, _)) => Ok(socket),
                Err(tokio_tungstenite::tungstenite::Error::Http(r)) => {
                    bail!("Device connection rejected (HTTP {})", r.status())
                }
                Err(e) => Err(e.into()),
            }
        })
        .await?
    }
}

pub async fn send(socket: &mut Socket, message: Message) -> Result<()> {
    timeout(IDLE, socket.send(message)).await??;
    Ok(())
}

pub async fn next(socket: &mut Socket) -> Result<Message> {
    loop {
        match timeout(IDLE, socket.next())
            .await?
            .context("Cloud disconnected")??
        {
            Message::Ping(_) => timeout(IDLE, socket.flush()).await??,
            Message::Pong(_) => {}
            Message::Close(_) => bail!("Cloud ended the session"),
            data => return Ok(data),
        }
    }
}
