mod documents;
mod evaluations;
mod invoices;
mod research;
mod store;
mod voice;
mod voice_limits;

use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use reqwest::blocking::Client;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Parser)]
#[command(
    version,
    about = "Document retrieval, invoice review, research, phone scheduling and model evaluation"
)]
struct Args {
    /// SQLite database path. Defaults to operations.sqlite in the current directory.
    #[arg(long, env = "OPERATIONS_DB")]
    db: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Index a text file or PDF. Reindexing replaces the previous version atomically.
    Index {
        files: Vec<PathBuf>,
    },
    Ask {
        question: String,
    },
    Invoice {
        file: PathBuf,
    },
    /// Print queued invoices and source evidence.
    Review,
    /// Record a human decision with a corrected JSON record when approving.
    Decide {
        id: i64,
        #[arg(value_parser=["approve","reject"])]
        decision: String,
        #[arg(long)]
        corrected: Option<PathBuf>,
    },
    Research {
        question: String,
    },
    /// Evaluate a JSONL dataset. A baseline comparison returns nonzero on regression.
    Eval {
        dataset: PathBuf,
        prompt: PathBuf,
        output: PathBuf,
        #[arg(long)]
        baseline: Option<PathBuf>,
    },
    /// Open an appointment on the calendar using a timestamp with a UTC offset.
    Slot {
        start: String,
    },
    /// Run the calendar API and signed Twilio webhook.
    Serve {
        /// Require a dedicated calendar database; refuse a combined operator store.
        #[arg(long)]
        isolated_store: bool,
    },
    /// Copy booking and quota state to a new dedicated calendar database.
    ExportCalendar {
        destination: PathBuf,
    },
}

fn setting(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.into())
}
/// Allow a private local daemon or an explicitly configured TLS endpoint.
fn model_endpoint() -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(&setting("OLLAMA_URL", "http://localhost:11434"))
        .context("invalid OLLAMA_URL")?;
    let host = url.host_str().context("OLLAMA_URL needs a host")?;
    let local = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "OLLAMA_URL must omit credentials, query and fragment"
    );
    ensure!(
        url.scheme() == "https" || (local && url.scheme() == "http"),
        "remote Ollama endpoints require HTTPS"
    );
    Ok(url)
}

struct Models {
    client: Client,
    inference: Client,
    chat: String,
    embed: String,
}
impl Models {
    fn new() -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .timeout(Duration::from_secs(180))
                .user_agent("operations-assistant/0.1")
                .build()?,
            inference: Client::builder()
                .timeout(Duration::from_secs(180))
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            chat: setting("CHAT_MODEL", "qwen2.5:7b"),
            embed: setting("EMBED_MODEL", "nomic-embed-text"),
        })
    }
    fn request(&self, route: &str, body: Value) -> Result<Value> {
        let response = self
            .inference
            .post(format!(
                "{}/api/{route}",
                model_endpoint()?.as_str().trim_end_matches('/')
            ))
            .json(&body)
            .send()
            .context("connect to Ollama")?;
        ensure!(
            response.status().is_success(),
            "Ollama returned {}",
            response.status()
        );
        Ok(response.json()?)
    }
    fn generate(
        &self,
        model: &str,
        instruction: &str,
        input: &Value,
        structured: bool,
    ) -> Result<String> {
        let mut body = json!({"model":model,"stream":false,"system":instruction,"prompt":input.to_string(),"options":{"temperature":0}});
        if structured {
            body["format"] = json!("json")
        }
        let reply = self.request("generate", body)?;
        Ok(reply["response"]
            .as_str()
            .context("missing model response")?
            .to_owned())
    }
    fn structured(&self, prompt: &str, input: Value) -> Result<Value> {
        Ok(serde_json::from_str(
            &self.generate(&self.chat, prompt, &input, true)?,
        )?)
    }
    fn vector(&self, input: &str) -> Result<Vec<f64>> {
        let reply = self.request(
            "embed",
            json!({"model":self.embed,"input":input,"truncate":false}),
        )?;
        let v: Vec<f64> = serde_json::from_value(reply["embeddings"][0].clone())?;
        ensure!(
            !v.is_empty() && v.iter().all(|x| x.is_finite()),
            "invalid embedding"
        );
        Ok(v)
    }
}

fn command_output(cmd: &mut Command) -> Result<String> {
    let result = cmd
        .output()
        .with_context(|| format!("run {:?}", cmd.get_program()))?;
    ensure!(
        result.status.success(),
        "{}: {}",
        cmd.get_program().to_string_lossy(),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}
fn pages(path: &Path) -> Result<Vec<String>> {
    let file = path.canonicalize()?;
    let ext = file
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "pdf" => {
            let raw = command_output(Command::new("pdftotext").arg("-layout").arg(&file).arg("-"))?;
            let tmp = tempfile::tempdir()?;
            let mut result = Vec::new();
            for (index, page) in raw
                .strip_suffix('\x0c')
                .unwrap_or(&raw)
                .split('\x0c')
                .enumerate()
            {
                if !page.trim().is_empty() {
                    result.push(page.into());
                    continue;
                }
                let n = (index + 1).to_string();
                let prefix = tmp.path().join("page");
                command_output(
                    Command::new("pdftoppm")
                        .args(["-f", &n, "-l", &n, "-singlefile", "-r", "240", "-png"])
                        .arg(&file)
                        .arg(&prefix),
                )?;
                result.push(ocr(&prefix.with_extension("png"))?);
            }
            Ok(result)
        }
        "png" | "jpg" | "jpeg" | "tiff" | "tif" => Ok(vec![ocr(&file)?]),
        "txt" | "md" => Ok(vec![std::fs::read_to_string(file)?]),
        _ => anyhow::bail!("expected PDF, text, Markdown, PNG, JPEG or TIFF"),
    }
}
fn ocr(file: &Path) -> Result<String> {
    command_output(Command::new("tesseract").arg(file).arg("stdout"))
}
fn print(value: Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
fn main() -> Result<()> {
    // SQLite creates the database and journal itself. Set the process mask
    // before opening files or starting any threads so both inherit mode 0600.
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
    let a = Args::parse();
    let database =
        a.db.or_else(|| env::var_os("WORKSHOP_DB").map(PathBuf::from))
            .unwrap_or_else(|| {
                let current = PathBuf::from("operations.sqlite");
                let previous = PathBuf::from("workshop.sqlite");
                if !current.exists() && previous.exists() {
                    previous
                } else {
                    current
                }
            });
    match &a.action {
        Action::Serve { isolated_store } => return voice::serve(database, *isolated_store),
        Action::ExportCalendar { destination } => {
            return store::export_calendar(&database, destination)
        }
        Action::Slot { start } => {
            return voice::add(&store::open(&database, store::Access::Calendar)?, start)
        }
        _ => {}
    }
    let mut c = store::open(&database, store::Access::Operator)?;
    let m = Models::new()?;
    match a.action {
        Action::Index { files } => documents::index(&mut c, &m, &files),
        Action::Ask { question } => print(documents::ask(&c, &m, &question)?),
        Action::Invoice { file } => print(invoices::ingest(&c, &m, &file)?),
        Action::Review => print(invoices::review(&c)?),
        Action::Decide {
            id,
            decision,
            corrected,
        } => invoices::decide(&c, id, &decision, corrected.as_deref()),
        Action::Research { question } => print(research::report(&m, &question)?),
        Action::Eval {
            dataset,
            prompt,
            output,
            baseline,
        } => evaluations::run(&m, &dataset, &prompt, &output, baseline.as_deref()),
        Action::Slot { .. } | Action::Serve { .. } | Action::ExportCalendar { .. } => {
            unreachable!()
        }
    }
}
