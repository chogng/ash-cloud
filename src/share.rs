use crate::{
    ApiError, App, Lifetime, MIB, Result, bearer,
    db::{digest, now},
    valid_token, view,
};
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use regex::Regex;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{LazyLock, Mutex},
};

const WINDOW: i64 = 900_000;
const GONE: ApiError = ApiError(StatusCode::GONE, "Share no longer available");
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[1-9][0-9]{12}-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
    )
    .unwrap()
});

#[derive(Default)]
pub(super) struct WriteLimits(Mutex<HashMap<IpAddr, (i64, u32)>>);
impl WriteLimits {
    fn check(&self, peer: IpAddr) -> Result<()> {
        let minute = now() / 60_000;
        let mut map = self.0.lock().unwrap();
        map.retain(|_, (m, _)| *m == minute);
        let (_, count) = map.entry(peer).or_insert((minute, 0));
        if *count >= 60 {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Share write rate exceeded",
            ));
        }
        *count += 1;
        Ok(())
    }
}

pub(super) fn routes(private: bool) -> Router<App> {
    let mut api = Router::new()
        .route("/health", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            "/v1/shares/{id}",
            get(manage)
                .put(manage)
                .patch(manage)
                .delete(manage)
                .options(preflight),
        );
    if private {
        api = api.route("/v1/read/{id}", get(read).options(preflight))
    }
    let api = api
        .layer(DefaultBodyLimit::max(4 * MIB))
        .layer(middleware::from_fn(protocol))
        .layer(Extension(private));
    if private {
        api
    } else {
        api.route("/s/{id}/", get(home))
            .route("/s/{id}/{slug}/", get(subpage))
    }
}

async fn preflight() -> StatusCode {
    StatusCode::NO_CONTENT
}
async fn protocol(Extension(private): Extension<bool>, req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    for (name, value) in [
        ("x-ash-share-protocol", "1"),
        ("x-ash-cloud-protocol", "1"),
        ("access-control-allow-origin", "*"),
        ("access-control-allow-methods", "GET, PUT, PATCH, DELETE"),
        (
            "access-control-allow-headers",
            "Authorization, Content-Type, If-Match, X-Ash-Share-Reader",
        ),
        (
            "access-control-expose-headers",
            "X-Ash-Share-Protocol, X-Ash-Share-Mode, X-Ash-Cloud-Protocol",
        ),
    ] {
        h.insert(name, value.parse().unwrap());
    }
    if private {
        h.insert("x-ash-share-mode", "private".parse().unwrap());
    }
    response
}

struct Record {
    owner: String,
    reader: Option<String>,
    version: Option<String>,
    kind: Option<String>,
    created: i64,
    expires: Option<i64>,
}
impl Record {
    fn expired(&self, now: i64) -> bool {
        self.version.is_none() || self.expires.is_some_and(|t| t <= now)
    }
    fn metadata(&self, app: &App) -> Json<Value> {
        let mut value =
            json!({"version":self.version,"sharedAt":self.created,"publicOrigin":app.url("")});
        if let Some(ts) = self.expires {
            value["expiresAt"] = json!(ts)
        }
        Json(value)
    }
}

struct Change {
    id: String,
    private: bool,
    method: Method,
    owner: String,
    admin: bool,
    reader: Option<String>,
    matched: Option<String>,
    ttl: Lifetime,
    snapshot: Option<view::Snapshot>,
}
impl Change {
    fn apply(self, tx: &Transaction<'_>, app: &App) -> Result<Response> {
        let time = now();
        let issued = self.id[..13].parse::<i64>().unwrap();
        let deadline = issued + WINDOW;
        let current = tx
            .query_row(
                "SELECT owner,reader,version,kind,created,expires,private FROM shares WHERE id=?1",
                [&self.id],
                |r| {
                    Ok((
                        Record {
                            owner: r.get(0)?,
                            reader: r.get(1)?,
                            version: r.get(2)?,
                            kind: r.get(3)?,
                            created: r.get(4)?,
                            expires: r.get(5)?,
                        },
                        r.get::<_, bool>(6)?,
                    ))
                },
            )
            .optional()?;
        if current.as_ref().is_some_and(|(_, p)| *p != self.private) {
            return Err(ApiError::missing());
        }
        let mut current = current.map(|(r, _)| r);
        if let Some(record) = &current
            && record.owner != self.owner
            && !(self.admin && !self.private && self.method != Method::PUT)
        {
            return Err(ApiError(StatusCode::FORBIDDEN, "Not the owner"));
        }
        if self.method == Method::GET {
            return current
                .filter(|r| !r.expired(time))
                .map(|r| r.metadata(app).into_response())
                .ok_or(ApiError::missing());
        }
        if issued > time + 300_000 || (current.is_none() && time >= deadline) {
            return if self.method == Method::DELETE {
                Ok(StatusCode::NO_CONTENT.into_response())
            } else {
                Err(GONE)
            };
        }
        if self.method == Method::DELETE {
            tx.execute(
                "INSERT INTO shares(id,private,owner,created,deadline)
                VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE
                SET reader=NULL,version=NULL,kind=NULL,title=NULL,content=NULL,expires=NULL",
                params![self.id, self.private, self.owner, time, deadline],
            )?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if current.as_ref().is_some_and(|r| r.expired(time)) {
            return Err(GONE);
        }
        let expires = self.ttl.deadline(time)?;
        if self.method == Method::PATCH {
            let record = current.as_mut().ok_or(GONE)?;
            if self.matched != record.version {
                return Err(ApiError::conflict());
            }
            if self.ttl.ttl.is_none() {
                return Err(ApiError::bad("Missing ttl"));
            }
            tx.execute(
                "UPDATE shares SET expires=?1 WHERE id=?2",
                params![expires, self.id],
            )?;
            record.expires = expires;
            return Ok(record.metadata(app).into_response());
        }
        let snapshot = self.snapshot.ok_or(ApiError::bad("Missing payload"))?;
        let version = Some(digest(&snapshot.bytes));
        if let Some(record) = &current {
            if record.version == version && record.reader == self.reader {
                return Ok(record.metadata(app).into_response());
            }
            if record.kind.as_deref() != Some("pages") || snapshot.kind != "pages" {
                return Err(ApiError::conflict());
            }
        }
        if self.matched != current.as_ref().and_then(|r| r.version.clone()) {
            return Err(ApiError::conflict());
        }
        // Bound untrusted LAN snapshot storage independently of admin uploads.
        let used: i64 = tx.query_row(
            "SELECT coalesce(sum(length(content)),0) FROM shares WHERE id!=?1",
            [&self.id],
            |r| r.get(0),
        )?;
        if used + snapshot.bytes.len() as i64 > 512 * 1024 * 1024 {
            return Err(ApiError(
                StatusCode::INSUFFICIENT_STORAGE,
                "Share storage full",
            ));
        }
        let next = Record {
            owner: self.owner,
            reader: self.reader,
            version,
            kind: Some(snapshot.kind.to_string()),
            created: current.as_ref().map_or(time, |r| r.created),
            expires: current.as_ref().map_or(expires, |r| r.expires),
        };
        tx.execute("INSERT INTO shares(id,private,owner,reader,version,created,expires,deadline,kind,title,content)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
            ON CONFLICT(id) DO UPDATE SET version=excluded.version,content=excluded.content,title=excluded.title",
            params![self.id,self.private,next.owner,next.reader,next.version,next.created,next.expires,
                deadline,snapshot.kind,snapshot.title,snapshot.bytes])?;
        let status = if current.is_some() {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        };
        Ok((status, next.metadata(app)).into_response())
    }
}

async fn manage(
    State(app): State<App>,
    Extension(private): Extension<bool>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(ttl): Query<Lifetime>,
    request: Request,
) -> Result<Response> {
    if !ID.is_match(&id) {
        return Err(ApiError::missing());
    }
    let headers = request.headers();
    let method = if request.method() == Method::HEAD {
        Method::GET
    } else {
        request.method().clone()
    };
    let owner = bearer(headers)?;
    let admin = app.admin(headers);
    if method != Method::GET && !admin {
        app.limits.check(peer.ip())?;
    }
    let reader = if method == Method::PUT {
        match (private, headers.get("x-ash-share-reader")) {
            (false, None) => None,
            (true, Some(v)) if v.to_str().is_ok_and(|v| valid_token(v) && v != owner) => {
                Some(digest(v.as_bytes()))
            }
            _ => return Err(ApiError::bad("Invalid read credential")),
        }
    } else {
        None
    };
    let matched = headers
        .get(header::IF_MATCH)
        .map(|v| v.to_str().unwrap_or("").to_owned());
    let media = headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_owned();
    let owner = digest(owner);
    let snapshot = if method == Method::PUT {
        let body = Bytes::from_request(request, &app)
            .await
            .map_err(|e| ApiError(e.status(), "Cannot read snapshot"))?;
        Some(
            tokio::task::spawn_blocking(move || view::parse(&media, &body, private))
                .await
                .map_err(|_| ApiError::internal())??,
        )
    } else {
        None
    };
    let change = Change {
        id,
        method,
        private,
        owner,
        admin,
        reader,
        matched,
        ttl,
        snapshot,
    };
    app.db.clone().run(move |tx| change.apply(tx, &app)).await
}

async fn read(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let reader = digest(bearer(&headers)?);
    app.db
        .run(move |tx| {
            let bytes: Vec<u8> = tx.query_row(
                "SELECT content FROM shares WHERE id=?1 AND reader=?2 AND private=1
             AND version IS NOT NULL AND (expires IS NULL OR expires>?3)",
                params![id, reader, now()],
                |r| r.get(0),
            )?;
            Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
        })
        .await
}

async fn home(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    serve_page(app, id, "index.html".into(), headers).await
}
async fn subpage(
    State(app): State<App>,
    Path((id, slug)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response> {
    serve_page(app, id, format!("{slug}/index.html"), headers).await
}
async fn serve_page(app: App, id: String, path: String, headers: HeaderMap) -> Result<Response> {
    let (kind, bytes) =
        app.db
            .run(move |tx| {
                Ok(tx.query_row(
            "SELECT kind,content FROM shares WHERE id=?1 AND private=0 AND version IS NOT NULL
             AND (expires IS NULL OR expires>?2)",
            params![id,now()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))
        )?)
            })
            .await?;
    tokio::task::spawn_blocking(move || view::page(&kind, bytes, &path, &headers))
        .await
        .map_err(|_| ApiError::internal())?
}

pub(super) async fn list(State(app): State<App>) -> Result<Json<Vec<Value>>> {
    let base = app.url("/s/");
    app.db
        .run(move |tx| {
            let mut st = tx.prepare(
                "SELECT id,title,kind,created,expires,version FROM shares
             WHERE private=0 AND version IS NOT NULL AND (expires IS NULL OR expires>?1)
             ORDER BY created DESC",
            )?;
            let rows = st.query_map([now()], |r| {
                let id: String = r.get(0)?;
                Ok(json!({
                    "id":id, "url":format!("{base}{id}/"), "title":r.get::<_,String>(1)?,
                    "kind":r.get::<_,String>(2)?, "sharedAt":r.get::<_,i64>(3)?,
                    "expiresAt":r.get::<_,Option<i64>>(4)?, "version":r.get::<_,String>(5)?
                }))
            })?;
            Ok(Json(rows.collect::<rusqlite::Result<_>>()?))
        })
        .await
}
