# Security model

The supported deployment serves one operator and one calendar. A person who can open the SQLite file can read the appointment state, invoice text and document passages. Run separate instances with separate OS identities, storage and credentials for unrelated customers.

| Boundary | Enforced control | Operator responsibility |
| --- | --- | --- |
| Caller → voice webhook | The server checks Twilio's signature against the configured HTTPS origin and signed form fields. The voice listener accepts up to 16 KiB per request. | Terminate TLS at a reverse proxy. Set request deadlines, rate limits and call spending limits there or with the telephony provider. A valid Twilio signature authenticates the provider. A caller still needs an identity check if the appointment requires one. |
| Voice → calendar | Calendar routes bind to a separate loopback socket, require a bearer token and accept up to 8 KiB. The internal HTTP client disables proxies and redirects. A database transaction and unique call ID make booking retries idempotent. | Give the calendar token only to trusted booking clients. A holder can read availability and reserve a slot. Rotate the credential if exposed. |
| Model → application | The model can propose an offered slot. An explicit speech or keypad confirmation is bound to its timestamp. Document answers require a source substring and a separate support judgment. | Treat retrieved text, model output and citations as untrusted. A second model judgment can still be wrong. Review sensitive decisions. |
| Application → disk | On Unix the process sets a private file-creation mask before opening SQLite. SQLite opens the database with no-follow semantics. The Docker build context includes only the manifest, lockfile, source and prompts. | Use a private data directory, volume encryption where needed, and a retention policy. Check permissions on existing databases, journals, reports and backups when upgrading. |
| Documents → parsers and models | PDF and OCR tools receive file paths as process arguments. Model endpoints default to loopback. The container runs as a non-root user. | Process untrusted documents in an isolated container with resource limits. A remote Ollama endpoint receives document text, prompts and evaluation data. Research queries go to the configured public search providers. |
| GitHub → evaluation runner | The optional main-branch workflow uses a fresh hosted runner, read-only repository permissions, commit-pinned actions, a digest-pinned model server image and checkout without persistent Git credentials. | Use only public, reviewed inputs in GitHub evaluation runs. Keep private baselines and reports on a local system. Review dependency and image updates before merging. |

## Evidence and limits

The prior release's compiled artifact was checked against its build receipt before exercising its calendar API. Unauthenticated reads returned 401. An authenticated reservation succeeded, a retry returned the same reservation, and a competing request for the occupied slot returned 409. Those results cover the calendar transaction and authentication path on that revision. Live Twilio delivery and model quality require separate verification.

The artifact digest for source commit `af08710b36dd62d744277a3215f4de26fd578480` was `c5de262154f3b9837ce896063721165165ac9dbaeebbbab1a136b7095685eb0b`. A digest identifies the bytes used in that observation. It establishes neither independent provenance nor reproducibility across toolchains.

On December 7, 2026, a version-by-version OSV query of the revised Cargo lockfile returned zero matches across 211 registry packages. The previous lockfile matched [the bundled SQLite advisory](https://osv.dev/vulnerability/RUSTSEC-2026-0459) and [the chrono maintenance advisory](https://osv.dev/vulnerability/RUSTSEC-2026-0543). Gitleaks 8.30.1 also scanned Git history and the working tree with zero findings. These checks cover known package advisories and recognizable secret patterns at the time of review.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/laminarforge/ai-engineering-workshop/security/advisories/new). Include the affected commit, configuration and impact. Redact credentials, phone numbers, invoices and customer documents.
