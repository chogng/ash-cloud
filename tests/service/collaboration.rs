use super::{Host, check, data};
use ash_cloud_auth::new_token;
use ash_cloud_server::backup;
use serde_json::{Value, json};
use std::{fs, process::Command};

const ROOMS: &str = "/v1/document-collaboration/rooms";
const EMPTY: &str = r#"{"format":"ash.arkdown.crdt","version":1,"update":"AAA="}"#;
const EDIT: &str = r#"{"format":"ash.arkdown.crdt","version":1,"update":"AQELAAQBCG1hcmtkb3duDHNoYXJlZCBub3RlcwA="}"#;

fn bootstrap(host: &Host) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ash-cloud"))
        .arg("--data-dir")
        .arg(host.dir.path())
        .arg("collaboration-token")
        .output()
        .unwrap();
    assert!(output.status.success());
    let token = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    assert_ne!(token, host.token);
    assert_eq!(token.len(), 64);
    token
}

fn post(host: &Host, path: &str, key: &str, body: Value, status: u16) -> Value {
    let response = check(
        host.client
            .post(host.url(path))
            .bearer_auth(key)
            .json(&body),
        status,
    );
    assert_eq!(response.headers()["cache-control"], "no-store");
    if status == 204 || status == 401 {
        return Value::Null;
    }
    response.json().unwrap()
}

#[test]
fn collaboration_is_separate_from_content_and_private_links() {
    let host = Host::start();
    let key = bootstrap(&host);
    let status = data(host.admin("GET", "/v1/admin/status"), 200);
    assert_eq!(status["collaboration"]["media"], "disabled");
    assert!(!status.to_string().contains(&key));
    check(host.client.get(host.url("/v1/sync")).bearer_auth(&key), 401);
    check(host.client.get(host.url("/v1/channels/read")), 401);
    check(
        host.client.get(format!(
            "http://127.0.0.1:{}/v1/channels/read",
            host.port + 1
        )),
        404,
    );
    let create = host.url("/v1/channels/create");
    let options = |origin: &str| {
        host.client
            .request(reqwest::Method::OPTIONS, &create)
            .header("origin", origin)
    };
    check(options("https://other.example"), 403);
    let allowed = check(options("https://editor.example"), 204);
    assert_eq!(
        allowed.headers()["access-control-allow-origin"],
        "https://editor.example"
    );
    check(
        host.client
            .post(&create)
            .header("origin", "https://other.example")
            .bearer_auth(&key),
        403,
    );
    check(host.admin("POST", "/v1/channels/create"), 403);
    let unavailable = post(&host, "/v1/calls/create", &key, json!({}), 503);
    assert_eq!(unavailable["error"]["code"], "mediaUnavailable");
}

#[test]
fn documents_replay_and_revoke_after_restart() {
    let mut host = Host::start();
    let key = bootstrap(&host);
    let open = json!({"clientId":"alice","schemaId":"arkdown-markdown-v1","document":EMPTY});
    post(
        &host,
        &format!("{ROOMS}/open"),
        &host.token,
        open.clone(),
        401,
    );
    let room = post(&host, &format!("{ROOMS}/open"), &key, open.clone(), 200);
    let id = room["snapshot"]["roomId"].as_str().unwrap();
    let invite = post(
        &host,
        &format!("{ROOMS}/invites"),
        &key,
        json!({"roomId":id,"displayName":"Bob","role":"viewer"}),
        201,
    );
    let viewer = invite["accessToken"].as_str().unwrap();
    let mut join = open;
    join["clientId"] = json!("bob");
    join["roomId"] = json!(id);
    let access = post(&host, &format!("{ROOMS}/open"), viewer, join.clone(), 200);
    assert_eq!(access["canEdit"], false);
    let mut edit = json!({"roomId":id,"clientId":"bob","sequence":1,"baseVersion":0,
        "transaction":EDIT,"document":EDIT});
    post(&host, &format!("{ROOMS}/submit"), viewer, edit.clone(), 403);
    edit["clientId"] = json!("alice");
    assert_eq!(
        post(&host, &format!("{ROOMS}/submit"), &key, edit, 200)["status"],
        "accepted"
    );
    host.restart();
    assert_eq!(bootstrap(&host), key);
    let replay = data(
        host.client
            .get(host.url(&format!("{ROOMS}/{id}/updates?afterVersion=0")))
            .bearer_auth(viewer),
        200,
    );
    assert_eq!(replay["updates"][0]["version"], 1);
    let member = json!({"roomId":id,"principalId":invite["principalId"]});
    let poll = host
        .client
        .get(host.url(&format!("{ROOMS}/{id}/updates?afterVersion=1")))
        .bearer_auth(viewer);
    let pending = std::thread::spawn(move || check(poll, 401));
    std::thread::sleep(std::time::Duration::from_millis(100));
    let rotated = post(
        &host,
        &format!("{ROOMS}/members/rotate-token"),
        &key,
        member.clone(),
        200,
    );
    pending.join().unwrap();
    post(&host, &format!("{ROOMS}/open"), viewer, join.clone(), 401);
    let replacement = rotated["accessToken"].as_str().unwrap();
    post(
        &host,
        &format!("{ROOMS}/open"),
        replacement,
        join.clone(),
        200,
    );
    post(&host, &format!("{ROOMS}/members/revoke"), &key, member, 204);
    post(&host, &format!("{ROOMS}/open"), replacement, join, 401);
}

#[test]
fn channels_messages_notes_and_backup_keep_their_authority() {
    let host = Host::start();
    let admin = bootstrap(&host);
    let owner = new_token();
    let space = post(
        &host,
        "/v1/channels/create",
        &admin,
        json!({
            "name":"Team","memberName":"Alice","credential":owner
        }),
        200,
    );
    let space = post(
        &host,
        "/v1/channels/edit",
        &owner,
        json!({
            "spaceId":space["id"],"revision":space["revision"],"change":{"type":"create","name":"Design"}
        }),
        200,
    );
    let target = json!({"spaceId":space["id"],"channelId":space["channels"][0]["id"]});
    let resource = post(&host, "/v1/channels/notes", &owner, target.clone(), 200);
    let notes = json!({"clientId":"alice","roomId":resource["resourceId"],"schemaId":"arkdown-markdown-v1","document":EMPTY});
    post(&host, &format!("{ROOMS}/open"), &admin, notes.clone(), 401);
    post(
        &host,
        &format!("{ROOMS}/open"),
        resource["credential"].as_str().unwrap(),
        notes,
        200,
    );
    post(&host, "/v1/channels/call", &owner, target.clone(), 503);
    let mut query = target;
    query["serverUrl"] = json!(host.url(""));
    query["memberId"] = space["memberId"].clone();
    query["action"] = json!({"type":"send","requestId":"first","text":"new message"});
    post(&host, "/v1/channels/messages", &owner, query.clone(), 200);
    let tmp = tempfile::tempdir().unwrap();
    let snapshot = tmp.path().join("backup");
    backup::backup(host.dir.path(), &snapshot).unwrap();
    let restored = tempfile::tempdir().unwrap();
    fs::remove_dir(restored.path()).unwrap();
    backup::restore(&snapshot, restored.path()).unwrap();
    let restored = Host::in_dir(None, restored);
    assert_eq!(bootstrap(&restored), admin);
    query["action"] = json!({"type":"latest"});
    let result = post(&restored, "/v1/channels/messages", &owner, query, 200);
    assert_eq!(result["messages"][0]["text"], "new message");
    let imported = tempfile::tempdir().unwrap();
    let db = snapshot.join("collaboration.sqlite3");
    backup::import_collaboration(&db, imported.path()).unwrap();
    assert!(backup::import_collaboration(&db, imported.path()).is_err());
    let imported = Host::in_dir(None, imported);
    let current = data(
        imported
            .client
            .get(imported.url("/v1/channels/read"))
            .bearer_auth(&owner),
        200,
    );
    assert_eq!(current["id"], space["id"]);
    fs::write(db, b"damaged").unwrap();
    assert!(backup::verify(&snapshot).is_err());
}

#[test]
fn removing_a_member_also_revokes_their_channel_notes() {
    let host = Host::start();
    let owner = new_token();
    let guest = new_token();
    let team = post(
        &host,
        "/v1/channels/create",
        &bootstrap(&host),
        json!({"name":"Team","memberName":"Alice","credential":owner}),
        200,
    );
    let space = post(
        &host,
        "/v1/channels/edit",
        &owner,
        json!({
            "spaceId":team["id"],"revision":team["revision"],"change":{"type":"create","name":"Notes"}
        }),
        200,
    );
    let invitation = json!({
        "params":{"spaceId":space["id"],"revision":space["revision"],"name":"Bob","role":"viewer"},
        "credential":guest
    });
    post(
        &host,
        "/v1/channels/invite",
        &owner,
        invitation.clone(),
        200,
    );
    post(&host, "/v1/channels/invite", &owner, invitation, 409);
    let read = || {
        host.client
            .get(host.url("/v1/channels/read"))
            .bearer_auth(&guest)
    };
    let joined = data(read(), 200);
    let resource = post(
        &host,
        "/v1/channels/notes",
        &guest,
        json!({
            "spaceId":space["id"],"channelId":space["channels"][0]["id"]
        }),
        200,
    );
    let key = resource["credential"].as_str().unwrap();
    let notes = json!({"clientId":"bob","roomId":resource["resourceId"],"schemaId":"arkdown-markdown-v1","document":EMPTY});
    let access = post(&host, &format!("{ROOMS}/open"), key, notes.clone(), 200);
    assert_eq!(access["canEdit"], false);
    check(
        host.client
            .get(host.url("/v1/channels/read"))
            .bearer_auth(key),
        403,
    );
    post(
        &host,
        "/v1/channels/edit",
        &owner,
        json!({
            "spaceId":joined["id"],"revision":joined["revision"],
            "change":{"type":"removeMember","memberId":joined["memberId"]}
        }),
        200,
    );
    check(read(), 403);
    post(&host, &format!("{ROOMS}/open"), key, notes, 401);
}

#[test]
fn proxy_listener_is_collaboration_only_and_persists_on_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let authority = "test.example.ts.net:8444";
    let origin = format!("https://{authority}");
    fs::write(
        tmp.path().join("collaboration.json"),
        json!({
            "proxy":{"port":port, "origin":origin},
            "allowedOrigins":["https://browser.example"]
        })
        .to_string(),
    )
    .unwrap();
    let mut host = Host::in_dir(None, tmp);
    let token = bootstrap(&host);
    let client = host.client.clone();
    let proxy = format!("http://127.0.0.1:{port}");
    let get = |path: &str| {
        client
            .get(format!("{proxy}{path}"))
            .header("host", authority)
            .header("x-forwarded-proto", "https")
    };
    check(
        client
            .get(format!("{proxy}/v1/channels/read"))
            .header("host", authority),
        403,
    );
    check(
        client
            .get(format!("{proxy}/v1/channels/read"))
            .header("host", "other.example")
            .header("x-forwarded-proto", "https"),
        403,
    );
    check(
        host.client
            .get(host.url("/v1/channels/read"))
            .header("host", authority)
            .header("x-forwarded-proto", "https"),
        403,
    );
    for path in [
        "/",
        "/v1/admin/status",
        "/v1/admin/collaboration/meetings",
        "/v1/admin/collaboration/manage",
        "/v1/info",
        "/v1/sync",
        "/v1/pair",
        "/v1/files",
        "/v1/shares",
    ] {
        check(get(path).bearer_auth(&host.token), 404);
    }
    check(get("/v1/calls/read"), 401);
    check(
        get("/v1/channels/read").header("origin", "https://other.example"),
        403,
    );
    check(
        get("/v1/channels/read").header("origin", "https://browser.example"),
        401,
    );
    let member = new_token();
    let team = data(
        client
            .post(format!("{proxy}/v1/channels/create"))
            .header("host", authority)
            .header("x-forwarded-proto", "https")
            .bearer_auth(&token)
            .json(&json!({"name":"Team","memberName":"Alice","credential":member})),
        200,
    );
    host.restart();
    let status = data(host.admin("GET", "/v1/admin/status"), 200);
    assert_eq!(status["collaboration"]["proxyOrigin"], origin);
    assert!(status["collaboration"]["mediaRunning"].is_null());
    assert_eq!(
        data(get("/v1/channels/read").bearer_auth(&member), 200),
        team
    );
    assert_eq!(
        data(
            client
                .get(host.url("/v1/channels/read"))
                .bearer_auth(&member),
            200
        ),
        team
    );
}

const MANAGE: &str = "/v1/admin/collaboration/manage";
#[test]
fn local_collaboration_console_keeps_member_authority_separate() {
    let host = Host::start();
    let deployment = bootstrap(&host);
    let owner = new_token();
    let guest = new_token();
    let list = |kind: &str| {
        data(
            host.admin("GET", &format!("/v1/admin/collaboration/{kind}")),
            200,
        )
    };
    for kind in ["channels", "documents", "calls", "meetings", "media"] {
        let path = format!("/v1/admin/collaboration/{kind}");
        check(
            host.client.get(host.url(&path)).bearer_auth(&deployment),
            401,
        );
        check(
            host.client
                .get(format!("http://127.0.0.1:{}{path}", host.port + 1)),
            404,
        );
        let result = list(kind);
        assert!(!result.to_string().contains(&host.token));
    }
    assert_eq!(list("media")["state"], "disabled");
    check(
        host.admin("POST", MANAGE).json(&json!({"action":"start"})),
        400,
    );
    let create = json!({"action":"space","credential":deployment,"operation":"create","params":{"name":"confidential","memberName":"Admin","credential":owner}});
    let mut denied = create.clone();
    denied["credential"] = json!(host.token);
    check(host.admin("POST", MANAGE).json(&denied), 403);
    let space = data(host.admin("POST", MANAGE).json(&create), 200);
    let edit = json!({"action":"space","credential":owner,"operation":"edit","params":{"spaceId":space["id"],"revision":0,"change":{"type":"create","name":"channel-secret"}}});
    let channel = data(host.admin("POST", MANAGE).json(&edit), 200);
    assert_eq!(channel["channels"][0]["name"], "channel-secret");
    check(host.admin("POST", MANAGE).json(&edit), 409);
    let invite = json!({"action":"space","credential":owner,"operation":"invite","params":{"credential":guest,"params":{"spaceId":space["id"],"revision":1,"name":"visitor","role":"viewer"}}});
    check(host.admin("POST", MANAGE).json(&invite), 200);
    let mut denied = edit;
    denied["credential"] = json!(guest);
    denied["params"]["revision"] = json!(2);
    check(host.admin("POST", MANAGE).json(&denied), 403);
    let summary = list("channels");
    assert_eq!(
        summary["metrics"],
        json!({"spaces":1,"members":2,"channels":1})
    );
    for value in ["confidential", "visitor", "channel-secret", &guest, &owner] {
        assert!(!summary.to_string().contains(value))
    }
    let room = post(
        &host,
        &format!("{ROOMS}/open"),
        &deployment,
        json!({"clientId":"test","schemaId":"arkdown-markdown-v1","document":EMPTY}),
        200,
    );
    let room_id = &room["snapshot"]["roomId"];
    let rooms = list("documents?filter=standalone");
    assert_eq!(rooms["total"], 1);
    assert_eq!(rooms["items"][0]["id"], *room_id);
    assert!(!rooms.to_string().contains("AAA="));
    let mut req = json!({"action":"room","credential":owner,"operation":"members","params":{"roomId":room_id}});
    check(host.admin("POST", MANAGE).json(&req), 403);
    req["credential"] = json!(deployment);
    check(host.admin("POST", MANAGE).json(&req), 200);
    req["operation"] = json!("open");
    check(host.admin("POST", MANAGE).json(&req), 400);
}

#[test]
fn policies_persist_and_reject_stale_or_invalid_updates() {
    let mut host = Host::start();
    for invalid in ["*", "null", "https://bad/withpath", "https://name:pass@bad"] {
        check(
            host.admin("POST", MANAGE)
                .json(&json!({"action":"origins","origins":[invalid],"previous":[]})),
            400,
        );
    }
    let origin = "https://new-editor.example";
    for command in [
        json!({"action":"origins","origins":[origin],"previous":[]}),
        json!({"action":"retention","days":30,"previous":0}),
    ] {
        check(host.admin("POST", MANAGE).json(&command), 204);
        check(host.admin("POST", MANAGE).json(&command), 409);
    }
    for _ in 0..2 {
        for value in [origin, "https://editor.example"] {
            check(
                host.client
                    .request(reqwest::Method::OPTIONS, host.url("/v1/channels/read"))
                    .header("Origin", value),
                204,
            );
        }
        assert_eq!(
            data(host.admin("GET", "/v1/admin/collaboration/meetings"), 200)["metrics"]["days"],
            30
        );
        host.restart();
    }
    let path = host.dir.path().join("collaboration.json");
    fs::write(&path, b"{}").unwrap();
    check(
        host.admin("POST", MANAGE)
            .json(&json!({"action":"origins","origins":[],"previous":[origin]})),
        409,
    );
    assert_eq!(fs::read(&path).unwrap(), b"{}");
}
