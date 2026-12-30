use axum::{
    Router,
    extract::{ConnectInfo, Request},
    http::StatusCode,
    middleware::{self, Next},
    response::IntoResponse,
};
use axum_server::tls_rustls::RustlsConfig;
use std::net::{SocketAddr, TcpListener};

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
