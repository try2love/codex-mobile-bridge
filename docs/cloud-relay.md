# Cloud relay and encrypted notifications

This describes the source protocol; dated deployment and validation results are
recorded separately, not a guarantee of signed push delivery. Direct LAN/HTTPS, SSH, and existing
shared-relay access remain independent. No real coding-client session is created,
resumed, or switched by cloud notification observation.

> **Legacy runtime note:** The setup and IPC details below describe the Python/Electron
> client that is retained only as migration reference. The Rust/Tauri desktop does not
> start a separate local management worker, host an HTTP Gateway, or create a Bridge
> named pipe or Unix socket. On Linux, only `bridge-cli` keeps a service process after its
> interactive console exits, using a private lock/status file and pidfd rather than a
> management socket. See [Rust client boundaries](codex-cli.md) and [Linux Rust guide](linux-rust.md)
> for the current runtime.

## Desktop setup and approval

Source desktop runs require the Python dependencies in `requirements-desktop.txt`,
including `aiohttp`, `noiseprotocol` (imported as `noise`) and `keyring`. Install
them in the interpreter used by `CMB_PYTHON` or the desktop's `python` executable,
then restart the gateway. Desktop builds include these dependencies and fail
early if they are missing in the build environment. A `cloud_dependencies_missing`
status means the local connector could not import its runtime dependencies, not
that the official cloud endpoint failed.

After cloud IPC or Python-controller source updates, restart both the desktop
application and gateway. Reloading only the renderer does not replace cached
main-process IPC validation or the running Python controller.

The Electron network panel contains **Cloud Service**. The title bar shows
**Sign In to Cloud** or **Log Out** for the current account. The service row shows
the expiry, browser address, **Renew** when available, and the web access switch.
Paired phones have their own switches on their rows. Use a phone's gear to pair
or delete it. These operations use the
existing local management worker and a field-validated IPC allowlist; they are
not exposed as unauthenticated gateway HTTP administration endpoints.

After a successful sign-in to a server that advertises web access, the desktop
enables **Allow web access to this computer** for an account and gateway that
have no recorded preference. An existing choice, including off, is preserved.
The desktop displays `capabilities.web_client.origin` in **Network access → Cloud Relay**
and at the top of **Overview → Connection addresses**. With multiple cloud
profiles, click the gear next to an account to see its web address and permission switch.
In Overview, click the address to copy it. Use **Open** to open it or **Scan** to show its QR code.
Sign in in the browser using the same cloud account. The QR code contains only
the HTTPS address. Turning the switch off hides the address; failures or an
unavailable server entry offer **Refresh address**. The address is an entry
point, not a claim that the gateway is connected or the account is entitled.

1. Click **Sign In to Cloud** to open the login dialog. **Official Cloud** is
   the first server option and the default for a new account, using
   `https://bridge.apijr.xyz`. Select **Custom Server** to enter a
   self-hosted exact canonical HTTPS origin, without a path, query, fragment,
   credentials, or explicit default `:443` port. **Server source on GitHub** opens
   the self-hosting repository in your browser. Existing custom origins remain
   selected for an already configured account. Opening the dialog or changing
   servers does not sign in, connect or move any account/device authorization;
   changing the selected origin clears the unsent password and verification code.
   **Forgot password?** sits beside the password field and **Create an account**
   is visible below the sign-in button. Only the recovery button opens password
   reset; surrounding whitespace does not, and the password label focuses its input.
   Email-code entry and **Resend code** appear
   only inside the account-creation flow, not on the sign-in or recovery screen.
   Each opens a dedicated form in the same dialog rather than a hidden drawer.
   There is no server-detection button; capability discovery remains internal to
   explicit sign-in so hosted/self-host entitlement rules still come from the
   selected server.
   **Official Cloud** uses the account server internally. The cloud card shows the
   browser entry published by the selected server when web access is allowed.
   Hosted mode requires verified email and account-wide service days; independent
   selfhost mode uses administrator-created accounts and no official payment service.
2. Log in to that selected origin/account. Hosted registration, verification,
   password-reset requests and service-days redemption have explicit desktop
   controls. The desktop shows the latest verified entitlement from the gateway,
   including after login and redemption. There is no manual service refresh in the
   panel. Click **Renew** next to the service expiry. The dialog offers
   **Buy a 30-day Official Cloud activation code (Xianyu)** when
   the signed-in account uses the official server, including inactive or expired
   service. Clicking the purchase
   button opens a QR dialog and reads the image from the official server's
   `GET /v1/sponsorship` endpoint. The desktop does not store a purchase URL or
   generate a purchase QR code. Each reopening fetches the current image;
   language changes only repaint the dialog. After purchase, redeem the code in
   the same dialog. The image request sends no account credentials.
   Hosted custom servers can accept redemption codes without showing the
   official purchase link. Self-hosted accounts without service days do not show **Renew**.
   Purchase entry and display rules are recorded in the
   [purchase dialog decision](../.agents/notes/implemented/feature/2026-11-11-sponsor-dialog-and-web-address.md).
   The mobile app does not add a purchase or external-purchase link.
   The dialog closes after the login result and current
   account are confirmed; errors stay visible without replaying the operation.
   Closing or dismissing the dialog clears passwords and the verification code.
   Registration first displays the email and six-digit code together, with **Get
   code** beside the code input. Passwords stay hidden and disabled until the
   server verifies the code. The second step locks the verified email and asks
   for a new password and confirmation; only completing this step creates the
   account, then returns to sign-in. Verification alone creates no account and
   does not enable the relay or approve a phone. Codes expire after ten minutes;
   resending has a sixty-second countdown and invalidates the previous code and
   any password-stage proof. The single-use proof is bound to the exact server
   and email, expires after ten minutes and stays only in dialog memory. Closing
   the dialog, changing email/server or submitting completion clears it. Recovery and resend
   request only the email; accepted receipts do not reveal account existence or
   confirm actual delivery. Unknown outcomes are never automatically replayed.
   Email verification links are removed from the server. Clients check for code
   support and `registration_flow: "email_code_password"` before signup; old servers must be
   updated rather than silently reverting to password-first signup or links. Password-reset links are
   retained as a separate flow.
3. The sign-in button disappears after confirmed login and returns after local
   logout. There is no manual relay-enable button. A verified active hosted
   entitlement is enforced by the server when opening and maintaining the relay; eligible
   selfhost accounts do not need paid service days. Start the ordinary gateway
   runtime separately if it is stopped. Account management does not start a
   coding client, gateway or session. The first encrypted identity check needs
   both devices online; previously verified devices remain listed while offline.
   The gateway's notification inbox and chat titles use the upstream defaults:
   enabled when no choice has been saved, with saved choices taking precedence.
   Cloud login and service checks do not inspect or change notification settings.
   Native notification permissions, per-chat reminders and **Open notification
   links in the mobile app** remain separate settings. The
   [upstream integration decision](../.agents/notes/implemented/process/2026-11-08-upstream-v2.2.0-integration.md)
   records removal of the former cloud-specific inbox initialization.
4. Sign in on the phone and select the computer. Login lists same-account desktops
   without creating requests. Saved, verified phones reconnect directly.
5. For a new connection, open the pending phone's gear on the **Cloud Service**
   card and scan the pairing QR in its settings dialog.
   Scanning grants permission: after the app verifies the full encrypted fingerprint
   and sends the QR challenge over Noise, the gateway automatically confirms access.
   No extra **Allow Connection** click is needed. A copied pairing code uses the same
   check. Unscanned requests expire after ten minutes and are not permissions.
   Repeated scans and status refreshes never retry an uncertain access write.
6. **Pair again** replaces the damaged binding for this computer, not the whole
   phone. The request identifies that exact old binding, which is shown beside the
   QR and revoked only when the new approval commits. A new phone keeps existing
   authorizations; remove an old phone separately using **Delete**.
7. To remove an old phone without pairing a replacement, open its settings, click
   **Delete**, and confirm the name and short code. This disconnects
   the phone from this computer and revokes only this pairing, even if the
   phone is offline. It must pair again to reconnect. If the cloud result is
   uncertain, check the device list before retrying.

Upgrade the server, desktop application/gateway and mobile app together. The new
flow requires `device_discovery: account_directory_v2` and `pairing_method: desktop_qr_v1`.
Server migration `007_explicit_pairing.sql` retires only unapproved legacy rows;
existing approved keys, accounts and app data do not need a reset. Closing the
existing access switch is reversible. A permanent revocation is different: the old
binding never regains authority, and its connections and queued notifications stop.

If the desktop is still signed in to the retired Official Cloud origin, use
**Log Out** at the top right of **Network access → Cloud Service**, then **Sign In to Cloud**
with **Official Cloud** selected. Local sign-out works even when the retired
server is offline. Use the same account at `https://bridge.apijr.xyz`; if already
signed in there, no action is needed. On the updated phone app, sign in to
**Official Cloud** and scan the new desktop QR. Credentials, phone
permissions, and web access grants do not cross origins. Account days and local
files stay in place. Unchanged self-hosted origins do not require re-pairing.

The cloud API verifies TLS and does not follow redirects. Similar hosts, another
account or a changed origin cannot reuse stored credentials or local approval.
If a write/refresh loses its response, refresh/reconcile status rather than
blindly resubmitting a possibly consumed operation. Cloud access does not replace
the original provider, host, conversation, owner, authentication or working directory.

## Local storage and lifecycle

- The application layer creates a separate ephemeral loopback HTTP listener and
  injects its factory into the cloud connector. Runtime dependencies are checked
  before the listener is allocated. It reuses the original business services and
  concurrency limits, but not direct-login auth, sessions, cookie namespaces or
  pairing authority. Closing it does not close the shared business services.
- Account configuration in the private data directory stores origin, account ID,
  login and gateway ID, not passwords/tokens/private keys. Historical enabled
  values do not grant or prevent server authorization. Signing out clears local activation.
- Account/device tokens and control/preview key material are scoped by exact
  origin and account ID. macOS uses the existing profile-owned encrypted vault;
  Windows/Linux keep the native OS vault. macOS legacy logins require an explicit
  migration that may prompt once for Keychain access and preserves the original
  device identity, keys and legacy item. Startup and refresh never read legacy
  Keychain. Vault failure is an error; no plaintext credential fallback is permitted.
- `cloud-entitlement.json` caches scoped display metadata. Neither the connector
  nor the panel schedules qualification queries. Hosted eligibility, real expiry,
  account/session validity and revocation are checked by the cloud server;
  changing client code or clocks cannot bypass them. A failed display query does
  not interrupt an independently authorized live connection.
- Confirmed service-days redemption immediately reads entitlement and returns
  the receipt plus updated service status. If that read fails, the desktop says
  the code was redeemed but the status refresh failed; it must not submit the
  code again automatically. Lost/unconfirmed redemption writes keep the existing
  scoped request journal and are not replayed. Service display reads retry only
  when explicitly requested.
- Local approval pins and runtime status remain private. Account change, expiry,
  logout or binding revocation fences old channels and unapproved device proofs.
  Logout clears local account activation and vault tokens before attempting remote
  session revocation. It never rotates a refresh token or requires signing in again.
  The result separates confirmed local logout, remote revocation confirmation and
  credential-vault cleanup errors. Missing/expired credentials or an offline server
  do not keep the desktop signed in; unavailable vaults get an explicit cleanup
  warning, not a claim that stored credentials were erased. Local key material and
  scoped approval pins remain in the platform's vault/private data directory.
  The renderer restores sign-in from the confirmed logout result without requiring
  another status read. Unknown logout responses are reconciled with a
  read-only status request, never an automatic logout retry. Late service reads
  cannot restore old entitlements, and a signed-out snapshot received before the
  logout response does not discard the completion feedback.
  Offline logout cannot prove the remote session was removed. Offline revocation
  similarly cannot confirm remote removal.
- `cloud-access.json` keeps permission separate from immutable trusted keys.
  A trusted key without an explicit access record never allows a business request.
  Encrypted proofs use `cloud-device-proofs.json`; old proof files are not imported.
  Closing a switch fences disk/runtime access before cloud I/O, including a failed
  credential-vault lookup. If storage itself fails, the running connector keeps an
  in-memory fence and explicitly warns that the disabled state was not saved.
  Reads can reconcile a confirmed close, but cannot silently accept an unknown opening.
  The desktop access POST carries an expected revision; every close advances the
  server fence even when the earlier opening committed first.
- Mobile directory sync runs at login/restore/resume and every three foreground
  seconds, with bounded backoff and no overlapping task. Account changes and
  backgrounding cancel the native HTTP/proof reads; old responses cannot install
  another account's device or keys. The cloud service view and chat busy lock do
  not own this sync. Cloud device info is read-only; only direct connections can
  be removed from the phone.
- Control transport uses `bridge-relay-v2`, with one persistent Noise session per
  binding and eight concurrent logical request streams. Four-chunk credits bound
  each direction; response completion/cancellation affects only its stream.
  Idle heartbeat is 20 seconds with a 10-second response deadline. Reconnection
  uses bounded jittered backoff and never replays uncertain writes. Preview and
  pairing identity formats remain unchanged. Upgrade the three components together;
  this transport upgrade retains current accounts, databases and paired keys.
- Refresh requests persist a `request_id` before networking. The server recovers
  the same encrypted rotation result for five minutes without extending the old
  session lifetime. A different request ID using a spent token still revokes the session.
- `cloud-notifications.sqlite3` is the private durable notification outbox. It
  stores event/binding identity, random notification ID, expiry, encrypted preview
  and bounded retry/cancellation state. It contains no command queue. Initialization
  creates the current tables; historical development schemas are not migrated or
  repaired. Current-format receipts survive normal restarts.
- Cloud notification reads reuse the existing notification policy and original
  passive client state; they must not attach a different owner or activate a chat.

Do not copy the private data directory into a shared folder, build artifact, or
repository. Do not print QR secrets, tokens, preview keys, ciphertext or private
conversation payloads in diagnostics.

## Relay and cloud notifications

The sibling MIT Go/PostgreSQL server serves hosted and independent selfhost modes
through `/v1` account, device-directory, access, WebSocket and push APIs. It is
distinct from this repository's older `relay/` service and direct `/api/mobile/push`
APNs/FCM/Live Activities adapters. U-Push delivery belongs to the cloud server;
the desktop has no direct U-Push registration, ACK or vendor signing adapter.

The private loopback listener uses in-memory sessions scoped to the relay
connection, without a separate browser session deadline. Every forwarded request
checks the current account, entitlement, binding permission and phone key.
Disabling access or disconnecting clears its internal sessions, and an explicitly
revoked session is rejected without issuing a replacement or replaying a request.
Direct browser session lifetimes are unchanged.

Native Android and iOS notification readers use separate loopback grants for
saved, cryptographically proven bindings. Their scope permits only notification
subscription, inbox reads, authentication metadata and marking that inbox read;
it cannot serve workbench pages, drafts, chat history or commands. Flutter and
these native grants fetch cloud inbox snapshots through authenticated HTTPS and
receive binding-scoped SSE invalidations, without starting VNT. The desktop
answers fixed requests after checking the active binding and local pin; the
inbox and read marker are encrypted with the paired control keys. Returning home
closes the workbench without retiring these sources. Notification cursors use
the stable cloud account/computer identity rather than the temporary port.
Android retains the existing opt-in foreground-service limits; iOS retains
foreground-only reception. This source integration does not configure APNs or
vendor background push.

Cloud workbench traffic still uses VNT. While an authorized phone session is
using VNTS, the phone can request a probe round and the desktop can answer once.
The cloud saves the binding's next deadline across reconnects and restarts. Waits
grow from 1 minute to 60 minutes; the existing relay stream stays open while it
waits or tries a direct route. See the [probe backoff decision](../.agents/notes/implemented/architecture/2026-12-05-vnt-probe-backoff.md).

After `response_end`, the desktop leaves the per-request channel open for the
phone to close, draining at most four trailing credits for at most five seconds.
It must not race the receiver with an immediate outer Close; missing completion
or cancellation never causes an automatic replay. The
[response-close decision](../.agents/notes/implemented/bug-fix/2026-11-04-cloud-response-peer-close.md)
records the real three-component regression and device verification.

Control records use Noise KK with a 32 KiB maximum. Preview keys are separate and
use single-message Noise K, with at most 1 KiB of plaintext. The complete APNs
JSON is at most 4 KiB; invalid/oversized/unavailable previews allow only safe
generic text or suppression. A preview key cannot execute or approve a command.
Unknown writes are never automatically replayed, and no offline commands are added.

The desktop persists one random notification ID per event and approved binding.
Direct and vendor deliveries share that ID. Mobile persists receipts before ACK;
ACK is not a read marker, approval or command. Direct leases last 45 seconds and
events expire after one hour. Initial observation is quiet. Lost notification
send/cancel responses retry only with the same bounded, idempotent identity and
ciphertext; command writes do not use that retry path.

The cloud Go server, not the desktop/mobile app, holds production vendor signing
secrets. Android client Message Secret and server App Master Secret are different
credentials. Vendors and operators still process installation/routing/delivery
metadata and ciphertext; encrypted previews are not a claim of zero SDK collection.

## Native variants and consent

Ordinary Flutter Android release/profile is vendor-SDK-free. Production U-Push
requires explicit build opt-in and separate native device consent. The Lenovo
debug manual-console grant and credentials do not carry over to production.
Ordinary iOS does not enable APNs or embed the notification service extension;
the `cloud` flavor has a preview-only NSE and separately configured App Group and
Keychain access group. Neither notification handling nor a tap authorizes a chat
action. The companion documents its exact variables and platform gates in
`docs/cloud-notifications.md`, `docs/privacy.md`, and `docs/release-checklist.md`.

Withdrawal blocks new app-owned cloud notifications and resets the quiet baseline,
but keeps unexpired receipts and preview credentials for deduplication/reconciliation.
Native SDK disable, authenticated server endpoint disable, local binding/account
removal and vendor metadata deletion are different operations. Offline/failed
revocation is not confirmed remote removal; U-Push disable is not unregister or
full common/asms deinitialization. Ordinary direct functionality stays available.

## Local validation

Use an isolated Python environment containing `requirements-desktop.txt` (including
`requirements-relay.txt`), never a production data directory. The test runner does
not install missing dependencies; cloud encryption tests need `noiseprotocol`.

```sh
python -B scripts/test-backend.py --source-only -p 'test_cloud_*.py'
python -B scripts/test-backend.py --source-only -p 'test_mobile_push.py'
node --test tests/cloud-desktop.test.cjs tests/cloud-i18n.test.cjs tests/cloud-panel-ui.test.cjs
python -B scripts/test-backend.py --source-only
npm run test:desktop
```

Tests use synthetic accounts/keys and local fixtures. The network listener fixture
explicitly selects an unavailable Codex metadata binary so it cannot accidentally
launch the installed runtime and its Git helpers. Assertions still verify traffic,
listener shutdown, child exit and temporary-directory cleanup; no cleanup failure
is ignored or skipped.

Status/config JSON replacement retries Windows sharing denials for at most two
seconds, preserves the original document on failure, and cleans temporary files.
This does not retry chat commands or suppress persistent filesystem errors.

Go/PostgreSQL tests, Noise vectors, host Flutter/Rust checks, Android compilation,
and native source/CI structure checks are separate from Linux race/Compose execution,
macOS Swift/Xcode, signed-device delivery and store review. See the cloud server's
`docs/implementation-status.md` for dated results and remaining failures. A prior
green CI run or Lenovo console snapshot does not validate the current dirty changes.
