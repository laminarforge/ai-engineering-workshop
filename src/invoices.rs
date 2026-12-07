use super::*;
use rusqlite::{params, OptionalExtension};
const FIELDS: [&str; 7] = [
    "vendor",
    "number",
    "date",
    "currency",
    "subtotal_cents",
    "tax_cents",
    "total_cents",
];
fn validate(record: &Value) -> Vec<String> {
    let mut issues = Vec::new();
    for f in ["vendor", "number"] {
        if record[f].as_str().unwrap_or("").trim().is_empty() {
            issues.push(format!("missing {f}"))
        }
    }
    if record["date"]
        .as_str()
        .unwrap_or("")
        .parse::<jiff::civil::Date>()
        .is_err()
    {
        issues.push("invalid date".into())
    }
    if !matches!(
        record["currency"].as_str(),
        Some("USD" | "EUR" | "GBP" | "CAD" | "AUD" | "NZD" | "CHF")
    ) {
        issues.push("unsupported or missing currency".into());
    }
    match (
        record["subtotal_cents"].as_u64(),
        record["tax_cents"].as_u64(),
        record["total_cents"].as_u64(),
    ) {
        (Some(s), Some(t), Some(total)) if s.checked_add(t) == Some(total) => {}
        _ => issues.push("amounts missing, negative or out of balance".into()),
    }
    issues
}
fn saved(c: &Connection, source: &str, body: &str) -> Result<Option<Value>> {
    let row = c.query_row(
        "SELECT id,status,COALESCE(decision_record,extracted),reasons FROM invoices WHERE source=? AND body=?",
        params![source, body],
        |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?)),
    ).optional()?;
    row.map(|(id,status,record,flags)| Ok(json!({"id":id,"status":status,
        "record":serde_json::from_str::<Value>(&record)?,"flags":serde_json::from_str::<Value>(&flags)?}))).transpose()
}

// Require an exact monetary token. Comparing integers avoids rounding and
// prevents a total such as 10.00 from matching the substring of 110.00.
fn supports_amount(quote: &str, cents: u64) -> bool {
    quote
        .split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '.' | ',' | '-'))
        .any(|token| {
            let cleaned = token.trim_end_matches(['.', ',']).replace(',', "");
            let (whole, fraction) = cleaned.split_once('.').unwrap_or((&cleaned, ""));
            let Ok(whole) = whole.parse::<u64>() else {
                return false;
            };
            let fraction = match fraction.len() {
                0 => 0,
                1 => match fraction.parse::<u64>() {
                    Ok(n) => n * 10,
                    Err(_) => return false,
                },
                2 => match fraction.parse::<u64>() {
                    Ok(n) => n,
                    Err(_) => return false,
                },
                _ => return false,
            };
            whole.checked_mul(100).and_then(|n| n.checked_add(fraction)) == Some(cents)
        })
}

pub fn ingest(c: &Connection, m: &Models, path: &Path) -> Result<Value> {
    let body = pages(path)?.join("\n");
    ensure!(!body.trim().is_empty(), "empty invoice");
    let source = path.canonicalize()?.to_string_lossy().into_owned();
    if let Some(previous) = saved(c, &source, &body)? {
        return Ok(previous);
    }
    let raw = m.generate(
        &m.chat,
        include_str!("../_prompts/invoice.txt"),
        &json!({"document":body}),
        true,
    )?;
    let (record, mut issues) = match serde_json::from_str::<Value>(&raw) {
        Ok(value) if value.is_object() => {
            let issues = validate(&value);
            (value, issues)
        }
        _ => (
            json!({"unparsed_output":raw}),
            vec!["model returned an invalid invoice record".into()],
        ),
    };
    if !record["uncertain"].as_array().is_some_and(|v| v.is_empty()) {
        issues.push("extractor reported uncertainty or omitted assessment".into())
    }
    for f in FIELDS {
        let quote = record["evidence"][f].as_str().unwrap_or("").trim();
        if quote.is_empty() || !body.contains(quote) {
            issues.push(format!("missing source evidence for {f}"))
        } else if let Some(amount) = record[f].as_u64() {
            if f.ends_with("_cents") && !supports_amount(quote, amount) {
                issues.push(format!("source amount differs for {f}"));
            }
        } else if matches!(f, "vendor" | "number")
            && !quote
                .to_lowercase()
                .contains(&record[f].as_str().unwrap_or("").to_lowercase())
        {
            issues.push(format!("source value differs for {f}"))
        }
    }
    let status = if issues.is_empty() {
        "validated"
    } else {
        "review"
    };
    c.execute("INSERT INTO invoices(source,body,extracted,reasons,status) VALUES(?,?,?,?,?) ON CONFLICT(source,body) DO NOTHING",params![source,body,record.to_string(),json!(issues).to_string(),status])?;
    saved(c, &source, &body)?.context("invoice record missing after insert")
}
pub fn review(c: &Connection) -> Result<Value> {
    let mut stmt = c.prepare(
        "SELECT id,source,body,extracted,reasons FROM invoices WHERE status='review' ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    let mut list = Vec::new();
    while let Some(r) = rows.next()? {
        list.push(json!({"id":r.get::<_,i64>(0)?,"file":r.get::<_,String>(1)?,"source_text":r.get::<_,String>(2)?,"extracted":serde_json::from_str::<Value>(&r.get::<_,String>(3)?)?,"reasons":serde_json::from_str::<Value>(&r.get::<_,String>(4)?)?}))
    }
    Ok(json!(list))
}
pub fn decide(c: &Connection, id: i64, decision: &str, path: Option<&Path>) -> Result<()> {
    let corrected = if decision == "approve" {
        let record: Value = serde_json::from_slice(&std::fs::read(
            path.context("approve requires --corrected FILE")?,
        )?)?;
        let issues = validate(&record);
        ensure!(issues.is_empty(), "invalid correction: {issues:?}");
        Some(record.to_string())
    } else {
        None
    };
    ensure!(
        c.execute(
            "UPDATE invoices SET status=?,decision_record=? WHERE id=? AND status='review'",
            params![decision, corrected, id]
        )? == 1,
        "invoice is missing or already decided"
    );
    println!("Invoice {id}: {decision}");
    Ok(())
}
