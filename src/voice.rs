use super::*;
use crate::voice_limits::Limits;
use axum::extract::Request;
use axum::middleware::{self, Next};
use axum::{
    extract::{Form, OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use subtle::ConstantTimeEq;

fn timestamp(d: Timestamp) -> String {
    d.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}
pub fn add(c: &Connection, s: &str) -> Result<()> {
    let d = s.parse::<Timestamp>()?;
    ensure!(d > Timestamp::now(), "provide a future appointment");
    c.execute("INSERT INTO slots(start) VALUES(?)", [timestamp(d)])?;
    Ok(())
}
#[derive(Clone)]
struct App {
    db: PathBuf,
    access: store::Access,
    public: String,
    account_sid: Option<String>,
    destination: Option<String>,
    secret: String,
    calendar: String,
    token: String,
    http: reqwest::Client,
    limits: Arc<Limits>,
    model_url: Option<reqwest::Url>,
}
#[derive(Serialize, Deserialize)]
struct Booking {
    sid: String,
    start: String,
}
async fn slots(State(a): State<App>, h: HeaderMap) -> Result<Json<Vec<String>>, StatusCode> {
    authorize(&h, &a)?;
    let c = store::open(&a.db, a.access).map_err(internal)?;
    let mut stmt = c
        .prepare(
            "SELECT start FROM slots WHERE booked_call IS NULL AND start>? ORDER BY start LIMIT 3",
        )
        .map_err(internal)?;
    let rows = stmt
        .query_map([timestamp(Timestamp::now())], |r| r.get(0))
        .map_err(internal)?;
    Ok(Json(
        rows.collect::<rusqlite::Result<_>>().map_err(internal)?,
    ))
}
fn internal(e: impl std::fmt::Display) -> StatusCode {
    eprintln!("calendar error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}
fn authorize(h: &HeaderMap, a: &App) -> Result<(), StatusCode> {
    let token = h
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if token.is_some_and(|v| bool::from(v.as_bytes().ct_eq(a.token.as_bytes()))) {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}
async fn book(
    State(a): State<App>,
    h: HeaderMap,
    Json(b): Json<Booking>,
) -> Result<Json<String>, StatusCode> {
    authorize(&h, &a)?;
    let mut c = store::open(&a.db, a.access).map_err(internal)?;
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT start FROM slots WHERE booked_call=?",
            [&b.sid],
            |r| r.get(0),
        )
        .optional()
        .map_err(internal)?;
    if let Some(start) = existing {
        return Ok(Json(start));
    }
    if tx
        .execute(
            "UPDATE slots SET booked_call=? WHERE start=? AND start>? AND booked_call IS NULL",
            params![b.sid, b.start, timestamp(Timestamp::now())],
        )
        .map_err(internal)?
        != 1
    {
        return Err(StatusCode::CONFLICT);
    }
    tx.commit().map_err(internal)?;
    Ok(Json(b.start))
}
fn say(start: &str) -> Result<String> {
    Ok(start
        .parse::<Timestamp>()?
        .strftime("%A %B %-d at %H:%M UTC")
        .to_string())
}
fn xml(text: &str, action: Option<&str>) -> Response {
    let safe = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = match action {
        Some(path) => format!(
            r#"<Gather input="speech dtmf" numDigits="1" action="{path}" method="POST" timeout="6" speechTimeout="auto" actionOnEmptyResult="true"><Say>{safe}</Say></Gather>"#
        ),
        None => format!("<Say>{safe}</Say><Hangup/>"),
    };
    (
        [(axum::http::header::CONTENT_TYPE, "application/xml")],
        format!("<Response>{body}</Response>"),
    )
        .into_response()
}
fn signed(a: &App, path: &str, h: &HeaderMap, fields: &BTreeMap<String, String>) -> bool {
    let Some(sig) = h
        .get("X-Twilio-Signature")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| STANDARD.decode(s).ok())
    else {
        return false;
    };
    let mut mac =
        Hmac::<Sha1>::new_from_slice(a.secret.as_bytes()).expect("HMAC accepts every key length");
    mac.update(a.public.as_bytes());
    mac.update(path.as_bytes());
    for (k, v) in fields {
        mac.update(k.as_bytes());
        mac.update(v.as_bytes())
    }
    mac.verify_slice(&sig).is_ok()
}
async fn shed_load(State(limits): State<Arc<Limits>>, req: Request, next: Next) -> Response {
    let initial = req.uri().path() == "/voice";
    if !limits.accept_request() {
        if initial {
            return end_call(true);
        }
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let Ok(_permit) = limits.in_flight.try_acquire() else {
        if initial {
            return end_call(true);
        }
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match tokio::time::timeout(Duration::from_secs(10), next.run(req)).await {
        Ok(response) => response,
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

fn end_call(initial: bool) -> Response {
    let body = if initial {
        r#"<Response><Reject reason="busy"/></Response>"#
    } else {
        "<Response><Hangup/></Response>"
    };
    (
        [(axum::http::header::CONTENT_TYPE, "application/xml")],
        body,
    )
        .into_response()
}

async fn webhook(
    State(a): State<App>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    let mut f = BTreeMap::new();
    for (key, value) in fields {
        if f.insert(key, value).is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    if h.get_all("X-Twilio-Signature").iter().count() != 1 || !signed(&a, &uri.to_string(), &h, &f)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if a.account_sid
        .as_ref()
        .is_some_and(|id| f.get("AccountSid") != Some(id))
        || a.destination
            .as_ref()
            .is_some_and(|to| f.get("To") != Some(to))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(sid) = f.get("CallSid") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let initial = uri.path() == "/voice";
    let mut mac = Hmac::<Sha1>::new_from_slice(a.secret.as_bytes()).expect("valid HMAC key");
    mac.update(b"caller-quota:");
    mac.update(f.get("From").map(String::as_bytes).unwrap_or(b"unknown"));
    let caller_key = mac.finalize().into_bytes();
    match store::open(&a.db, a.access)
        .and_then(|mut c| a.limits.admit(&mut c, sid, &caller_key, initial))
    {
        Ok(true) => {}
        Ok(false) => return end_call(initial),
        Err(e) => {
            eprintln!("voice admission failed: {e}");
            return end_call(initial);
        }
    }
    let input = f
        .get("Digits")
        .filter(|v| !v.is_empty())
        .or(f.get("SpeechResult"))
        .map(|s| s.trim().trim_end_matches(['.', '!', '?']).to_lowercase())
        .unwrap_or_default();
    match conversation(&a, uri.path(), uri.query(), sid, &input).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("voice request failed: {e}");
            xml("I could not check the calendar. Please call again.", None)
        }
    }
}
async fn interpret_choice(a: &App, sid: &str, offers: &[String], utterance: &str) -> Option<usize> {
    if a.limits.models == 0 || utterance.is_empty() || utterance.len() > 256 {
        return None;
    }
    let _permit = a.limits.model_slot.try_acquire().ok()?;
    if !store::open(&a.db, a.access)
        .and_then(|mut c| a.limits.reserve_model(&mut c, sid))
        .unwrap_or(false)
    {
        return None;
    }
    let endpoint = format!(
        "{}/api/generate",
        a.model_url.as_ref()?.as_str().trim_end_matches('/')
    );
    let payload = json!({"model":setting("CHAT_MODEL","qwen2.5:7b"),"system":include_str!("../_prompts/slot.txt"),"prompt":json!({"offers":offers,"utterance":utterance}).to_string(),"stream":false,"format":"json","options":{"temperature":0,"num_ctx":1024,"num_predict":16}});
    let response: Value = a
        .http
        .post(endpoint)
        .json(&payload)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let choice: Value = serde_json::from_str(response["response"].as_str()?).ok()?;
    usize::try_from(choice["option"].as_u64()?)
        .ok()?
        .checked_sub(1)
}
async fn conversation(
    a: &App,
    path: &str,
    query: Option<&str>,
    sid: &str,
    input: &str,
) -> Result<Response> {
    let c = store::open(&a.db, a.access)?;
    let booked: Option<String> = c
        .query_row("SELECT start FROM slots WHERE booked_call=?", [sid], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(s) = booked {
        return Ok(xml(
            &format!("Your appointment is confirmed for {}.", say(&s)?),
            None,
        ));
    }
    if matches!(input, "cancel" | "stop" | "goodbye") {
        c.execute("DELETE FROM calls WHERE sid=?", [sid])?;
        return Ok(xml("Goodbye.", None));
    }
    if input.is_empty() && path != "/voice" {
        return Ok(xml(
            "I did not hear a response. Please call again when you are ready.",
            None,
        ));
    }
    if path == "/voice"
        || input == "repeat"
        || input == "start over"
        || (path == "/voice/confirm" && input == "no")
    {
        let offers: Vec<String> = a
            .http
            .get(format!("{}/calendar/slots", a.calendar))
            .bearer_auth(&a.token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if offers.is_empty() {
            return Ok(xml("There are no open appointments.", None));
        }
        c.execute("INSERT INTO calls VALUES(?,?,NULL) ON CONFLICT(sid) DO UPDATE SET offers=excluded.offers,pending=NULL",params![sid,json!(offers).to_string()])?;
        let mut prompt = String::from("Available appointments. ");
        for (i, s) in offers.iter().enumerate() {
            prompt.push_str(&format!("Option {}, {}. ", i + 1, say(s)?))
        }
        prompt.push_str("Say or press an option number, or say cancel.");
        return Ok(xml(&prompt, Some("/voice/pick")));
    }
    let (raw, pending): (String, Option<String>) =
        c.query_row("SELECT offers,pending FROM calls WHERE sid=?", [sid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    if path == "/voice/pick" {
        let offers: Vec<String> = serde_json::from_str(&raw)?;
        let i = match input {
            "one" | "first" | "option one" | "1" => 0,
            "two" | "second" | "option two" | "2" => 1,
            "three" | "third" | "option three" | "3" => 2,
            _ => interpret_choice(a, sid, &offers, input)
                .await
                .unwrap_or(usize::MAX),
        };
        let Some(s) = offers.get(i) else {
            return Ok(xml(
                "Say one of the offered numbers, repeat, or cancel.",
                Some("/voice/pick"),
            ));
        };
        c.execute("UPDATE calls SET pending=? WHERE sid=?", params![s, sid])?;
        let action = format!(
            "/voice/confirm?slot={}",
            s.parse::<Timestamp>()?.as_second()
        );
        return Ok(xml(
            &format!(
                "Book {}? Say yes or press one to confirm. Say cancel to end.",
                say(s)?
            ),
            Some(&action),
        ));
    }
    let start = pending.context("no slot selected")?;
    let expected = format!("slot={}", start.parse::<Timestamp>()?.as_second());
    if query != Some(expected.as_str()) {
        return Ok(xml(
            "That selection has changed. Say repeat to hear current availability.",
            Some("/voice/pick"),
        ));
    }
    let action = format!("/voice/confirm?{expected}");
    if !matches!(input, "yes" | "yes please" | "confirm" | "1") {
        return Ok(xml(
            "Say yes to book, repeat for other times, or cancel.",
            Some(&action),
        ));
    }
    let response = a
        .http
        .post(format!("{}/calendar/book", a.calendar))
        .bearer_auth(&a.token)
        .json(&Booking {
            sid: sid.into(),
            start,
        })
        .send()
        .await?;
    if response.status() == StatusCode::CONFLICT {
        return Ok(xml(
            "That time is no longer available. Say repeat for current times.",
            Some("/voice/pick"),
        ));
    }
    let confirmed: String = response.error_for_status()?.json().await?;
    Ok(xml(
        &format!("Your appointment is confirmed for {}.", say(&confirmed)?),
        None,
    ))
}
fn credential(name: &str) -> Result<String> {
    let value = env::var(name).ok();
    let file = env::var_os(format!("{name}_FILE"));
    let secret = match (value, file) {
        (Some(value), None) => value,
        (None, Some(path)) => std::fs::read_to_string(path)
            .with_context(|| format!("read {name}_FILE"))?
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
        _ => anyhow::bail!("set exactly one of {name} or {name}_FILE"),
    };
    ensure!(!secret.trim().is_empty(), "{name} is empty");
    Ok(secret)
}

fn optional_binding(name: &str) -> Result<Option<String>> {
    env::var_os(name)
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("{name} must be valid UTF-8"))
        })
        .transpose()
}

pub fn serve(path: PathBuf, isolated_store: bool) -> Result<()> {
    let addr = setting("LISTEN", "127.0.0.1:8080");
    let private: SocketAddr = setting("CALENDAR_LISTEN", "127.0.0.1:8081")
        .parse()
        .context("invalid CALENDAR_LISTEN")?;
    ensure!(
        private.ip().is_loopback(),
        "CALENDAR_LISTEN must use a loopback address"
    );
    ensure!(env::var_os("CALENDAR_URL").is_none(),"replace CALENDAR_URL with CALENDAR_LISTEN; the calendar now uses a separate loopback socket");
    let public = reqwest::Url::parse(
        &env::var("PUBLIC_URL").context("set PUBLIC_URL to the public HTTPS origin")?,
    )?;
    ensure!(
        public.scheme() == "https"
            && public.host().is_some()
            && public.username().is_empty()
            && public.password().is_none()
            && public.path() == "/"
            && public.query().is_none()
            && public.fragment().is_none(),
        "PUBLIC_URL must be an HTTPS origin without credentials, path, query or fragment"
    );
    let account_sid = optional_binding("TWILIO_EXPECTED_ACCOUNT_SID")?;
    if let Some(sid) = &account_sid {
        ensure!(
            sid.strip_prefix("AC")
                .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())),
            "TWILIO_EXPECTED_ACCOUNT_SID must be an account SID"
        );
    }
    let destination = optional_binding("TWILIO_EXPECTED_TO")?;
    if let Some(to) = &destination {
        ensure!(
            to.strip_prefix('+')
                .is_some_and(|n| (1..=15).contains(&n.len())
                    && !n.starts_with('0')
                    && n.bytes().all(|b| b.is_ascii_digit())),
            "TWILIO_EXPECTED_TO must be an E.164 phone number"
        );
    }
    let token = credential("CALENDAR_TOKEN")?;
    let secret = credential("TWILIO_AUTH_TOKEN")?;
    ensure!(
        token.len() >= 32,
        "CALENDAR_TOKEN must contain at least 32 bytes"
    );
    let access = if isolated_store {
        store::Access::Isolated
    } else {
        store::Access::Calendar
    };
    store::open(&path, access)?;
    tokio::runtime::Runtime::new()?.block_on(async move {
        let calendar_listener = tokio::net::TcpListener::bind(private)
            .await
            .context("bind private calendar")?;
        let voice_listener = tokio::net::TcpListener::bind(addr)
            .await
            .context("bind voice webhook")?;
        let limits = Arc::new(Limits::load()?);
        let model_url = if limits.models > 0 { Some(model_endpoint()?) } else { None };
        let app = App {
            db: path,
            access,
            limits,
            model_url,
            account_sid,
            destination,
            public: public.origin().ascii_serialization(),
            secret,
            token,
            calendar: format!("http://{}", calendar_listener.local_addr()?),
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()?,
        };
        let calendar = Router::new()
            .route("/calendar/slots", get(slots))
            .route("/calendar/book", post(book))
            .layer(axum::extract::DefaultBodyLimit::max(8192))
            .with_state(app.clone());
        let voice = Router::new()
            .route("/voice", post(webhook))
            .route("/voice/pick", post(webhook))
            .route("/voice/confirm", post(webhook))
            .layer(axum::extract::DefaultBodyLimit::max(16384))
            .layer(middleware::from_fn_with_state(app.limits.clone(),shed_load))
            .with_state(app);
        eprintln!("{}",json!({"event":"listeners_bound","voice":voice_listener.local_addr()?.to_string(),"calendar":calendar_listener.local_addr()?.to_string()}));
        tokio::try_join!(
            async { axum::serve(calendar_listener, calendar).await },
            serve_webhooks(voice_listener, voice)
        )?;
        Ok(())
    })
}

/// Bound accepted sockets before a request reaches Axum's body and rate limits.
async fn serve_webhooks(listener: tokio::net::TcpListener, router: Router) -> std::io::Result<()> {
    use hyper::server::conn::http1;
    use hyper_util::{
        rt::{TokioIo, TokioTimer},
        service::TowerToHyperService,
    };
    let capacity = Arc::new(tokio::sync::Semaphore::new(64));
    let mut protocol = http1::Builder::new();
    protocol
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(5))
        .max_header_size(16 * 1024)
        .max_headers(64)
        .keep_alive(false);
    loop {
        let permit = capacity
            .clone()
            .acquire_owned()
            .await
            .expect("private semaphore stays open");
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            }
        };
        let connection = protocol.serve_connection(
            TokioIo::new(stream),
            TowerToHyperService::new(router.clone()),
        );
        tokio::spawn(async move {
            let _permit = permit;
            let _ = tokio::time::timeout(Duration::from_secs(20), connection).await;
        });
    }
}
