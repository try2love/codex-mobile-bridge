# Bridge VNT application transport

This crate owns the reviewed application-only VNT snapshot at
`vnt-dev/vnt-remote@aaf23b965f07b89e1c6a6a5948ea271490f57126/vendor/vnt-core`.
`upstream.json` records original file digests and both VNTS v2.0.9 binary digests.
`vendor/vnt-core/LICENSE` retains Apache-2.0; the Bridge adapter retains its own license.

The adapter exposes reliable streams, actual direct/VNTS counters and shutdown.
`bridge.remote-desktop.v1` and datagrams are reserved and rejected until separately authorized.
No TUN, routes, shell execution, generic HTTP/SOCKS proxy or peer-selected local port exists.

The private helper accepts one JSON line on stdin:
`{"settings":{...},"service_port":1234,"local_credential":"<43-character parent secret>"}`.
The parent generates the independent local credential. The optional ingress port is supplied by the
local Bridge parent only. Without it the helper exposes a loopback listener which
opens only the assigned peer/service. EOF shuts down all transport tasks.
Stdout carries readiness and statistics only; credentials never appear in argv or URLs.

Reviewed upstream changes: secure platform TLS defaults, full WSS path and sensitive
headers, explicit crypto provider, per-path traffic accounting, and removal of machine ID
discovery (Bridge supplies each node's assigned identity). Application QUIC
continues to validate the group-derived certificate fingerprint and its signature.

Build: `cargo build --release --locked`. Synchronize both consumers with
`cargo run --locked -p bridge-tools --bin sync-vnt` from the desktop repository; `-- --check` verifies digests.
