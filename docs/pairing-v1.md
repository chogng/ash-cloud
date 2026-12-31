# Ash Cloud pairing v1

## QR payload

The QR carries one ASCII string. The following is a nonfunctional test vector.

```text
ASH-CLOUD/1/PAIR/192.168.1.10:8876/0123456789ABCDEFGHJK
```

- Require the exact case-sensitive prefix `ASH-CLOUD/1/PAIR/`. Reject unknown versions, extra fields, whitespace, paths and queries. The whole string is at most 64 bytes.
- Accept a canonical dotted-decimal IPv4 address in `10.0.0.0/8`, `172.16.0.0/12` or `192.168.0.0/16`. Require a decimal port from 1024 through 65534 without leading zeros. Construct the HTTPS origin locally.
- The final component is a 20-character code drawn from `0123456789ABCDEFGHJKMNPQRSTVWXYZ`. The manual form groups characters in fives. Only manual input accepts separator removal and transcription corrections.
- The QR and the manual code grant the same content management access. The first successful redemption consumes both. A new `pair` command replaces any pending code. The server expires a pending code after five minutes, five failed redemption requests or a restart. A wrong local proof check does not send a redemption request.

An app scanner should keep the payload in memory. Never forward it to a browser, analytics service, web QR decoder or system URL handler. Confirm the address and access level with the user before connecting.

## Exchange

1. Request `GET /v1/pair` on the selected LAN HTTPS origin. Use a disposable connection with no credentials, cookies, redirects or proxy. This anonymous request can receive an unknown certificate. Capture the actual peer leaf in DER format and limit the response to 16 KiB. The JSON body contains `ca` (the PEM certificate) and `proof` (64 lowercase hex characters).
2. Compute the lowercase hex SHA-256 digest of the peer leaf DER. Join the four fields below with a single LF between fields. Preserve the exact decoded PEM string, including its original line breaks. Encode the result as UTF-8. Compute HMAC-SHA256 using the ungrouped code as the ASCII key and compare against the proof in constant time.

   ```text
   ash-cloud-pair-v1
   https://192.168.1.10:8876
   <leaf SHA-256 hex>
   <CA PEM>
   ```

3. Verify certificate dates, the CA flag, server authentication usage, exact IP subject alternative name and the leaf signature under that CA. Stop on any mismatch. Close the anonymous connection.
4. Open a new HTTPS connection using the verified CA, normal host verification and no redirects. Send `POST /v1/pair` with `Content-Type: application/json` and `{"code":"0123456789ABCDEFGHJK"}`. The response contains an independent 64-character lowercase hex `token`. The response also includes a public 32-character lowercase hex `deviceId`. On an expired or replaced code, request another invite from the server operator.
5. Store the origin, CA and device token in platform secure storage. Scope the trust to the paired address and its private chat listener. Restrict management credentials to the original API origin. Keep the operating system trust store unchanged. Forgetting the server clears local credentials and trust. The original administrator can revoke one device on the host with `ash-cloud admin revoke DEVICE_ID`. Server-side admin token rotation invalidates all issued device credentials. Device tokens cannot issue pairing codes, inspect the installation or manage other devices.

The public proof allows offline checking of guesses. Retain the full 100-bit random code for v1. A short numeric PIN would require a different authentication protocol.

## Execution devices

The owner issues an execution invitation over loopback using the original installation key and `POST /v1/pair/device-code` with `{"account":"studio","name":"mac"}`. Identifiers start with a lowercase ASCII letter or digit and may also contain dots, underscores and hyphens. Maximum lengths are 32 for accounts and 31 for device names. Each name must be unique within its account. The response contains a grouped `code` and `ttl` in seconds. Both invitation types share the single pending code slot, lifetime and attempt budget.

The native client performs the same anonymous challenge and fresh verified HTTPS handshake. It redeems the ungrouped code at `POST /v1/pair/device`. Only the server-saved account and name determine membership. Using an invitation on the wrong redemption route fails. The resulting credential authorizes the LAN execution routes exclusively. The CLI saves the origin, CA, ID and credential under the private data directory. The target separately authorizes one controller ID for a live session. See [Cloud device execution](architecture.md#cloud-device-execution).

## Compatibility test

After building the release binary, run `node scripts/check-pairing.mjs` with the adjacent Ash checkout and its JavaScript dependencies installed. The test starts a disposable LAN instance, decodes the Unicode QR with Ash's decoder, imports the desktop pairing client, and exercises replacement, redemption and replay rejection. Set `ASH_SOURCE` or `ASH_TEST_PORT` for nondefault locations or ports.
