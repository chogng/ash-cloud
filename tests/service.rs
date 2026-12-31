#[path = "service/collaboration.rs"]
mod collaboration;

use reqwest::blocking::{
    Client, RequestBuilder, Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};
use std::{
    fs,
    net::TcpListener,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

// The restart test must reclaim its published port before another loopback
// installation can allocate that same port to a different site.
static LOOPBACK_SITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Do not let one test spawn a server while another has a temporary
// probe socket open. A child inheriting it prevents the real bind.
static PROBE_OR_SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Reserve distinct candidates in this test process. Stay outside the site's
// 18080..28080 range and the usual ephemeral range used by HTTP clients.
fn next_port_pair() -> u16 {
    let _probe = PROBE_OR_SPAWN.lock().unwrap();
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let base = 64 * (std::process::id() % 125) as u16;
    for _ in 0..4000 {
        let offset = NEXT.fetch_add(2, std::sync::atomic::Ordering::Relaxed);
        let port = 10000 + (base + offset % 8000) % 8000;
        if TcpListener::bind(("127.0.0.1", port)).is_ok()
            && TcpListener::bind(("127.0.0.1", port + 1)).is_ok()
        {
            return port;
        }
    }
    panic!("No free test ports");
}

struct Host {
    child: Child,
    dir: tempfile::TempDir,
    client: Client,
    port: u16,
    token: String,
    lan: Option<String>,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Host {
    fn start() -> Self {
        Self::bind(None)
    }
    fn bind(lan: Option<String>) -> Self {
        Self::in_dir(lan, tempfile::tempdir().unwrap())
    }
    fn in_dir(lan: Option<String>, tmp: tempfile::TempDir) -> Self {
        // The test client runs outside the CLI process that initializes rustls.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let port = next_port_pair();
        let mut host = Self {
            child: Self::launch(tmp.path(), port, &lan),
            lan,
            dir: tmp,
            port,
            token: String::new(),
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
        };
        host.ready();
        host.token = fs::read_to_string(host.dir.path().join("admin.token")).unwrap();
        host
    }
    fn launch(dir: &std::path::Path, port: u16, lan: &Option<String>) -> Child {
        let _spawn = PROBE_OR_SPAWN.lock().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ash-cloud"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ASH_LIVEKIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.env_remove("ASH_COLLABORATION_BEARER_TOKEN")
            .env("ASH_COLLABORATION_ALLOWED_ORIGIN", "https://editor.example")
            .env_remove("ASH_CLOUD_LAN")
            .env_remove("ASH_CLOUD_BACKUP_DIR");
        if let Some(ip) = lan {
            cmd.env("ASH_CLOUD_LAN", ip);
        }
        cmd.arg("start")
            .arg("--data-dir")
            .arg(dir)
            .arg("--port")
            .arg(port.to_string())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }
    fn ready(&mut self) {
        for _ in 0..200 {
            assert!(self.child.try_wait().unwrap().is_none());
            // HTTP health can answer before the server has restored site
            // listeners. The old process may also have left its state file.
            if ash_cloud_server::instance::Instance::read(self.dir.path())
                .is_ok_and(|instance| instance.pid == self.child.id())
                && self
                    .client
                    .get(self.url("/health"))
                    .send()
                    .is_ok_and(|r| r.status() == 204)
            {
                return;
            }
            sleep(Duration::from_millis(25));
        }
        panic!("Listener did not start")
    }
    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = Self::launch(self.dir.path(), self.port, &self.lan);
        self.ready();
        assert_eq!(
            fs::read_to_string(self.dir.path().join("admin.token")).unwrap(),
            self.token
        );
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
    fn admin(&self, method: &str, path: &str) -> RequestBuilder {
        self.client
            .request(method.parse().unwrap(), self.url(path))
            .bearer_auth(&self.token)
    }
    fn deploy(&self, text: &str) -> RequestBuilder {
        self.admin("PUT", "/v1/sites/app?spa=true").multipart(
            Form::new()
                .percent_encode_noop()
                .text("index.html", text.to_string())
                .text("assets/app.js", "hello"),
        )
    }
}
fn check(request: RequestBuilder, expected: u16) -> Response {
    let result = request.send().unwrap();
    assert_eq!(result.status(), expected, "{}", result.text().unwrap());
    result
}
fn data(request: RequestBuilder, expected: u16) -> Value {
    check(request, expected).json().unwrap()
}
fn share_id() -> String {
    format!(
        "{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
        Uuid::new_v4()
    )
}
fn chat() -> Value {
    json!({"version":1,"title":"<Demo>","messages":[{"role":"assistant","text":"**hello** <script>hi</script> ![alt](https://invalid.test/x) [unsafe](file:///tmp/demo)"}]})
}
fn upload(client: &Client, url: &str, owner: &str) -> RequestBuilder {
    client
        .put(url)
        .bearer_auth(owner)
        .body(chat().to_string())
        .header("content-type", "application/vnd.ash.chat+json")
}

#[test]
fn share_renders_safe_chat_and_preserves_retry_and_revocation() {
    let mut host = Host::start();
    let id = share_id();
    let url = host.url(&format!("/v1/shares/{id}"));
    let public = host.url(&format!("/s/{id}/"));
    let owner = "1".repeat(64);
    let other = "2".repeat(64);
    check(host.client.get(&url), 401);
    let meta = data(upload(&host.client, &url, &owner), 201);
    assert_eq!(meta, data(upload(&host.client, &url, &owner), 200));
    let response = check(
        host.client.get(&public).header("accept-language", "zh-CN"),
        200,
    );
    assert!(
        response.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );
    let text = response.text().unwrap();
    assert!(
        text.contains("由 Ash 分享的只读聊天")
            && text.contains("<strong>hello</strong>")
            && text.contains("&lt;Demo&gt;")
    );
    for pattern in ["<script>", "<img", "file:///", "Bearer "] {
        assert!(!text.contains(pattern))
    }
    check(host.client.delete(&url).bearer_auth(&other), 403);
    check(
        host.client
            .patch(&url)
            .bearer_auth(&owner)
            .query(&[("ttl", 0)]),
        409,
    );
    let patched = data(
        host.client
            .patch(&url)
            .bearer_auth(&owner)
            .header("if-match", meta["version"].as_str().unwrap())
            .query(&[("ttl", 0)]),
        200,
    );
    assert!(patched.get("expiresAt").is_none());
    host.restart();
    check(host.client.get(&public), 200);
    check(host.client.delete(&url).bearer_auth(&owner), 204);
    check(host.client.get(&public), 404);
    check(upload(&host.client, &url, &owner), 410);
    let pending = host.url(&format!("/v1/shares/{}", share_id()));
    check(host.client.delete(&pending).bearer_auth(&owner), 204);
    check(upload(&host.client, &pending, &owner), 410);
}

#[test]
fn private_transcript_has_distinct_owner_and_reader() {
    let host = Host::start();
    let private = format!("http://127.0.0.1:{}", host.port + 1);
    let id = share_id();
    let url = format!("{private}/v1/shares/{id}");
    let read = format!("{private}/v1/read/{id}");
    let owner = "a".repeat(64);
    let reader = "b".repeat(64);
    assert_eq!(
        check(host.client.get(format!("{private}/health")), 204).headers()["X-Ash-Share-Mode"],
        "private"
    );
    check(upload(&host.client, &url, &owner), 400);
    check(
        upload(&host.client, &url, &owner).header("x-ash-share-reader", &owner),
        400,
    );
    check(
        upload(&host.client, &url, &owner).header("x-ash-share-reader", &reader),
        201,
    );
    check(host.client.get(&read).bearer_auth(&owner), 404);
    check(host.client.get(host.url(&format!("/s/{id}/"))), 404);
    check(host.client.get(format!("{private}/s/{id}/")), 404);
    assert_eq!(data(host.admin("GET", "/v1/shares"), 200), json!([]));
    assert_eq!(
        data(host.client.get(&read).bearer_auth(&reader), 200),
        chat()
    );
    check(host.client.delete(&url).bearer_auth(&reader), 403);
    check(host.client.delete(&url).bearer_auth(&owner), 204);
    check(host.client.get(&read).bearer_auth(&reader), 404);
}

#[test]
fn files_are_private_and_links_can_expire_rotate_and_revoke() {
    let mut host = Host::start();
    check(host.client.get(host.url("/v1/files")), 401);
    let form = Form::new()
        .percent_encode_noop()
        .part("file", Part::bytes(vec![1, 2, 3]).file_name("验收.html"));
    let file = data(host.admin("POST", "/v1/files").multipart(form), 201);
    let path = format!("/v1/files/{}", file["id"].as_str().unwrap());
    let link = format!("{path}/link");
    check(host.client.get(host.url(&path)), 401);
    let create = |h: &Host, ttl: u32| {
        data(h.admin("POST", &link).query(&[("ttl", ttl)]), 200)["url"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let url = create(&host, 0);
    host.restart();
    let res = check(host.client.get(&url), 200);
    assert_eq!(res.headers()["content-type"], "application/octet-stream");
    assert!(
        res.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );
    assert_eq!(res.bytes().unwrap().as_ref(), [1, 2, 3]);
    let newer = create(&host, 1);
    check(host.client.get(&url), 404);
    sleep(Duration::from_millis(1100));
    check(host.client.get(&newer), 404);
    let third = create(&host, 0);
    check(host.admin("DELETE", &link), 204);
    check(host.client.get(&third), 404);
    check(host.admin("GET", &path), 200);
    check(host.admin("DELETE", &path), 204);
    check(host.admin("GET", &path), 404);
}

#[test]
fn sites_commit_atomically_recover_and_rollback() {
    let _sites = LOOPBACK_SITES.lock().unwrap();
    let mut host = Host::start();
    check(host.client.put(host.url("/v1/sites/app")), 401);
    let first = data(host.deploy("first"), 201);
    let url = first["url"].as_str().unwrap();
    assert!(!url.starts_with(&host.url("")));
    let page = |h: &Host| check(h.client.get(url), 200).text().unwrap();
    assert_eq!(page(&host), "first");
    check(host.client.get(format!("{url}v1/info")), 404);
    check(host.client.get(format!("{url}assets/app.js")), 200);
    check(host.client.get(format!("{url}missing.js")), 404);
    check(
        host.client
            .get(format!("{url}route"))
            .header("Accept", "text/html"),
        200,
    );
    check(
        host.admin("PUT", "/v1/sites/app").multipart(
            Form::new()
                .percent_encode_noop()
                .text("index.html", "bad")
                .text("../tmp", "x"),
        ),
        400,
    );
    check(host.deploy("stale").header("If-Match", "0"), 409);
    assert_eq!(page(&host), "first");
    let second = data(host.deploy("second").header("If-Match", "1"), 201);
    assert_eq!(second["storedBytes"], 6);
    assert_eq!(second["url"], first["url"]);
    host.restart();
    assert_eq!(page(&host), "second");
    check(host.admin("POST", "/v1/sites/app/rollback/1"), 200);
    assert_eq!(page(&host), "first");
    check(host.admin("POST", "/v1/sites/app/unpublish"), 204);
    check(host.client.get(url), 404);
    check(host.admin("POST", "/v1/sites/app/rollback/2"), 200);
    assert_eq!(page(&host), "second");
    check(host.admin("DELETE", "/v1/sites/app"), 204);
    assert_eq!(data(host.admin("GET", "/v1/sites"), 200), json!([]));
}

#[test]
#[ignore = "requires an explicit, assigned ASH_CLOUD_TEST_LAN address"]
fn lan_https_uses_one_persistent_trust_root() {
    let ip = std::env::var("ASH_CLOUD_TEST_LAN").unwrap();
    let mut host = Host::bind(Some(ip.clone()));
    let base = format!("https://{ip}:{}", host.port);
    let pem = fs::read(host.dir.path().join("ash-cloud-ca.crt")).unwrap();
    let client = Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_pem(&pem).unwrap())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    check(client.get(format!("{base}/health")), 204);
    check(
        client.get(format!("https://{ip}:{}/health", host.port + 1)),
        204,
    );
    check(client.get(format!("{base}/v1/files")), 401);
    let info = data(
        client
            .get(format!("{base}/v1/info"))
            .bearer_auth(&host.token),
        200,
    );
    assert_eq!(info["origin"], base);
    check(
        client
            .get(format!("{base}/v1/admin/collaboration/channels"))
            .bearer_auth(&host.token),
        404,
    );
    let bootstrap = fs::read_to_string(host.dir.path().join("collaboration.token")).unwrap();
    check(
        client
            .post(format!("{base}/v1/channels/create"))
            .bearer_auth(&bootstrap)
            .json(&json!({"name":"LAN","memberName":"Alice","credential":"a".repeat(64)})),
        200,
    );
    check(
        client.get(format!("https://{ip}:{}/v1/channels/read", host.port + 1)),
        404,
    );
    let execution = format!("{base}/v1/execution/devices");
    check(client.get(&execution).bearer_auth(&host.token), 401);
    check(host.client.get(host.url("/v1/execution/devices")), 404);
    check(
        client.get(format!(
            "https://{ip}:{}/v1/execution/devices",
            host.port + 1
        )),
        404,
    );
    check(
        client
            .post(format!("{base}/v1/pair/device-code"))
            .bearer_auth(&host.token)
            .json(&json!({"account":"team","name":"mac"})),
        404,
    );
    let enroll = |account: &str, name: &str| {
        let issue = data(
            host.admin("POST", "/v1/pair/device-code")
                .json(&json!({"account":account,"name":name})),
            200,
        );
        let code = issue["code"].as_str().unwrap().replace('-', "");
        data(
            client
                .post(format!("{base}/v1/pair/device"))
                .json(&json!({"code":code})),
            200,
        )
    };
    let grant = enroll("team", "mac");
    let token = grant["token"].as_str().unwrap();
    check(
        client.get(format!("{base}/v1/files")).bearer_auth(token),
        401,
    );
    check(
        client
            .get(&execution)
            .bearer_auth(token)
            .header("Origin", &base),
        403,
    );
    let devices = data(client.get(&execution).bearer_auth(token), 200);
    assert_eq!(devices["me"]["account"], "team");
    assert_eq!(devices["me"]["name"], "mac");
    // Bypass CLI discovery to check enforcement at WebSocket upgrade time.
    let target = enroll("team", "windows");
    let other = enroll("other", "windows");
    let upgrade = |path: &str, peer: &Value| {
        let id = peer["deviceId"].as_str().unwrap();
        client
            .get(format!(
                "{base}/v1/execution/{path}/{id}?os=macos&version=2"
            ))
            .version(reqwest::Version::HTTP_11)
            .bearer_auth(token)
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header("Sec-WebSocket-Version", "13")
    };
    check(upgrade("run", &target), 403);
    check(upgrade("run", &other), 404);
    check(upgrade("serve", &other), 404);
    check(upgrade("serve", &grant), 404);
    let site = data(host.deploy("LAN site"), 201);
    let address = site["url"].as_str().unwrap();
    assert!(address.starts_with(&format!("https://{ip}:")));
    assert_eq!(check(client.get(address), 200).text().unwrap(), "LAN site");
    let id = share_id();
    let meta = data(
        upload(&client, &format!("{base}/v1/shares/{id}"), &"3".repeat(64)),
        201,
    );
    assert_eq!(meta["publicOrigin"], base);
    check(client.get(format!("{base}/s/{id}/")), 200);
    let form = Form::new().part("file", Part::text("hello").file_name("hello.txt"));
    let file = data(
        client
            .post(format!("{base}/v1/files"))
            .bearer_auth(&host.token)
            .multipart(form),
        201,
    );
    let path = format!("{base}/v1/files/{}/link", file["id"].as_str().unwrap());
    let link = data(client.post(&path).bearer_auth(&host.token), 200);
    let file_url = link["url"].as_str().unwrap();
    assert_eq!(check(client.get(file_url), 200).text().unwrap(), "hello");
    host.restart();
    check(client.get(address), 200);
    check(client.delete(&path).bearer_auth(&host.token), 204);
    check(client.get(file_url), 404);
}

#[test]
fn cli_publishes_build_directory_text_and_files_without_exposing_admin_credentials() {
    let _sites = LOOPBACK_SITES.lock().unwrap();
    let host = Host::start();
    let root = host.dir.path().join("dist");
    let assets = root.join("assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(
        root.join("index.html"),
        "<script src='/assets/a.js'></script>",
    )
    .unwrap();
    fs::write(assets.join("a.js"), "console.log('OK')").unwrap();
    fs::write(root.join(".env"), "DO NOT PUBLISH").unwrap();
    let note = host.dir.path().join("note.md");
    fs::write(&note, "**A note**").unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_ash-cloud"))
            .arg("--port")
            .arg(host.port.to_string())
            .arg("--data-dir")
            .arg(host.dir.path())
            .args(args)
            .current_dir(host.dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains(&host.token));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let site = run(&["publish", "web", "dist"]);
    assert_eq!(site["files"], 2);
    let url = site["url"].as_str().unwrap();
    check(host.client.get(format!("{url}assets/a.js")), 200);
    check(host.client.get(format!("{url}.env")), 404);
    assert_eq!(run(&["publish", "web", "dist", "--update"])["version"], 2);
    let text = run(&["share", "note.md"]);
    let html = check(host.client.get(text["url"].as_str().unwrap()), 200)
        .text()
        .unwrap();
    assert!(html.contains("<strong>A note</strong>"));
    let private = run(&["upload", "note.md"]);
    assert!(private.get("url").is_none());
    let file = run(&["upload", "note.md", "--share"]);
    assert_eq!(
        check(host.client.get(file["url"].as_str().unwrap()), 200)
            .text()
            .unwrap(),
        "**A note**"
    );
}

#[test]
fn ash_desktop_health_and_admin_preflight() {
    let host = Host::start();
    let health = check(host.client.get(host.url("/health")), 204);
    assert_eq!(health.headers()["x-ash-cloud-protocol"], "1");
    assert!(
        health.headers()["access-control-expose-headers"]
            .to_str()
            .unwrap()
            .contains("X-Ash-Cloud-Protocol")
    );
    for path in ["/v1/info", "/v1/sites/docs", "/v1/files"] {
        let response = check(
            host.client
                .request(reqwest::Method::OPTIONS, host.url(path))
                .header("origin", "ash://app")
                .header("access-control-request-method", "PUT")
                .header("access-control-request-headers", "authorization,if-match"),
            200,
        );
        assert_eq!(response.headers()["access-control-allow-origin"], "*");
        assert!(
            !response
                .headers()
                .contains_key("access-control-allow-credentials")
        );
    }
    check(
        host.client
            .get(host.url("/v1/info"))
            .header("origin", "ash://app"),
        401,
    );
    let info = data(host.admin("GET", "/v1/info"), 200);
    assert_eq!(info["protocol"], 1);
    assert_eq!(info["syncPageLimit"], 200);
    assert_eq!(info["capabilities"], json!(["share", "sites", "files"]));
}

#[test]
fn local_management_is_separate_from_share_and_reports_live_usage() {
    let host = Host::start();
    for asset in ["/", "/app.js", "/style.css"] {
        let response = check(host.client.get(host.url(asset)), 200);
        assert!(!response.text().unwrap().contains(&host.token));
    }
    for path in [
        "/v1/admin/status",
        "/v1/admin/devices",
        "/v1/admin/audit",
        "/v1/admin/maintenance",
        "/v1/admin/invite",
    ] {
        check(host.client.get(host.url(path)), 401);
        check(
            host.client
                .get(format!("http://127.0.0.1:{}{path}", host.port + 1))
                .bearer_auth(&host.token),
            404,
        );
        let response = check(
            host.admin("GET", path)
                .header("origin", "http://example.org"),
            200,
        );
        assert!(
            !response
                .headers()
                .contains_key("Access-Control-Allow-Origin")
        );
    }
    let id = share_id();
    let url = host.url(&format!("/v1/shares/{id}"));
    let other = host.url(&format!("/v1/shares/{}", share_id()));
    let owner = "1".repeat(64);
    let a = data(upload(&host.client, &url, &owner), 201);
    let b = data(upload(&host.client, &other, &owner), 201);
    assert_eq!(a["version"], b["version"]);
    let usage = || data(host.admin("GET", "/v1/admin/status"), 200)["usage"].clone();
    let size = usage()["storedShareBytes"].as_u64().unwrap();
    assert!(size > 0);
    assert_eq!(usage()["logicalShareBytes"], size * 2);
    check(host.admin("DELETE", &format!("/v1/shares/{id}")), 204);
    assert_eq!(usage()["logicalShareBytes"], size);
    assert_eq!(usage()["storedShareBytes"], size);
    check(host.client.get(&other).bearer_auth(&owner), 200);
    check(host.client.delete(&other).bearer_auth(&owner), 204);
    assert_eq!(usage()["storedShareBytes"], 0);
}

#[test]
fn only_owners_can_replace_pages_and_must_match_the_current_version() {
    let host = Host::start();
    let id = share_id();
    let url = host.url(&format!("/v1/shares/{id}"));
    let owner = "a".repeat(64);
    let pages = |text: &str, credential: &str| {
        host.client.put(&url).bearer_auth(credential).json(&json!([{
        "path":"index.html","contentType":"text/html","content":format!("<!doctype html><svg></svg>{text}")
    }]))
    };
    let first = data(pages("one", &owner).query(&[("ttl", 0)]), 201);
    let version = first["version"].as_str().unwrap();
    check(pages("two", &host.token).header("If-Match", version), 403);
    check(pages("two", &owner), 409);
    let second = data(pages("two", &owner).header("If-Match", version), 200);
    assert_ne!(first["version"], second["version"]);
    assert_eq!(first["sharedAt"], second["sharedAt"]);
    assert!(second.get("expiresAt").is_none());
    check(pages("three", &owner).header("If-Match", version), 409);
    assert_eq!(data(pages("two", &owner), 200), second);
    assert!(
        check(host.client.get(host.url(&format!("/s/{id}/"))), 200)
            .text()
            .unwrap()
            .ends_with("two")
    );
}

#[test]
fn sync_requires_authorization_and_revalidates_public_metadata() {
    let host = Host::start();
    let url = host.url("/v1/sync");
    let private = format!("http://127.0.0.1:{}", host.port + 1);
    check(host.client.get(&url), 401);
    check(
        host.client
            .get(format!("{private}/v1/sync"))
            .bearer_auth(&host.token),
        404,
    );
    let pull = || host.admin("GET", "/v1/sync");
    let initial = check(pull(), 200);
    let tag = initial.headers()["etag"].clone();
    let cursor = initial.headers()["x-ash-sync-cursor"].clone();
    assert_eq!(
        initial.json::<Value>().unwrap(),
        json!({"shares":[],"sites":[],"files":[]})
    );
    let owner = "1".repeat(64);
    let reader = "2".repeat(64);
    let id = share_id();
    check(
        upload(&host.client, &format!("{private}/v1/shares/{id}"), &owner)
            .header("x-ash-share-reader", &reader),
        201,
    );
    let cached = check(pull().header("If-None-Match", &tag), 304);
    assert_eq!(cached.headers()["x-ash-sync-cursor"], cursor);
    assert!(cached.bytes().unwrap().is_empty());
    let delta = data(pull().query(&[("since", cursor.to_str().unwrap())]), 200);
    assert_eq!(delta["cursor"], cursor.to_str().unwrap());
    assert_eq!(delta["more"], false);
    assert_eq!(delta["shares"], json!([]));
    let audit = data(host.admin("GET", "/v1/admin/audit"), 200);
    assert_eq!(audit["items"][0]["action"], "share.create");
    assert_eq!(audit["items"][0]["actor"], "owner");
    assert!(audit["items"][0]["target"].is_null());
    for hidden in [&id, &owner, &reader, &host.token, &"<Demo>".to_string()] {
        assert!(!audit.to_string().contains(hidden));
        assert!(!delta.to_string().contains(hidden));
    }
    check(
        host.client
            .get(format!("{private}/v1/admin/audit"))
            .bearer_auth(&host.token),
        404,
    );
    check(
        host.client
            .get(&url)
            .header("If-None-Match", &tag)
            .bearer_auth(&owner),
        401,
    );

    let path = host.url(&format!("/v1/shares/{}", share_id()));
    check(upload(&host.client, &path, &owner), 201);
    let changed = check(pull().header("If-None-Match", &tag), 200);
    let second = changed.headers()["etag"].clone();
    assert_ne!(tag, second);
    let body = changed.json::<Value>().unwrap();
    assert_eq!(body["shares"], data(host.admin("GET", "/v1/shares"), 200));
    let serialized = body.to_string();
    for hidden in [&id, &owner, &reader, &host.token] {
        assert!(!serialized.contains(hidden.as_str()));
    }
    check(host.client.delete(&path).bearer_auth(&owner), 204);
    assert_eq!(
        check(pull().header("If-None-Match", &second), 200).headers()["etag"],
        tag
    );
}

#[test]
fn share_validator_tracks_ttl_edits_across_catalog_retries_and_restart() {
    let mut host = Host::start();
    let url = host.url(&format!("/v1/shares/{}", share_id()));
    let owner = "1".repeat(64);
    let first = data(upload(&host.client, &url, &owner), 201);
    let old = first["version"].as_str().unwrap();
    let renew = |h: &Host, ttl: u32, tag: &str| {
        h.client
            .patch(&url)
            .bearer_auth(&owner)
            .query(&[("ttl", ttl)])
            .header("If-Match", tag)
    };
    let start = data(host.admin("GET", "/v1/sync?limit=1"), 200);
    let one_hour = data(renew(&host, 3600, old), 200);
    let current = one_hour["version"].as_str().unwrap();
    assert_ne!(current, old);
    assert_eq!(current.len(), 64);
    check(renew(&host, 0, old), 409);
    assert_eq!(data(upload(&host.client, &url, &owner), 200), one_hour);
    let delta = data(
        host.admin("GET", "/v1/sync?limit=1")
            .query(&[("since", start["cursor"].as_str().unwrap())]),
        200,
    );
    assert_eq!(delta["more"], false);
    assert_eq!(delta["shares"][0]["version"], current);
    assert_eq!(delta["shares"][0]["expiresAt"], one_hour["expiresAt"]);
    let audit = data(host.admin("GET", "/v1/admin/audit"), 200);
    assert_eq!(audit["items"].as_array().unwrap().len(), 2);
    assert_eq!(audit["items"][0]["action"], "share.renew");
    assert_eq!(
        data(host.admin("GET", "/v1/sync"), 200)["shares"][0]["version"],
        current
    );
    host.restart();
    assert_eq!(
        data(host.client.get(&url).bearer_auth(&owner), 200),
        one_hour
    );
    check(renew(&host, 0, old), 409);
    let permanent = data(renew(&host, 0, current), 200);
    assert!(permanent.get("expiresAt").is_none());
    assert_ne!(permanent["version"], current);
}

#[test]
fn local_policy_controls_quota_and_release_deletion() {
    let _lock = LOOPBACK_SITES.lock().unwrap();
    let host = Host::start();
    let policy = "/v1/admin/policy";
    check(
        host.client
            .patch(host.url(policy))
            .json(&json!({"limitMiB":1})),
        401,
    );
    check(
        host.admin("PATCH", policy).json(&json!({"limitMiB":0})),
        400,
    );
    check(
        host.admin("PATCH", policy).json(&json!({"keepVersions":2})),
        200,
    );
    for v in ["one", "two", "three"] {
        check(host.deploy(v), 201);
    }
    let versions = data(host.admin("GET", "/v1/sites/app"), 200);
    assert_eq!(versions["versions"].as_array().unwrap().len(), 2);
    assert_eq!(
        data(host.admin("GET", "/v1/sites?limit=1"), 200),
        json!([versions])
    );
    let page = data(host.admin("GET", "/v1/sync?limit=1"), 200);
    assert_eq!(page["sites"], json!([versions]));
    for (n, status) in [(3, 409), (1, 404), (2, 204)] {
        check(
            host.admin("DELETE", &format!("/v1/sites/app/versions/{n}")),
            status,
        );
    }
    let active_page = check(host.client.get(versions["url"].as_str().unwrap()), 200);
    assert_eq!(active_page.text().unwrap(), "three");
    check(
        host.admin("PATCH", policy)
            .json(&json!({"reserveMiB":2147483647})),
        200,
    );
    check(host.deploy("denied"), 507);
    let delta = data(
        host.admin("GET", "/v1/sync")
            .query(&[("since", page["cursor"].as_str().unwrap())]),
        200,
    );
    assert_eq!(delta["sites"].as_array().unwrap().len(), 1);
    assert_eq!(delta["sites"][0]["versions"].as_array().unwrap().len(), 1);
    let audit = data(host.admin("GET", "/v1/admin/audit"), 200);
    let events = audit["items"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e["action"] == "site.publish")
            .count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e["action"] == "release.delete")
            .count(),
        1
    );
    assert!(
        events
            .iter()
            .any(|e| e["action"] == "release.prune" && e["actor"] == "system" && e["version"] == 1)
    );
    assert!(
        events
            .iter()
            .all(|e| e["actor"] == "master" || e["action"] == "release.prune")
    );
    assert_eq!(data(host.admin("GET", "/v1/sites/app"), 200)["active"], 3);
    check(host.admin("DELETE", "/v1/sites/app"), 204);
    let removed = data(
        host.admin("GET", "/v1/sync")
            .query(&[("since", delta["cursor"].as_str().unwrap())]),
        200,
    );
    assert_eq!(removed["deleted"]["sites"], json!(["app"]));
    assert_eq!(removed["sites"], json!([]));
}

#[test]
fn paginated_catalog_and_audit_resume_after_restart_and_filter_sensitive_data() {
    let mut host = Host::start();
    check(host.client.get(host.url("/v1/sync?since=bad")), 401);
    check(host.client.get(host.url("/v1/admin/audit")), 401);
    for path in [
        "/v1/sync?limit=0",
        "/v1/sync?since=bad",
        "/v1/shares?limit=201",
        "/v1/files?offset=-1",
        "/v1/sites?limit=0",
        "/v1/admin/devices?limit=0",
        "/v1/admin/audit?before=0",
        "/v1/admin/audit?from=-1",
        "/v1/admin/audit?from=12&until=12",
        "/v1/admin/audit?device=invalid",
        "/v1/admin/audit?limit=201",
    ] {
        check(host.admin("GET", path), 400);
    }
    check(
        host.admin("GET", "/v1/sync?since=0.00000000000000000000000000000000"),
        410,
    );
    let initial = data(host.admin("GET", "/v1/sync?limit=1"), 200);
    let file = |h: &Host| {
        data(
            h.admin("POST", "/v1/files").multipart(Form::new().part(
                "file",
                Part::bytes(b"payload".to_vec()).file_name("hidden-name.txt"),
            )),
            201,
        )
    };
    let a = file(&host);
    let b = file(&host);
    let path = format!("/v1/files/{}", a["id"].as_str().unwrap());
    let url = data(host.admin("POST", &format!("{path}/link")), 200)["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let list = data(host.admin("GET", "/v1/files"), 200);
    for i in 0..2 {
        assert_eq!(
            data(
                host.admin("GET", &format!("/v1/files?limit=1&offset={i}")),
                200
            ),
            json!([list[i]])
        );
    }
    let pull = |h: &Host, page: &Value, limit: u32| {
        data(
            h.admin("GET", &format!("/v1/sync?limit={limit}"))
                .query(&[("since", page["cursor"].as_str().unwrap())]),
            200,
        )
    };
    let first = pull(&host, &initial, 1);
    assert_eq!(first["files"][0]["url"], url);
    assert_eq!(first["more"], true);
    host.restart();
    let second = pull(&host, &first, 10);
    assert_eq!(second["more"], false);
    assert_eq!(second["files"], list);
    let audit = data(host.admin("GET", "/v1/admin/audit?limit=1"), 200);
    let latest = &audit["items"][0];
    assert_eq!(latest["action"], "file.link");
    assert_eq!(latest["actor"], "master");
    let ts = latest["createdAt"].as_i64().unwrap();
    let same_time = data(
        host.admin(
            "GET",
            &format!("/v1/admin/audit?from={ts}&until={}", ts + 1),
        ),
        200,
    );
    assert_eq!(same_time["items"][0], *latest);
    let earlier_only = data(
        host.admin("GET", &format!("/v1/admin/audit?until={ts}")),
        200,
    );
    assert!(!earlier_only["items"].as_array().unwrap().contains(latest));
    assert_eq!(latest["target"], a["id"]);
    assert_eq!(audit["nextBefore"], latest["id"]);
    check(host.admin("DELETE", &path), 204);
    check(host.admin("DELETE", &path), 404);
    let earlier = data(
        host.admin(
            "GET",
            &format!("/v1/admin/audit?before={}", audit["nextBefore"]),
        ),
        200,
    );
    assert_eq!(earlier["items"].as_array().unwrap().len(), 2);
    assert_eq!(earlier["items"][0]["target"], b["id"]);
    assert!(earlier["nextBefore"].is_null());
    let all = data(host.admin("GET", "/v1/admin/audit"), 200);
    assert_eq!(all["items"].as_array().unwrap().len(), 4);
    let raw = all.to_string();
    for hidden in [
        "hidden-name.txt",
        "payload",
        url.rsplit('/').next().unwrap(),
        &host.token,
    ] {
        assert!(!raw.contains(hidden));
    }
    let removed = pull(&host, &second, 10);
    assert_eq!(removed["deleted"]["files"], json!([a["id"]]));
    assert_eq!(removed["files"], json!([]));
    assert_eq!(pull(&host, &removed, 10)["cursor"], removed["cursor"]);
}

#[test]
fn paired_content_writes_are_attributed_but_only_the_master_can_see_history() {
    use ash_cloud_accounts::Accounts;
    use ash_cloud_auth::{Credentials, Pairing, new_token};

    // Issue a real grant before startup without opening a LAN listener.
    let dir = tempfile::tempdir().unwrap();
    let master = new_token();
    fs::write(dir.path().join("admin.token"), &master).unwrap();
    let grant = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let db = ash_cloud_storage::Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
            let accounts = Accounts::new(db, Credentials::new(master).unwrap());
            let pairing = Pairing::new("ca".into(), "leaf".into());
            let code = pairing.issue().unwrap().replace('-', "");
            accounts.pair(&pairing, &code).await.unwrap()
        });

    let host = Host::in_dir(None, dir);
    let as_device = |path: &str| host.client.get(host.url(path)).bearer_auth(&grant.token);
    for path in [
        "/v1/admin/audit",
        "/v1/admin/maintenance",
        "/v1/admin/invite",
    ] {
        check(as_device(path), 401);
        check(
            host.client
                .post(host.url(path))
                .bearer_auth(&grant.token)
                .json(&json!({"action":"backup"})),
            401,
        );
    }
    check(as_device("/v1/sync?limit=1"), 200);
    check(
        host.client
            .post(host.url("/v1/channels/create"))
            .bearer_auth(&grant.token)
            .json(&json!({"name":"team","memberName":"Alice","credential":"a".repeat(64)})),
        403,
    );
    let body = Form::new().part("file", Part::bytes(vec![1]).file_name("secret.txt"));
    let file = data(
        host.client
            .post(host.url("/v1/files"))
            .bearer_auth(&grant.token)
            .multipart(body),
        201,
    );
    let devices = data(host.admin("GET", "/v1/admin/devices?limit=1"), 200);
    assert_eq!(devices[0]["id"], grant.id);
    check(
        host.admin("DELETE", &format!("/v1/admin/devices/{}", grant.id)),
        204,
    );
    check(as_device("/v1/sync?limit=1"), 401);
    let log = data(
        host.admin("GET", &format!("/v1/admin/audit?device={}", grant.id)),
        200,
    );
    let events = log["items"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["action"], "device.revoke");
    assert_eq!(events[1]["action"], "file.upload");
    assert_eq!(events[1]["actor"], "device");
    assert_eq!(events[1]["deviceId"], grant.id);
    assert_eq!(events[1]["target"], file["id"]);
    assert_eq!(events[2]["action"], "device.pair");
    assert!(!log.to_string().contains(&grant.token));
}

#[test]
fn web_maintenance_checks_backs_up_and_restores_to_an_isolated_copy() {
    let host = Host::start();
    let path = "/v1/admin/maintenance";
    let post = |body: Value| host.admin("POST", path).json(&body);
    let run = |body: Value| {
        check(post(body), 202);
        for _ in 0..300 {
            let state = data(host.admin("GET", path), 200);
            if state["job"]["state"] != "running" {
                return state;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("Maintenance job did not finish");
    };
    let html = check(host.client.get(host.url("/")), 200);
    assert!(
        html.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("default-src 'self'")
    );
    assert!(html.text().unwrap().contains("id=\"app\""));
    check(post(json!({"action":"restore","id":"../other"})), 400);
    check(post(json!({"action":"backup","path":"other"})), 422);
    check(host.admin("POST", "/v1/admin/invite"), 404);
    assert_eq!(
        data(host.admin("GET", "/v1/admin/invite"), 200)["enabled"],
        false
    );
    let first = run(json!({"action":"check"}));
    assert_eq!(first["job"]["result"]["blobs"], 0);
    let saved = run(json!({"action":"backup"}));
    assert_eq!(saved["job"]["state"], "done");
    let id = saved["job"]["result"]["id"].as_str().unwrap();
    assert_eq!(saved["backups"][0]["id"], id);
    assert!(!saved.to_string().contains(&host.token));
    let file = Form::new().part("file", Part::bytes(vec![4, 5]).file_name("new.txt"));
    check(host.admin("POST", "/v1/files").multipart(file), 201);
    assert_eq!(
        run(json!({"action":"verify","id":id}))["job"]["state"],
        "done"
    );
    let restored = run(json!({"action":"restore","id":id}));
    let copy = std::path::Path::new(restored["job"]["result"]["path"].as_str().unwrap());
    assert!(copy.starts_with(host.dir.path().canonicalize().unwrap().join("web-restores")));
    assert_eq!(
        ash_cloud_storage::check(&copy.join("cloud.sqlite3"))
            .unwrap()
            .blobs,
        0
    );
    assert_eq!(run(json!({"action":"check"}))["job"]["result"]["blobs"], 1);
    let backup = host.dir.path().join("web-backups").join(id);
    fs::write(backup.join("cloud.sqlite3"), b"damaged").unwrap();
    assert_eq!(
        run(json!({"action":"restore","id":id}))["job"]["state"],
        "failed"
    );
    assert_eq!(
        fs::read_dir(host.dir.path().join("web-restores"))
            .unwrap()
            .count(),
        1
    );
}
