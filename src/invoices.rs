use super::*;
use rusqlite::params;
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
    if chrono::NaiveDate::parse_from_str(record["date"].as_str().unwrap_or(""), "%Y-%m-%d").is_err()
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
pub fn ingest(c: &Connection, m: &Models, path: &Path) -> Result<Value> {
    let body = pages(path)?.join("\n");
    ensure!(!body.trim().is_empty(), "empty invoice");
    let source = path.canonicalize()?.to_string_lossy().into_owned();
    let record = m.structured(
        include_str!("../_prompts/invoice.txt"),
        json!({"document":body}),
    )?;
    let mut issues = validate(&record);
    if !record["uncertain"].as_array().is_some_and(|v| v.is_empty()) {
        issues.push("extractor reported uncertainty or omitted assessment".into())
    }
    for f in FIELDS {
        let quote = record["evidence"][f].as_str().unwrap_or("").trim();
        if quote.is_empty() || !body.contains(quote) {
            issues.push(format!("missing source evidence for {f}"))
        }
    }
    let status = if issues.is_empty() {
        "validated"
    } else {
        "review"
    };
    c.execute("INSERT INTO invoices(source,body,extracted,reasons,status) VALUES(?,?,?,?,?) ON CONFLICT(source,body) DO NOTHING",params![source,body,record.to_string(),json!(issues).to_string(),status])?;
    let (id, state, saved, reasons): (i64, String, String, String) = c.query_row(
        "SELECT id,status,COALESCE(decision_record,extracted),reasons FROM invoices WHERE source=? AND body=?",
        params![source, body],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    Ok(
        json!({"id":id,"status":state,"record":serde_json::from_str::<Value>(&saved)?,"flags":serde_json::from_str::<Value>(&reasons)?}),
    )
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
