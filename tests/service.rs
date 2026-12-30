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
        let tmp = tempfile::tempdir().unwrap();
        static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(31000);
        let port = loop {
            let p = NEXT.fetch_add(2, std::sync::atomic::Ordering::Relaxed);
            if TcpListener::bind(("127.0.0.1", p)).is_ok()
                && TcpListener::bind(("127.0.0.1", p + 1)).is_ok()
            {
                break p;
            }
        };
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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ash-cloud"));
        cmd.env_remove("ASH_CLOUD_LAN");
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
            if self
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
    assert_eq!(info["capabilities"], json!(["share", "sites", "files"]));
}

#[test]
fn local_management_is_separate_from_share_and_reports_live_usage() {
    let host = Host::start();
    for asset in [
        "/",
        "/app.js",
        "/content.js",
        "/api.js",
        "/ui.js",
        "/devices.js",
        "/style.css",
    ] {
        let response = check(host.client.get(host.url(asset)), 200);
        assert!(!response.text().unwrap().contains(&host.token));
    }
    for path in ["/v1/admin/status", "/v1/admin/devices"] {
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
    assert!(cached.bytes().unwrap().is_empty());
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
