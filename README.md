# Operations Assistant

Operations Assistant helps an operator answer questions from internal documents, process incoming invoices, compare published sources, and book appointments by phone. It runs as a Rust command-line application with a long-running voice service. The local CLI can use a combined SQLite database. The Linux service profile puts operator records and phone bookings under separate OS accounts and in separate files.

## What the system returns

| Request | Result |
| --- | --- |
| Ask a question about indexed documents | An answer with the source file, page and quoted passage for each supported claim. If the evidence falls short, the response says so. |
| Process an invoice | A structured record with extracted values and validation flags. Questionable records enter a human review queue that retains the original extraction and the final decision. |
| Research a question | A report with source links, supporting quotations and any disagreements supported by two distinct sources. |
| Call to book an appointment | A spoken list of available times followed by an explicit confirmation. The calendar reserves the selected slot and acknowledges retries from the same call. |
| Evaluate a model or prompt change | A per-case report with answers, judge scores and latency. Comparing it with an approved baseline identifies regressions and returns a failing exit status. |

## Architecture

```mermaid
flowchart LR
    Operator --> CLI["Rust CLI"]
    CLI -->|documents and invoices| DB[(Operator store)]
    Admin[Calendar administrator] -->|appointment slots| Schedule[(Calendar store)]
    CLI -->|inference and embeddings| Model[Ollama]
    CLI -->|research queries| Sources[Public search providers]
    CLI -->|evaluation results| Report[JSON report]
    Caller --> Twilio -->|signed webhook| Voice[Voice listener]
    Voice -->|optional spoken-choice inference| Model
    Voice -->|confirmed booking| Calendar[Loopback calendar API]
    Calendar -->|write transaction| Schedule
    Voice -->|call state and usage| Schedule
```

The CLI opens the database directly. The voice service exposes a webhook listener for Twilio and a separate loopback listener for the bearer-authenticated calendar API. The voice model can interpret a spoken choice when the operator enables an inference budget. Booking still requires the caller to confirm the specific time, and the calendar checks availability inside the write transaction.

A lost response is a useful example of why the transaction matters. If the caller confirms again after the first request committed, the calendar looks up the call ID and returns the original reservation. A different caller requesting the occupied slot receives HTTP 409. The [booking handler](src/voice.rs) and [calendar schema](src/calendar.sql) implement that behavior. The [security model](SECURITY.md) records the observed results and deployment boundaries.

## Isolating the public service

A signed webhook establishes who sent a request. It cannot protect stored invoices if the process handling that request runs as their owner. The [Linux service profile](docs/voice-isolation.md) gives the webhook its own OS account, a calendar-only database and two service credentials. The same document shows the result of running the compiled application as two Unix identities and the access a compromised voice process would still retain.

## Run locally

From the repository root, a stable Rust toolchain is sufficient to open the CLI and inspect an empty invoice queue.

```sh
cargo run --locked -- --help
cargo run --locked -- --db :memory: review
```

The second command returns `[]`. The [operations guide](docs/operations.md) covers model setup, document indexing, invoice review, telephony, public-source research, evaluation and container deployment.
