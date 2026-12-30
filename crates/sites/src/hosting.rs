use crate::{Error, Result};
use ash_cloud_storage::{Db, Tx};
use std::net::{Ipv4Addr, TcpListener};

/// The server provides TLS and the listener registry. This crate owns port
/// selection and ensures that listener changes follow committed releases.
pub trait Host: Send + 'static {
    fn ip(&self) -> Ipv4Addr;
    fn serving(&self, port: u16) -> bool;
    fn launch(&self, listener: TcpListener, port: u16, name: String);
    fn stop(&self, port: u16);
}

pub(super) fn reserve(tx: &Tx<'_>, ip: Ipv4Addr) -> Result<(u16, TcpListener)> {
    let reserved = tx.reserved_ports()?;
    for port in 18080u16..28080 {
        if !reserved.contains(&port)
            && let Ok(listener) = TcpListener::bind((ip, port))
        {
            return Ok((port, listener));
        }
    }
    Err(Error::NoPorts)
}

pub(super) fn activate(
    tx: &Tx<'_>,
    host: impl Host,
    port: u16,
    name: &str,
    reserved: Option<TcpListener>,
) -> Result<()> {
    if host.serving(port) {
        return Ok(());
    }
    let listener = match reserved {
        Some(socket) => socket,
        None => TcpListener::bind((host.ip(), port)).map_err(|_| Error::PortUnavailable)?,
    };
    let name = name.to_owned();
    tx.on_commit(move || host.launch(listener, port, name));
    Ok(())
}

pub async fn resume(db: &Db, host: &impl Host) -> Result<()> {
    let rows = db.run(|tx| tx.active_sites()).await?;
    for (name, port) in rows {
        let listener = TcpListener::bind((host.ip(), port)).map_err(|source| Error::Restore {
            site: name.clone(),
            port,
            source,
        })?;
        host.launch(listener, port, name);
    }
    Ok(())
}
