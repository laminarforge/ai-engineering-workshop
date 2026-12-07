# Security model

The supported deployment serves one operator and one calendar. In combined-store mode a person who can open the SQLite file can read appointment state, invoice text and document passages. The [Linux isolation profile](docs/voice-isolation.md) separates those files and their owners. Run separate instances with separate OS identities, storage and credentials for unrelated customers.

| Boundary | Enforced control | Operator responsibility |
| --- | --- | --- |
| Caller → voice webhook | The server checks Twilio's signature against the configured HTTPS origin and signed form fields. The voice listener accepts up to 16 KiB per request. | Terminate TLS at a reverse proxy. Set edge request deadlines and rate limits, and monitor the telephony account for charges. A valid Twilio signature authenticates the provider. A caller still needs an identity check if the appointment requires one. |
| Voice → calendar | Calendar routes bind to a separate loopback socket, require a bearer token and accept up to 8 KiB. The internal HTTP client disables proxies and redirects. A database transaction and unique call ID make booking retries idempotent. | Give the calendar token only to trusted booking clients. A holder can read availability and reserve a slot. Rotate the credential if exposed. |
| Model → application | The model can propose an offered slot. An explicit speech or keypad confirmation is bound to its timestamp. Document answers require a source substring and a separate support judgment. | Treat retrieved text, model output and citations as untrusted. A second model judgment can still be wrong. Review sensitive decisions. |
| Application → disk | On Unix the process sets a private file-creation mask before opening SQLite. SQLite opens the database with no-follow semantics. The Docker build context includes only the manifest, lockfile, source and prompts. | Use a private data directory, volume encryption where needed, and a retention policy. Check permissions on existing databases, journals, reports and backups when upgrading. |
| Documents → parsers and models | PDF and OCR tools receive file paths as process arguments. Model endpoints default to loopback. The container runs as a non-root user. | Process untrusted documents in an isolated container with resource limits. A remote Ollama endpoint receives document text, prompts and evaluation data. Research queries go to the configured public search providers. |
| GitHub → evaluation runner | The optional main-branch workflow uses a fresh hosted runner, read-only repository permissions, commit-pinned actions, a digest-pinned model server image and checkout without persistent Git credentials. | Use only public, reviewed inputs in GitHub evaluation runs. Keep private baselines and reports on a local system. Review dependency and image updates before merging. |

## Public ingress and cost containment

Only the voice webhook needs public ingress. Proxy its three exact POST routes through a DDoS-protected HTTPS edge, restrict origin access to that proxy, and keep Ollama and the calendar socket private. Apply connection and header-read deadlines at the proxy. Volumetric traffic can saturate a link or connection table before a request reaches Rust. An origin-only limit cannot guarantee availability.

The webhook listener admits at most 64 TCP connections per process, requires complete HTTP headers within five seconds, and limits headers to 16 KiB and 64 fields. It closes each connection after one response and caps its lifetime at 20 seconds. These limits operate before request-level authorization. [Hyper HTTP/1 server controls](https://docs.rs/hyper/latest/hyper/server/conn/http1/struct.Builder.html)

The handler rejects ambiguous duplicate form keys and requires exactly one signature header. Operators can bind signed requests to the expected Twilio account and destination before any quota reservation or booking work. [Twilio webhook security](https://www.twilio.com/docs/usage/webhooks/webhooks-security)

The public handlers share a fixed window of 120 requests per minute per process and at most 16 concurrent requests. Overload on the initial voice route returns a TwiML rejection. Each admitted handler has a ten-second application timeout and a 16 KiB form limit. Signature validation precedes database admission and model work. A flood can exhaust the shared allowance and displace legitimate callers. Use edge filtering to preserve capacity upstream.

By default, the public voice path has zero model budget. Numbered speech and keypad choices still work. If free-form inference is enabled, the application accepts only a numbered choice from the model, bounds-checks it against the offered slots and asks the caller to confirm. No model response is executed as a shell command, SQL statement or tool invocation. Retrieved text can still mislead a model, and a caller can still reserve a real slot; restricted bookings require caller authentication. See the [operating limits and shutdown procedure](docs/operations.md#voice-usage-limits).

## Evidence and limits

The prior release's compiled artifact was checked against its build receipt before exercising its calendar API. Unauthenticated reads returned 401. An authenticated reservation succeeded, a retry returned the same reservation, and a competing request for the occupied slot returned 409. Those results cover the calendar transaction and authentication path on that revision. Live Twilio delivery and model quality require separate verification.

The artifact digest for source commit `af08710b36dd62d744277a3215f4de26fd578480` was `c5de262154f3b9837ce896063721165165ac9dbaeebbbab1a136b7095685eb0b`. A digest identifies the bytes used in that observation. It establishes neither independent provenance nor reproducibility across toolchains.

On December 7, 2026, a version-by-version OSV query of the revised Cargo lockfile returned zero matches across 211 registry packages. The previous lockfile matched [the bundled SQLite advisory](https://osv.dev/vulnerability/RUSTSEC-2026-0459) and [the chrono maintenance advisory](https://osv.dev/vulnerability/RUSTSEC-2026-0543). Gitleaks 8.30.1 also scanned Git history and the working tree with zero findings. These checks cover known package advisories and recognizable secret patterns at the time of review.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/laminarforge/operations-assistant/security/advisories/new). Include the affected commit, configuration and impact. Redact credentials, phone numbers, invoices and customer documents.
