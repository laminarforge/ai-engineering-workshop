# Isolating the public voice service

The voice process needs appointment times, call state and usage counters. It has no business reason to open document passages or invoice text. In the combined deployment all of these live in one SQLite file. An HTTP authorization check does not limit the files a compromised process can read.

The Linux profile uses two OS identities. The operator owns the document database under a private directory. The `operations-voice` service account owns only its calendar state. Its unit binds both listeners to loopback, receives secrets through systemd credentials, drops Linux capabilities, and requests a read-only system filesystem, a private temporary directory and a mask over the operator directory. TLS terminates at a separate local reverse proxy. [Service unit](../deploy/systemd/operations-voice.service) · [systemd execution controls](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html)

| If an attacker controls the voice process | Consequence |
| --- | --- |
| Reads or modifies its calendar file | Bookings and local quota counters are exposed. A process with write access can bypass application quotas. Configure independent provider limits and monitor provider usage. |
| Reads its own service credentials | The calendar token and Twilio webhook credential are exposed. Using a Twilio account auth token carries account-level risk. Revoke affected credentials during incident response. |
| Opens the operator database | Private directory ownership denies access to the service account. The unit also masks `/var/lib/operations-operator`. Other copies, exports and backups need the same file ownership discipline. |
| Contacts another service | The unit requests loopback-only IP traffic. Local services still need their own authorization. IP filtering depends on host cgroup/BPF support; verify it on the target host. |

## Provision

Use a root-managed Linux host with systemd and an installed Linux release binary at `/usr/local/bin/operations-assistant`. Keep an existing operator account for the CLI. As administrator, install the supplied sysusers definition and service unit from the repository root.

```sh
install -m 0644 deploy/systemd/operations-voice.conf /usr/lib/sysusers.d/operations-voice.conf
systemd-sysusers /usr/lib/sysusers.d/operations-voice.conf
install -m 0644 deploy/systemd/operations-voice.service /etc/systemd/system/
install -d -m 0700 -o operations-voice -g operations-voice /var/lib/operations-voice
install -d -m 0700 /etc/operations-voice
```

Place the operator database in a directory owned by the operator with mode 0700. Keep its database files at 0600. Provision `twilio.token` and `calendar.token` under `/etc/operations-voice` using the deployment's secret manager, as root-owned 0600 files. The application reads copies delivered by systemd. Set the actual `PUBLIC_URL`, `TWILIO_EXPECTED_ACCOUNT_SID` and `TWILIO_EXPECTED_TO` in a root-owned 0600 `service.env` there. The unit defaults voice inference to zero. Complete any migration before the first start.

```sh
systemd-analyze verify /etc/systemd/system/operations-voice.service
systemctl daemon-reload
systemctl enable --now operations-voice.service
systemctl status operations-voice.service
systemd-analyze security operations-voice.service
```

Check that startup reports the expected loopback addresses. Route the three voice POST paths from the TLS proxy on the same host. A security-analysis score is a configuration review. Verify filesystem permissions and provider configuration independently. To add availability after startup, execute the following as the calendar service user with the desired future time.

```sh
operations-assistant --db /var/lib/operations-voice/calendar.sqlite slot '2030-06-03T09:00:00-05:00'
```

## Move an existing calendar

Quiesce booking writes and call admissions for the cutover. As the operator, export into a new path inside a private staging directory.

```sh
operations-assistant --db operations.sqlite export-calendar calendar-export.sqlite
```

The export opens the source read-only, copies an explicit column list in one SQLite transaction and publishes a fresh file without overwriting an existing destination. It preserves booked slots, active call selections and quota history. Older releases without the two quota tables start with empty ledgers. Document and invoice pages never enter the exported file. Keep the original database private and retain it until the cutover is verified. [Export implementation](../src/store.rs)

Before starting the new service, install the export as `/var/lib/operations-voice/calendar.sqlite`, owned by `operations-voice` with mode 0600. Use an empty destination directory; avoid overwriting a live database or its journal. Compare slot and reservation counts in the source and destination. Resume booking through one service. Rolling back after new bookings requires reconciling those writes to avoid losing reservations or reopening occupied slots.

## Observed evidence

On macOS arm64, a real build of commit `4e8a00def9f7c83ae4a51c1f2ec3ace00183eb32` matched its receipt digest `f407fa3f357321b8bddd6d3a290b90680ebc987803db4288a270e762f49fd593`. The operator opened its 0600 SQLite file in a 0700 directory. A different unprivileged UID ran the same binary successfully against an in-memory database and received an open-database error against the operator file. Under that UID the real HTTP service returned 403 for an unsigned webhook, 404 for calendar access on the public listener, 401 for an unauthenticated private read, and 200 for an authenticated read.

Reproduce the Unix identity check with an installed binary and an existing non-root service account. The operator needs permission to run that binary as the other user. The scratch parent must be traversable by both identities.

```sh
TMPDIR=/tmp sh scripts/check-unix-isolation.sh /usr/local/bin/operations-assistant operations-voice
```

This observation covers Unix discretionary access control and the earlier listener behavior. The Linux unit, isolated-store guard and calendar export were added after that build. Verify those on the intended Linux deployment before relying on them.
