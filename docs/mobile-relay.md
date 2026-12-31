# End-to-end encrypted phone access

An Ash distribution can offer **Connect Phone… → Ash Cloud** without requiring
users to deploy a relay, install SSH or open a port. After scanning, the phone
opens the selected conversation in the running desktop profile. The lock in
the phone title bar opens the encryption details.

## Trust boundary

Run two independent HTTPS origins. The trusted Web site serves the phone
client. Its JavaScript handles secrets and decrypted content. The relay
forwards binary records between the desktop and browser. It can observe
connection metadata and interrupt delivery. It cannot read or modify session
content without detection by an endpoint.

Keep the Web deployment, TLS keys, DNS and administration credentials outside
the relay operator's control. If the relay can replace the phone page, it can
read the keys before encryption. Different URL paths on one site cannot
provide this separation. Both commands reject identical origins.

## Deploy the services

Use the canonical HTTPS origins without paths, trailing slashes, credentials,
queries or fragments. Substitute the actual addresses for the two examples.
Build the binary with `cargo build --locked --release -p ash-cloud --bin ash-cloud`.
Each process binds only IPv4 loopback. Neither opens LAN discovery, private
Share, SQLite, pairing or management endpoints.

1. Run the relay behind the relay site's HTTPS proxy.

   ```sh
   ash-cloud mobile-relay --port 8877 \
     --origin https://relay.example.net \
     --client-origin https://phone.example.com
   ```

   Only `/ash/mobile/host` and `/ash/mobile/connect` accept WebSocket
   upgrades. The desktop registers with the `ash-mobile-v2` subprotocol.
   The browser must present the trusted site's Origin. Forward Host, Origin,
   Authorization, Sec-WebSocket-Protocol and X-Ash headers unmodified.
   Preserve an absent Origin on the desktop connection.

2. Run `pnpm run build:web:full` in the matching Ash checkout. Install
   `.build/desktop/web/ash` read-only on the trusted Web host. Run the
   Web process behind that site's HTTPS proxy.

   ```sh
   ash-cloud mobile-web --port 8876 \
     --origin https://phone.example.com \
     --relay-origin https://relay.example.net \
     --assets /opt/ash/web
   ```

   The Web process checks `appServer` and `mobileProtocol` in
   `web-version.json`. It serves the Sessions build at `/ash/mobile/`
   and publishes the protocol and relay origin in `/ash/mobile/config`.
   Both endpoints obtain this configuration from the trusted site and
   reject redirects and protocol mismatches. Never add third-party scripts,
   analytics or a redirect to the pairing page.

3. Use a TLS reverse proxy on each machine with a certificate trusted by
   both devices. Set X-Forwarded-Proto to `https` at the proxy. The listener
   rejects a mismatched Host or scheme. These [Caddy examples](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy)
   belong on the respective hosts.

   ```caddyfile
   relay.example.net {
       reverse_proxy 127.0.0.1:8877
   }
   ```

   ```caddyfile
   phone.example.com {
       reverse_proxy 127.0.0.1:8876
   }
   ```

4. Set `ASH_CLOUD_MOBILE_ORIGIN=https://phone.example.com` when packaging
   Ash. Only the trusted Web origin goes into the desktop release. An
   unpackaged desktop reads this setting at startup. Without it the hosted
   choice stays hidden. Both server commands also accept
   `ASH_CLOUD_MOBILE_ORIGIN` for the client site and
   `ASH_CLOUD_MOBILE_RELAY_ORIGIN` for the relay.

**Upgrading from v1** requires the Web build, desktop and both server roles
to speak v2. Retire the old combined service, drain existing connections and
pair again. Use a trusted Web origin that the previous relay cannot control.
There is no automatic plaintext fallback.

## Protocol and limits

- The desktop supplies an ownership credential and two routing digests.
  The QR fragment contains a single-use random invitation key. The browser
  removes it from the address bar before connecting. Each WebSocket sends
  only the relevant routing identifier and connection controls to the relay.
- The devices use two sequenced [HPKE](https://www.rfc-editor.org/rfc/rfc9180.html)
  contexts with fresh keys. A successful invitation proof authorizes a local
  App Server session. The encrypted response gives the phone a separate
  renewal key. The phone keeps it in tab storage and repeats the handshake
  after reload or reconnect. The local App Server token stays on the desktop.
- Anyone who gets an unused link can access the desktop profile and its tools.
  Keep QR codes, links, HTTP headers and WebSocket payloads out of logs and
  traces. The desktop enforces a five-minute invitation, an eight-hour limit
  and **Stop Access**. Closing the owning window or backend ends access.
- The relay observes IP addresses, route IDs, connection state, timing and
  sizes. Registration does not require account enrollment. Configure rate,
  bandwidth and connection limits at the edge before public rollout. The
  relay caps registrations at 1,024 and allows one active phone socket per
  desktop. The 32 MiB record limit includes encryption overhead. Set proxy
  idle timeouts above the 15-second heartbeat.
- Route both sides to one relay process. Cookie affinity cannot associate a
  separate phone with its desktop. Routes live in memory. The original
  desktop can restore a route during a 60-second interruption window. A
  restart loses route state and may require a fresh QR code.

## Verify in isolation

Run `cargo test --locked -p ash-cloud-server --lib mobile`. With the debug
binary, connected Web build and desktop build ready, run the following in
a neighboring Ash checkout on macOS.

```sh
ASH_TEST_CLOUD_BIN="$PWD/../ash-cloud/target/debug/ash-cloud" \
  node test/smoke/run.ts electron-app-server mobile-access.spec.ts --grep "Hosted Ash Cloud" --workers=1
```

The test starts both processes and separate temporary HTTPS proxies on
loopback. It rejects an invalid proof, pairs a simulated phone, checks the
lock, reloads, interrupts the tunnel, verifies a live rename and revokes
access. In-memory checks inspect unmasked relay traffic for private values.
Before rollout, verify public DNS, TLS, browser compatibility and proxy
timeouts from physical phones on separate networks.
