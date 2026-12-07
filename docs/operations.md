# Operations guide

## Install

A current stable Rust toolchain is enough to inspect the CLI and open an empty review queue. From the repository root:

```sh
cargo run --locked -- --help
cargo run --locked -- --db :memory: review
```

The second command prints `[]` and exits. To exercise the HTTP boundary, run `sh scripts/check-listeners.sh target/debug/operations-assistant` from the checkout. It starts the actual service on two temporary loopback ports, checks which requests each accepts and removes its disposable calendar. It requires curl, jq and openssl. For model-backed commands, install and start [Ollama](https://ollama.com/download). PDF input uses Poppler, and scanned pages use Tesseract with English language data.

```sh
ollama pull qwen2.5:7b
ollama pull nomic-embed-text
cargo install --locked --path .
operations-assistant --help
```

The defaults are `OLLAMA_URL=http://localhost:11434`, `CHAT_MODEL=qwen2.5:7b`, `EMBED_MODEL=nomic-embed-text` and `OPERATIONS_DB=operations.sqlite`. Paths below refer to your own inputs. The database stores source text, extracted fields and calendar state. Use a private directory for it. Changing the embedding model requires reindexing.

## Ask about a document

```sh
operations-assistant index policy.pdf handbook.md
operations-assistant ask 'When can a customer request a refund?'
```

PDF page numbers count from the first physical page. Pages without a text layer pass through OCR. Plain text files count as a single page. Each file is split into overlapping passages and replaced in a single transaction. Retrieval scans the stored vectors and keeps the six closest passages. This design suits a local collection and keeps the cited text alongside its vector. Each candidate claim also goes through an evidence-support check using its exact quote. If no claim passes both checks, the answer reports insufficient evidence. A matched quote establishes provenance. Read it to assess the interpretation.

For a public voice deployment on Linux, use the [dedicated service identity and migration procedure](voice-isolation.md). The following commands also support a local combined store.

## Take phone appointments

Add each bookable start time to the calendar. Supply a future ISO timestamp with an offset. The receptionist reads times back in UTC.

```sh
operations-assistant slot '2030-06-03T09:00:00-05:00'
operations-assistant slot '2030-06-03T10:00:00-05:00'
operations-assistant serve
```

Set these variables before starting the service.

| Variable | Value |
| --- | --- |
| `TWILIO_EXPECTED_ACCOUNT_SID` | Optional signed account binding. Set this to the account that owns the incoming number. |
| `TWILIO_EXPECTED_TO` | Optional destination binding for a single Twilio number in E.164 format. |
| `PUBLIC_URL` | Exact external HTTPS origin used by Twilio, without a path |
| `TWILIO_AUTH_TOKEN` | The account auth token for webhook signature validation |
| `CALENDAR_TOKEN` | Random calendar API token, at least 32 bytes |
| `LISTEN` | Listener, default `127.0.0.1:8080` |
| `CALENDAR_LISTEN` | Separate loopback socket, default `127.0.0.1:8081` |

The service also accepts `TWILIO_AUTH_TOKEN_FILE` and `CALENDAR_TOKEN_FILE` for mounted secrets. Set exactly one source per credential. If upgrading, remove `CALENDAR_URL` and point internal calendar clients at the new socket.

Forward HTTPS requests for `/voice`, `/voice/pick` and `/voice/confirm` to the service. Set a Twilio phone number's incoming voice webhook to POST to `PUBLIC_URL/voice`. The public listener speaks HTTP/1.1 to the reverse proxy and closes the connection after each response. Set the proxy upstream protocol accordingly. The public listener only registers voice routes. Twilio provides speech recognition, speech synthesis and keypad input. Numbered choices work directly. Set a positive inference budget to let Ollama interpret a request such as “the Tuesday afternoon one” against the available times. The caller must explicitly confirm the selected appointment. Suggested acceptance check: call the number, interrupt the options with “one”, confirm, then call again and listen for the remaining availability.

The voice handler calls `GET /calendar/slots` and `POST /calendar/book` with bearer authentication. The calendar is maintained by this program. Booking takes a write transaction, handles a competing booking and returns the original confirmation when the same call retries. Appointments are identified by start time and Twilio call SID.

### Voice usage limits

| Setting | Default | Effect |
| --- | ---: | --- |
| `VOICE_MODEL_REQUESTS_PER_DAY` | 0 | Maximum voice-model requests per rolling 24 hours across processes sharing the database. Zero keeps spoken numbers and keypad choices available without sending caller text to a model. |
| `VOICE_CALLS_PER_DAY` | 50 | Maximum new calls per rolling 24 hours. Zero closes application admission. Restart the service after changing either setting. |

A signed caller number gets five admissions per rolling 24 hours. Each call gets eight callbacks including the initial request. Callbacks expire five minutes after admission. The application stores a keyed digest of the caller number for quota accounting. Caller ID can change or be spoofed, so the global cap applies independently.

The service reserves each model request in SQLite before sending it. Failures and timeouts consume a reservation. Each call gets at most two reservations, only one model request can be in flight per process, and each request has a 256-byte speech limit, a 1,024-token context and a 16-token generation limit. These budgets govern telephone traffic. CLI jobs use the operator's separate model configuration.

To close inbound calling at the provider, remove the number's Voice Request URL and review any fallback routing. An initial TwiML `Reject` can prevent an incoming call from being answered. Calls already answered and speech services can still incur charges. Configure usage alerts and monitor the provider ledger. [Twilio inbound-call controls](https://www.twilio.com/docs/voice/troubleshooting)

## Process an invoice

```sh
operations-assistant invoice invoice.pdf
operations-assistant review
operations-assistant decide 1 approve --corrected corrected.json
```

The first command returns an ID, the extracted record, status and validation flags. Review displays the original text, extracted values and reasons. A corrected JSON object needs `vendor`, `number`, `date` (YYYY-MM-DD), `currency`, `subtotal_cents`, `tax_cents` and `total_cents`. The original extraction and human decision are both retained. To reject an item, use `operations-assistant decide ID reject`.

Automatic validation covers nonnegative, two-decimal invoices in USD, EUR, GBP, CAD, AUD, NZD and CHF whose subtotal plus tax equals the total. Missing evidence, mismatched quoted amounts, malformed extractions, arithmetic discrepancies and model-reported uncertainty route the item to review. Submit a folder of invoices by invoking the invoice command once per file. Passing the same path and extracted source text again preserves the recorded decision.

## Research a question

```sh
operations-assistant research 'How does urban tree cover affect summer surface temperatures?'
```

Research uses publication titles, abstracts and encyclopedia introductions. The report includes source URLs and quotes. It deduplicates records, requires exact quotes, and uses a second model call to check whether those quotes support each claim. A reported disagreement must cite two distinct records. A failed provider is identified in the output if enough other records were available. Retrieval coverage and model judgment both affect the result. An empty conflict list means no supported disagreement was found in that search.

## Evaluate models and prompts

Import 200 human-annotated reading-comprehension questions from the [SQuAD 1.1 development dataset](https://rajpurkar.github.io/SQuAD-explorer/). The import helper requires curl, shasum and jq. It checks the dataset digest before conversion. The dataset has its own attribution and licensing terms.

```sh
mkdir -p runs
sh scripts/squad-cases.sh 200 > runs/questions.jsonl
operations-assistant eval runs/questions.jsonl _prompts/candidate.txt runs/baseline.json
JUDGE_MODEL=qwen2.5:7b CHAT_MODEL=your-installed-model operations-assistant eval \
  runs/questions.jsonl _prompts/candidate.txt runs/comparison.json --baseline runs/baseline.json
```

Supply a different prompt file to compare instructions. For domain or safety evaluations, supply JSONL with a unique `id`, `question`, `context`, a human `reference` answer and `reviewer` for each case. The SQuAD import exercises reading comprehension. Add human-reviewed safety cases to evaluate that dimension meaningfully.

The candidate receives the question and context. The judge also receives the reference and scores accuracy, relevance, faithfulness, hallucination resistance and safety from 0 to 4. Reports retain the prompts, models, per-case inputs, outputs, scores, rationale, latency and aggregate means. The baseline gate compares the same reviewed cases with the same judge and rubric, writes a fresh report, and exits unsuccessfully if any case metric declines. Record model versions alongside important runs and inspect disputed scores with a human reviewer.

For private datasets, run `sh scripts/evaluate-update.sh` locally with `EVAL_DATASET` and `EVAL_BASELINE` pointing to the reviewed files. Results stay under `runs/`.

For public examples, the optional [evaluation workflow](../.github/workflows/evaluate.yml) runs on a fresh GitHub-hosted runner with its own Ollama instance. Commit a publishable dataset and approved baseline, then set repository variables `EVAL_DATASET` and `EVAL_BASELINE` to their tracked paths and `ENABLE_OPERATIONS_EVAL=true`. Set `JUDGE_MODEL` to the judge used for the baseline. Candidate and judge default to `qwen2.5:1.5b`. Each enabled push to main evaluates the cases and publishes the report for seven days. The report includes the full questions, contexts, references and answers.

## Container deployment

```sh
docker build -t operations-assistant .
docker run --rm operations-assistant --help
docker volume create operations-data
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges --tmpfs /tmp --env-file /secure/operations.env \
  -p 127.0.0.1:8080:8080 -v operations-data:/home/operations \
  operations-assistant serve
```

Supply the voice configuration above in the private environment file, and terminate TLS at the reverse proxy. Model requests accept HTTP on loopback and require HTTPS for a remote host, including a separate container addressed by service name. The inference client bypasses environment proxies and does not follow redirects. Use a trusted TLS endpoint for remote inference. To prevent a signed-in daemon from forwarding inference to the cloud, set `OLLAMA_NO_CLOUD=1` on the **Ollama service** and verify its startup log reports cloud disabled. The GitHub evaluation workflow sets this directly on its service container. [Ollama local-only configuration](https://docs.ollama.com/faq#how-do-i-disable-ollamas-cloud-features) Mount input documents read-only and persist the database volume across invocations.

## Upgrading an existing installation

Install the renamed `operations-assistant` binary and update command invocations. `--db` and `OPERATIONS_DB` take precedence over the earlier `WORKSHOP_DB` setting. With no explicit path, the CLI reuses an existing `workshop.sqlite` in the current directory when `operations.sqlite` is absent. To reuse a Docker data volume, mount the existing volume at `/home/operations`. To keep automated evaluations enabled, set `ENABLE_OPERATIONS_EVAL=true`.
