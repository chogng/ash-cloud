# Collaboration on Ash Cloud

The normal Cloud executable serves the existing Ash collaboration v1 APIs on its main port. Channels, messages, channel notes and shared documents work with no LiveKit installation. A new data directory gets its own collaboration database and deployment credential.

**Moving an existing deployment?** Import before the first start of this version. A normal start initializes a new collaboration store and the import command refuses to replace it.

## Import an existing host

1. Stop writes and end active calls on the old host. Stop `ash-collab-server` and the target Cloud instance. Keep the original database, including any SQLite sidecars, and back up the Cloud installation if present.
2. Use the old database file as the source. The target can be an existing Cloud data directory from before collaboration support or a fresh directory. Keep the same `--data-dir` for subsequent commands.

   ```sh
   ./ash-cloud admin import-collaboration /srv/ash/collaboration.sqlite3 --data-dir ./team
   ```

3. To retain the old deployment credential, copy it to a private `collaboration.token` in the data directory before startup, or supply it through `ASH_COLLABORATION_BEARER_TOKEN` on first start. Otherwise Cloud generates a new one. Use a dedicated value with at least 32 visible ASCII bytes. A different environment value on later starts stops startup. Preserve the renderer origins, proxy and media settings described below.
4. Start the server and verify both stores.

   ```sh
   ./ash-cloud up --data-dir ./team
   ./ash-cloud admin check --data-dir ./team
   ./ash-cloud admin status --data-dir ./team
   ```

5. Keep using the existing collaboration address if the proxy is unchanged. Otherwise reconnect using the new Cloud origin and each member's saved credential. Confirm the channel tree and open an existing note before retiring the old deployment. Invitations, saved connections and document references can still point to the previous address. Issue new connection details where needed.

Import takes a SQLite snapshot including committed WAL pages. It checks integrity and the room and space tables, preserves member records, and refuses to overwrite the destination. The Ash libraries apply their own component migrations on open. Keep the original files for rollback. Do not run two call coordinators for the same deployment. For rollback, stop Cloud before restarting the old host. Writes made after the copy are independent.

## Connect Ash

Open **系统设置 → 协作服务** on the local console as the installation administrator. Use the main HTTPS origin without a path for LAN users. For local development the loopback origin is `http://127.0.0.1:8876` by default. Use the main origin for both channels and standalone document rooms.

- On the host, run `./ash-cloud collaboration-token` to get the deployment credential. Keep this output private. In Ash, use **Connect Channels → Create Collaboration Space** with the origin and this credential. Invite other members through **Members and Permissions**. Keep a private copy of the owner's sign-in key.
- A standalone room owner can use the deployment credential to create a document room and issue scoped invitations. Channel notes use grants derived from channel membership. Each channel member uses their own sign-in key.
- Cloud pairing and the console key manage Cloud content. They confer no collaboration membership. Remove members in the collaboration space or room separately from revoking a paired device.
- For shared documents and channel notes, set `ASH_COLLABORATION_ALLOWED_ORIGIN` before starting Cloud. Use the exact origin of the Ash renderer, including scheme and any non-default port. Multiple origins are comma-separated. Omit paths and trailing slashes. For example, a browser editor running at `https://editor.example` needs that origin in the allowlist. Requests without an Origin header still require bearer authentication. By default all requests carrying an Origin header are denied.
- The channel client and editor fetch transport use their own certificate trust. Cloud pairing alone does not install the Cloud CA in those trust stores. For LAN use follow the [certificate instructions](../README.md#external-browsers-and-link-recipients) for the client. The main listener enforces the configured IP and port. The private share and site listeners have no collaboration routes.

## Optional LiveKit

Use the [host file](#tailscale-serve) or the environment before `up` or `start`. Restart Cloud after changing settings. A `livekit` object and any `ASH_LIVEKIT_*` deployment settings are mutually exclusive. Incomplete settings fail startup. Without either source the media mode is `disabled`. Calls return 503 and no media process starts.

| Setting | Purpose |
| --- | --- |
| `ASH_LIVEKIT_SERVER_URL` | Client signaling endpoint, e.g. `wss://media.example`. Loopback development can use `ws://127.0.0.1:7880`. |
| `ASH_LIVEKIT_API_URL` | Server-side administration endpoint. Use HTTPS for remote deployments. |
| `ASH_LIVEKIT_API_KEY` | Key ID in the LiveKit deployment. |
| `ASH_LIVEKIT_API_SECRET` | Matching secret of at least 32 bytes. Keep this in the host's secret configuration. |
| `ASH_LIVEKIT_SERVER_PATH` | Optional absolute path to a separately installed, trusted LiveKit executable. |
| `ASH_LIVEKIT_CONFIG` | Optional absolute path to its private YAML configuration. |
| `ASH_LIVEKIT_MODE` | For a managed child, choose `onDemand` (default) or `always`. Omit for external servers. |

**External service** uses the first four settings. The operator manages the process. Cloud can retry pending room operations after an outage and leaves the process running at shutdown.

**Managed service** adds both the executable and YAML paths. Use a dedicated `http://127.0.0.1:PORT` administration endpoint with an explicit port of at least 1024. Configure the same port and key pair in the YAML. Keep these files private. Cloud starts the executable with `--config` and shares one child across rooms. It refuses to adopt a process on an occupied port. Stopping Cloud also stops its child. Install LiveKit separately.

- `onDemand` launches on the first authorized request for media or pending room recovery. The process stays up between calls. A subsequent request can replace an exited child.
- `always` attempts to launch at Cloud startup, before `up` reports readiness. A supervisor restarts the child if it exits, even without calls. If the port is busy or the launch fails, Cloud continues serving other features and logs retries with a delay of up to 30 seconds. Use `admin status` to check the child separately. Missing files or invalid deployment settings still fail configuration validation. This mode follows Cloud's lifetime and does not install an OS login service.

Clients connect directly to LiveKit. Provide reachable signaling and media addresses, including the required UDP/TCP or TURN connectivity for the selected deployment. A loopback signaling URL works only for clients on the host. Cloud's LAN certificate and web port do not configure LiveKit networking.

## Tailscale Serve

For an existing tailnet deployment, keep the node name, HTTPS ports, key pair and media addresses. Check `tailscale serve status` before the switch. Stop the old standalone processes and disable their automatic launch. Avoid legacy stop scripts that remove the Serve routes. Import the database and credential before starting Cloud.

Create `collaboration.json` in the Cloud data directory. Replace the sample node name and key ID. The optional `allowedOrigins` list adds exact editor origins to the environment allowlist. Omit `proxy` to disable the extra listener. Omit `mode`, `serverPath` and `config` for an externally managed LiveKit.

```json
{
  "proxy": {
    "port": 7883,
    "origin": "https://node.example.ts.net:8444"
  },
  "allowedOrigins": [],
  "livekit": {
    "mode": "always",
    "serverUrl": "wss://node.example.ts.net:8443",
    "apiUrl": "http://127.0.0.1:7880",
    "apiKey": "replace-with-existing-key-id",
    "secretFile": "livekit/api.secret",
    "serverPath": "livekit/livekit-server",
    "config": "livekit/livekit.yaml"
  }
}
```

Paths may be absolute or relative to the data directory. Install the trusted executable separately. Copy the existing YAML and put the matching secret alone in `api.secret`. Protect the directory and executable with mode 700 and the settings, secret and YAML with mode 600 on Unix. The example uses a loopback HTTP port of 7880. Keep the node's Tailscale IPv4 address in the LiveKit RTC settings and allow the configured media port (for example UDP 7882) between participants and that node. Serve handles HTTPS and WSS only in this setup.

If the following mappings already exist, leave them in place. Otherwise configure unused ports on the Serve host.

```sh
tailscale serve --bg --https=8444 http://127.0.0.1:7883
tailscale serve --bg --https=8443 http://127.0.0.1:7880
```

Use the collaboration-only listener at `127.0.0.1:7883` as the upstream. Never forward the main loopback console port. The proxy listener requires the configured HTTPS authority in `Host` and `X-Forwarded-Proto: https`. It exposes only the collaboration API and keeps the normal credentials and browser-origin checks. Its configuration is independent of LAN discovery and `up --local`. Cloud leaves Serve mappings in place when it exits.

Clients use HTTPS on 8444 and receive the WSS address on 8443 when joining a call. With the example above, signaling is available as soon as LiveKit starts. In `onDemand` mode, 8443 can return 502 before the first call. An HTTP probe alone does not start the child.

## Data and diagnostics

`admin status` reports the main `collaboration.origin`, optional `proxyOrigin` and `media` mode (`disabled`, `external`, `onDemand` or `always`). For managed media, `mediaRunning` shows whether the child is running. It can be null during startup and is null for external or disabled media. The authenticated `/v1/info` includes `collaboration.protocol` and `collaboration.calls`. No LiveKit keys or collaboration credentials appear in either response.

`collaboration.sqlite3` contains rooms, spaces, grants, messages and call state. Content sync, the content quota and the content migration ledger remain separate. CLI, scheduled and web backups include the collaboration store and credential when present. Each SQLite file has a consistent snapshot. There is no transaction across the two databases. **Back up the host-specific `collaboration.json`, LiveKit executable, YAML and secret separately.** After restoring to a new directory, check revoked access, node addresses and host settings before starting it. Older Cloud backups without collaboration files remain restorable.

In a source checkout on the Serve host, run `node scripts/check-tailnet.mjs [data-dir]` to verify TLS, authentication and route isolation without starting a call. This checks the configured node via its Tailscale IPv4 address with normal hostname certificate verification. It bypasses local DNS for the test process only. Add `--audio` on a disposable deployment to send test audio between two browser clients. The script closes the call and leaves its history in the target database. This requires Chromium, `playwright-core` and `livekit-client` from the adjacent Ash checkout (override with `ASH_SOURCE`).

## Optional end-to-end test

Use a disposable loopback deployment with a separately installed LiveKit server. The test exercises lazy and always-on startup, occupied port recovery, child restart on Unix, device grants, permission changes, restart recovery, a channel call, and shutdown ownership. Supply `--legacy /path/to/ash-collab-server` to test import. Add `--audio` with the Python `livekit` package installed to send a test signal between two clients.

```sh
python3 -B scripts/smoke-collaboration.py target/release/ash-cloud /path/to/livekit-server
```
