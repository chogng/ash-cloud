use super::*;

const ORIGIN: &str = "https://phone.example.test";

fn hub(capacity: usize) -> Hub {
    Hub {
        origin: ORIGIN.into(),
        capacity: Arc::new(Semaphore::new(capacity)),
        routes: Default::default(),
    }
}

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
    headers
}

#[test]
fn credentials_are_scoped_to_their_desktop_phase_and_origin() {
    let hub = hub(2);
    let ticket = "a".repeat(64);
    let token = "b".repeat(64);
    let (registration, _) = hub
        .register("desktop", digest(&ticket), digest(&token), false)
        .unwrap();
    let (other, _) = hub
        .register("other", digest("other ticket"), digest("other token"), true)
        .unwrap();
    let mut browser = headers();
    let slot = hub.lookup(&browser, &digest(&ticket), true).unwrap();
    assert!(Arc::ptr_eq(&slot, &registration.slot));
    assert!(!Arc::ptr_eq(&slot, &other.slot));
    assert!(matches!(
        hub.lookup(&browser, &digest(&token), false),
        Err(DENIED)
    ));
    assert!(matches!(
        hub.lookup(&browser, &digest(&token), true),
        Err(DENIED)
    ));
    slot.paired.store(true, Ordering::Release);
    assert!(matches!(
        hub.lookup(&browser, &digest(&ticket), true),
        Err(DENIED)
    ));
    assert!(matches!(
        hub.lookup(&browser, &digest(&ticket), false),
        Err(DENIED)
    ));
    assert!(Arc::ptr_eq(
        &hub.lookup(&browser, &digest(&token), false).unwrap(),
        &slot
    ));
    browser.insert(header::ORIGIN, "https://other.test".parse().unwrap());
    for request in [browser, HeaderMap::new()] {
        assert!(matches!(
            hub.lookup(&request, &digest(&token), false),
            Err(StatusCode::FORBIDDEN)
        ));
    }
}

#[test]
fn only_the_owner_can_replace_an_exact_pair_and_cannot_restore_a_spent_invite() {
    let hub = hub(1);
    let register = |owner, a, b, paired| hub.register(owner, digest(a), digest(b), paired);
    let (old, _) = register("owner", "ticket", "token", false).unwrap();
    for (owner, a, b) in [
        ("other", "ticket", "token"),
        ("owner", "ticket", "another"),
        ("owner", "another", "token"),
        ("owner", "token", "ticket"),
    ] {
        assert!(matches!(
            register(owner, a, b, true),
            Err(StatusCode::CONFLICT)
        ));
    }
    assert!(!old.slot.cancel.is_cancelled());
    let (new, _) = register("owner", "ticket", "token", true).unwrap();
    assert!(old.slot.cancel.is_cancelled());
    drop(old);
    assert!(matches!(
        register("owner", "ticket", "token", false),
        Err(StatusCode::CONFLICT)
    ));
    assert!(Arc::ptr_eq(
        &new.slot,
        &hub.lookup(&headers(), &digest("token"), false).unwrap()
    ));
    drop(new);
    assert!(hub.routes.lock().unwrap().is_empty());
}

#[test]
fn invalid_routes_and_exhausted_capacity_do_not_leak_slots() {
    let hub = hub(1);
    assert!(matches!(
        hub.register("a", digest("a"), digest("a"), false),
        Err(DENIED)
    ));
    assert!(matches!(
        hub.register("a", "bad".into(), digest("b"), false),
        Err(DENIED)
    ));
    let first = hub.register("a", digest("a"), digest("b"), false).unwrap();
    assert!(matches!(
        hub.register("b", digest("c"), digest("d"), false),
        Err(UNAVAILABLE)
    ));
    drop(first);
    assert!(hub.register("b", digest("c"), digest("d"), false).is_ok());
}

#[tokio::test]
async fn network_loss_allows_retry_but_revocation_ends_the_session() {
    let hub = hub(1);
    let token = digest("phone");
    let (lease, incoming) = hub
        .register("owner", digest("invite"), token.clone(), true)
        .unwrap();
    drop(incoming);
    let slot = hub.lookup(&headers(), &token, false).unwrap();
    assert!(slot.commands.is_closed());
    drop(lease);
    assert!(matches!(hub.lookup(&headers(), &token, false), Err(DENIED)));
}

#[tokio::test]
async fn web_and_relay_cannot_share_an_origin() {
    assert!(
        crate::start_mobile_relay(0, ORIGIN.into(), ORIGIN.into())
            .await
            .unwrap_err()
            .to_string()
            .contains("separate origins")
    );
}

#[tokio::test]
async fn relay_rejects_non_https_origins_and_disconnected_web_builds() {
    let root = tempfile::tempdir().unwrap();
    let assets = root.path();
    std::fs::create_dir_all(assets.join("browser/sessions")).unwrap();
    std::fs::create_dir(assets.join("assets")).unwrap();
    std::fs::write(assets.join("browser/sessions/sessions.html"), "<html>").unwrap();
    std::fs::write(assets.join("web-version.json"), r#"{"appServer":false}"#).unwrap();
    let start = |origin: &str| {
        timeout(
            Duration::from_secs(1),
            crate::start_mobile_web(
                0,
                origin.into(),
                "https://relay.example.test".into(),
                assets.into(),
            ),
        )
    };
    for origin in [
        "http://phone.example.test",
        "https://0.0.0.0",
        "https://[::]",
        "https://user@phone.example.test",
        "https://phone.example.test:0",
        "https://phone.example.test/path",
    ] {
        let error = start(origin).await.unwrap().unwrap_err();
        assert!(error.to_string().contains("HTTPS origin"));
    }
    let error = start(ORIGIN).await.unwrap().unwrap_err();
    assert!(error.to_string().contains("build:web:full"));
}
