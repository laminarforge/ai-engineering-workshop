use super::*;
use rusqlite::params;

pub fn index(c: &mut Connection, m: &Models, files: &[PathBuf]) -> Result<()> {
    ensure!(!files.is_empty(), "supply at least one file");
    for path in files {
        let name = path.canonicalize()?.to_string_lossy().into_owned();
        let mut chunks = Vec::new();
        for (page, text) in pages(path)?.iter().enumerate() {
            let words: Vec<_> = text.split_whitespace().collect();
            for start in (0..words.len()).step_by(150) {
                let end = (start + 180).min(words.len());
                let body = words[start..end].join(" ");
                let vector = serde_json::to_string(&m.vector(&body)?)?;
                chunks.push((
                    i64::try_from(page + 1)?,
                    i64::try_from(start)?,
                    body,
                    vector,
                ));
                if end == words.len() {
                    break;
                }
            }
        }
        ensure!(!chunks.is_empty(), "no readable text in {name}");
        let tx = c.transaction()?;
        tx.execute("DELETE FROM passages WHERE file=?", [&name])?;
        for (page, seq, body, vector) in &chunks {
            tx.execute(
                "INSERT INTO passages VALUES(?,?,?,?,?,?)",
                params![name, page, seq, body, m.embed, vector],
            )?;
        }
        tx.commit()?;
        println!("Indexed {} passages from {name}", chunks.len());
    }
    Ok(())
}
pub fn ask(c: &Connection, m: &Models, q: &str) -> Result<Value> {
    let query = m.vector(q)?;
    let mut stmt = c.prepare("SELECT file,page,body,vector FROM passages WHERE model=?")?;
    let mut rows = stmt.query([&m.embed])?;
    let mut best = Vec::new();
    while let Some(row) = rows.next()? {
        let vector: Vec<f64> = serde_json::from_str(&row.get::<_, String>(3)?)?;
        ensure!(
            query.len() == vector.len(),
            "embedding dimensions changed; reindex files"
        );
        // Ollama's embed endpoint returns unit vectors.
        let score: f64 = vector.iter().zip(&query).map(|(x, y)| x * y).sum();
        best.push((score,json!({"file":row.get::<_,String>(0)?,"page":row.get::<_,i64>(1)?,"body":row.get::<_,String>(2)?})));
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        best.truncate(6);
    }
    ensure!(
        !best.is_empty(),
        "index documents with the selected embedding model first"
    );
    let mut sources = Vec::new();
    for (_, mut src) in best {
        src["id"] = json!(sources.len() + 1);
        sources.push(src)
    }
    let result = m.structured(
        include_str!("../_prompts/answer.txt"),
        json!({"question":q,"passages":sources}),
    )?;
    let mut claims = Vec::new();
    for claim in result["claims"].as_array().context("missing claims")? {
        let Some(src) = claim["source"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| sources.get(i as usize))
        else {
            continue;
        };
        let quote = claim["quote"].as_str().unwrap_or("").trim();
        if !quote.is_empty()
            && src["body"].as_str().unwrap_or("").contains(quote)
            && claim["text"].is_string()
        {
            let supported = m.structured(include_str!("../_prompts/verify.txt"),
                json!({"kind":"document answer","question":q,"claim":claim["text"],"evidence":[{"quote":quote}]}))?;
            if supported["supported"] != true {
                continue;
            }
            claims.push(
                json!({"answer":claim["text"],"file":src["file"],"page":src["page"],"quote":quote}),
            );
        }
    }
    Ok(json!({"question":q,"insufficient_evidence":claims.is_empty(),"claims":claims}))
}
