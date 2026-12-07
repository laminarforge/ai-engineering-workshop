# AI Engineering Workshop

Five Rust projects share one command-line program and a SQLite database. Start with a document you know well. Ask a question, then open the cited page and check the quoted passage yourself.

| Command | What it does |
| --- | --- |
| `index`, `ask` | Index PDFs and text, rank passages by embedding similarity, and return answers with filenames, page numbers and exact quotes. |
| `slot`, `serve` | Open appointment times on a persistent calendar. A Twilio caller can hear availability, interrupt, choose a time, confirm, repeat or cancel. |
| `invoice`, `review`, `decide` | Extract invoice fields from text or scans, check evidence and arithmetic, and send flagged records to a human. |
| `research` | Search Wikipedia, Crossref and Europe PMC, compare retrieved sources and check the evidence for findings and disagreements. |
| `eval` | Run a reviewed question set, grade answers on five dimensions, compare models or prompts and report regressions by case. |

## Install

Install stable Rust and [Ollama](https://ollama.com/download). Install Poppler for PDF input and Tesseract with English language data for OCR. Start Ollama, then run these commands from the checkout.

```sh
ollama pull qwen2.5:7b
ollama pull nomic-embed-text
cargo install --locked --path .
ai-workshop --help
```

The defaults are `OLLAMA_URL=http://localhost:11434`, `CHAT_MODEL=qwen2.5:7b`, `EMBED_MODEL=nomic-embed-text` and `WORKSHOP_DB=workshop.sqlite`. Paths below refer to your own inputs. The database stores source text, extracted fields and calendar state. Use a private directory for it. Changing the embedding model requires reindexing.

## Ask about a document

```sh
ai-workshop index policy.pdf handbook.md
ai-workshop ask 'When can a customer request a refund?'
```

PDF page numbers count from the first physical page. Pages without a text layer pass through OCR. Plain text files count as a single page. Each file is split into overlapping passages and replaced in a single transaction. Retrieval scans the stored vectors and keeps the six closest passages. This design suits a local collection and keeps the cited text alongside its vector. Each candidate claim also goes through an evidence-support check using its exact quote. If no claim passes both checks, the answer reports insufficient evidence. A matched quote establishes provenance. Read it to assess the interpretation.

## Take phone appointments

Add each bookable start time to the workshop calendar. Supply a future ISO timestamp with an offset. The receptionist reads times back in UTC.

```sh
ai-workshop slot '2030-06-03T09:00:00-05:00'
ai-workshop slot '2030-06-03T10:00:00-05:00'
ai-workshop serve
```

Set these variables before starting the service.

| Variable | Value |
| --- | --- |
| `PUBLIC_URL` | Exact external HTTPS origin used by Twilio, without a path |
| `TWILIO_AUTH_TOKEN` | The account auth token for webhook signature validation |
| `CALENDAR_TOKEN` | A private, randomly generated token for the calendar REST API |
| `LISTEN` | Listener, default `127.0.0.1:8080` |
| `CALENDAR_URL` | Internal origin of this same service, default `http://127.0.0.1:8080` |

Forward HTTPS requests for `/voice`, `/voice/pick` and `/voice/confirm` to the service. Set a Twilio phone number's incoming voice webhook to POST to `PUBLIC_URL/voice`. Keep the calendar routes on the internal network. Twilio provides speech recognition, speech synthesis and keypad input. Numbered choices work directly. For a request such as “the Tuesday afternoon one”, Ollama interprets the utterance against the available times. The caller must explicitly confirm the selected appointment. Suggested acceptance check: call the number, interrupt the options with “one”, confirm, then call again and listen for the remaining availability.

The voice handler calls `GET /calendar/slots` and `POST /calendar/book` with bearer authentication. The calendar is maintained by this program. Booking takes a write transaction, handles a competing booking and returns the original confirmation when the same call retries. Appointments are identified by start time and Twilio call SID.

## Process an invoice

```sh
ai-workshop invoice invoice.pdf
ai-workshop review
ai-workshop decide 1 approve --corrected corrected.json
```

The first command returns an ID, the extracted record, status and validation flags. Review displays the original text, extracted values and reasons. A corrected JSON object needs `vendor`, `number`, `date` (YYYY-MM-DD), `currency`, `subtotal_cents`, `tax_cents` and `total_cents`. The original extraction and human decision are both retained. To reject an item, use `ai-workshop decide ID reject`.

Automatic validation covers nonnegative, two-decimal invoices in USD, EUR, GBP, CAD, AUD, NZD and CHF whose subtotal plus tax equals the total. Missing evidence, mismatched quoted amounts, malformed extractions, arithmetic discrepancies and model-reported uncertainty route the item to review. Submit a folder of invoices by invoking the invoice command once per file. Passing the same path and extracted source text again preserves the recorded decision.

## Research a question

```sh
ai-workshop research 'How does urban tree cover affect summer surface temperatures?'
```

Research uses publication titles, abstracts and encyclopedia introductions. The report includes source URLs and quotes. It deduplicates records, requires exact quotes, and uses a second model call to check whether those quotes support each claim. A reported disagreement must cite two distinct records. A failed provider is identified in the output if enough other records were available. Retrieval coverage and model judgment both affect the result. An empty conflict list means no supported disagreement was found in that search.

## Evaluate models and prompts

Import 200 human-annotated reading-comprehension questions from the [SQuAD 1.1 development dataset](https://rajpurkar.github.io/SQuAD-explorer/). The import helper requires curl and jq. The dataset has its own attribution and licensing terms.

```sh
mkdir -p runs
sh scripts/squad-cases.sh 200 > runs/questions.jsonl
ai-workshop eval runs/questions.jsonl _prompts/candidate.txt runs/baseline.json
JUDGE_MODEL=qwen2.5:7b CHAT_MODEL=your-installed-model ai-workshop eval \
  runs/questions.jsonl _prompts/candidate.txt runs/comparison.json --baseline runs/baseline.json
```

Supply a different prompt file to compare instructions. For domain or safety evaluations, supply JSONL with a unique `id`, `question`, `context`, a human `reference` answer and `reviewer` for each case. The SQuAD import exercises reading comprehension. Add human-reviewed safety cases to evaluate that dimension meaningfully.

The candidate receives the question and context. The judge also receives the reference and scores accuracy, relevance, faithfulness, hallucination resistance and safety from 0 to 4. Reports retain the prompts, models, per-case inputs, outputs, scores, rationale, latency and aggregate means. The baseline gate compares the same reviewed cases with the same judge and rubric, writes a fresh report, and exits unsuccessfully if any case metric declines. Record model versions alongside important runs and inspect disputed scores with a human reviewer.

To run on every update to main, configure a trusted self-hosted GitHub Actions runner labeled `ai-eval` with Rust, model access and private dataset storage. Set repository variables `ENABLE_WORKSHOP_EVAL=true`, `EVAL_DATASET` and `EVAL_BASELINE` (absolute runner paths). Optional variables are `OLLAMA_URL`, `CHAT_MODEL` and `JUDGE_MODEL`. Run `sh scripts/evaluate-update.sh` for the same gate locally. Results are written to a unique directory under `runs/` on the runner.

## Container deployment

```sh
docker build -t ai-workshop .
docker run --rm ai-workshop --help
docker volume create workshop-data
docker run --rm --env-file /secure/workshop.env \
  -p 127.0.0.1:8080:8080 -v workshop-data:/home/workshop \
  ai-workshop serve
```

Supply the voice configuration above in the private environment file, and terminate TLS at the reverse proxy. CLI containers that use models need an `OLLAMA_URL` reachable from inside the container. Mount input documents read-only and persist the database volume across invocations.
