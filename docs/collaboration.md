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

## Local console

Use the installation key on the loopback console. The five pages live under **协作服务**. They are unavailable through the proxy, LAN admin API, private links and paired credentials. The loopback pages read `GET /v1/admin/collaboration/{channels,documents,calls,meetings,media}`. Lists use zero-based `page` and return up to 12 items. Actions use `POST /v1/admin/collaboration/manage`. The server does not accept arbitrary upstream URLs or paths.

- **频道管理** shows counts and local row numbers. Connecting a space requires a member credential. The server checks the member's role and current revision for edits, invitations and access changes. Creating a space requires the deployment credential. Save the new owner's sign-in key before closing the dialog.
- **文档协作** shows versions, checkpoint positions and clients seen in the last minute. Member management requires a room owner key. Channel notes inherit channel membership. The origin list saves exact HTTP(S) origins in `collaboration.json` and applies the change immediately. Environment entries remain active.
- **通话管理** distinguishes registered devices from live connections. Elapsed time is for the current LiveKit room. An ended call has no historical duration. Ending a call requires its owner credential.
- **会议管理** shows status and counts without transcripts, titles, speaker names or the text of assignments. Retention defaults to 0 (keep indefinitely). Enabling 1–3650 days permanently removes expired ended meetings, their segments, minutes and claims from this database, including existing records. Cleanup processes up to 100 meetings per minute. Backups and material copied elsewhere are unaffected. Restoring a database also restores the retention setting.
- **媒体服务** queries authenticated LiveKit room statistics. A successful probe does not test client connectivity. Inspecting a dormant child leaves it stopped. A manual restart requires a managed child and an API response with no rooms. File-configured managed deployments can switch between always-on and on-demand operation. Switching to on-demand leaves a running child alone. External media remains under the control of its operator.

The console never stores member or room credentials in browser storage. Leaving the page drops the selected identity. Settings file updates reject a changed file. Restart Cloud to load manual edits before making further changes in the console.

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

## Channel meeting transcription

Use matching Ash desktop, media helper and Cloud builds. Install a local dictation model in Ash settings on the host device. The channel owner can start transcription during an active channel call. Each attendee confirms before the assistant joins. An unconfirmed arrival suspends transcription. Withdrawing consent pauses the recorder and rotates the LiveKit room, which can briefly interrupt the call. The owner can resume after reconnecting. Stopping transcription leaves the call open.

The host runs a listen-only assistant with automatic subscription disabled and a separate local recognizer for each microphone, up to eight tracks. Cloud checks the current room, member, microphone SID, consent and recorder lease before accepting final text. The host desktop is trusted to run the supplied recorder and report the recognized text accurately. No raw audio is stored. If the recorder stops checking in, its lease expires after 12 seconds. Incomplete phrases are discarded on interruption.

The channel's **Meeting history** action works outside a call. Only confirmed attendees who still have channel access can read a transcript. Meeting records and speaker names remain in `collaboration.sqlite3` and its backups. Automatic expiry is off by default. See [meeting retention](#local-console).

Open a meeting to review the transcript, including gaps caused by pauses, lost recorder leases or room changes. An owner with read access can select **Generate minutes** after transcription ends and choose a range of statements. Confirming sends the selected text, speaker names, times and sequence numbers to the configured Ash model provider. Each summary, decision and action item links to the corresponding statements. Action items are suggestions and never execute tools. Check the cited speech before relying on the draft.

Cloud stores each successful version with the meeting. Readers see the latest version, including a notice when it covers only a selected range. A failed generation leaves the transcript and previous version available. Removing channel access also removes access to the transcript and minutes. These records follow the same database and backup retention as the transcript.

### Questions, shared notes and follow-up tasks

An authorized attendee can use **Ask about this meeting** in Ash desktop during or after a meeting. Each question sends the question and the current transcript range to the configured model. Answers link to the supporting statements. Questions and answers stay out of the meeting database and channel chat. The model receives no tool access or private session history. For a long meeting the host processes batches of statements independently, so check the cited statements for context.

An owner or editor with transcript access can share selected minutes, an answer or a reviewed task reply. The preview can be edited. **Append to channel notes** inserts that text into the channel's existing Arkdown document. Channel notes have their own audience, which can include people who were absent. Later changes to the minutes or transcript access do not retract a published copy.

Use **Claim** to reserve an action item. The assignee can release it before execution. **Prepare task** shows the workspace and an editable request. **Confirm and start task** launches a private Code session under the normal approval policy. Review progress and approvals in that session. The meeting page can preview the final reply only while the thread contains a single completed turn. Sharing that reply requires a separate confirmation.

Cloud stores the claimant, the action identity and an opaque execution ID. Replaying the same reservation is safe. Other execution IDs cannot take it over. Identical actions with the same cited statements retain their claims when minutes are reordered. The link to the private session and workspace stays in the claimant's local Ash profile. Keep that profile to resume an interrupted submission.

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

Use a disposable loopback deployment with a separately installed LiveKit server. The test exercises lazy and always-on startup, occupied port recovery, child restart on Unix, device grants, permission changes, restart recovery, a channel call, and shutdown ownership. Supply `--legacy /path/to/ash-collab-server` to test import. Add `--audio` with the Python `livekit` package installed to test audio delivery, microphone-only meeting subscriptions, consent, revocation and history across calls.

```sh
python3 -B scripts/smoke-collaboration.py target/release/ash-cloud /path/to/livekit-server
```
