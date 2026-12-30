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
    serve_inner(listener, tls, router, handle, None).await
}

pub(super) async fn serve_proxy(
    listener: TcpListener,
    router: Router,
    handle: axum_server::Handle<SocketAddr>,
    origin: String,
) -> std::io::Result<()> {
    serve_inner(listener, None, router, handle, Some(origin)).await
}

async fn serve_inner(
    listener: TcpListener,
    tls: Option<RustlsConfig>,
    router: Router,
    handle: axum_server::Handle<SocketAddr>,
    proxy_origin: Option<String>,
) -> std::io::Result<()> {
    let addr = listener.local_addr()?;
    let router = router.layer(middleware::from_fn(
        move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next| {
            let host = req.uri().authority().map(|v| v.as_str())
                .or_else(|| req.headers().get("host").and_then(|v| v.to_str().ok()));
            let allowed = if let Some(origin) = &proxy_origin {
                addr.ip().is_loopback() && peer.ip().is_loopback()
                    && host == origin.strip_prefix("https://")
                    && req.headers().get("x-forwarded-proto").is_some_and(|v| v == "https")
            } else {
                let valid = host == Some(&addr.to_string())
                    || (addr.ip().is_loopback() && host == Some(&format!("localhost:{}", addr.port())));
                valid && matches!(peer.ip(),std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback())
            };
            async move {
                if !allowed {
                    return StatusCode::FORBIDDEN.into_response();
                }
                next.run(req).await
            }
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
