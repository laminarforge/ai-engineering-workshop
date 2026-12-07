use super::*;
use std::collections::HashSet;
fn clean(s: &str) -> String {
    let mut inside = false;
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ')
            }
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn search(m: &Models, q: &str, provider: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    if provider == "Wikipedia" {
        let v: Value = m
            .client
            .get("https://en.wikipedia.org/w/api.php")
            .query(&[
                ("action", "query"),
                ("format", "json"),
                ("formatversion", "2"),
                ("generator", "search"),
                ("gsrsearch", q),
                ("gsrlimit", "4"),
                ("prop", "extracts|info"),
                ("inprop", "url"),
                ("exintro", "1"),
                ("explaintext", "1"),
                ("exlimit", "4"),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        if v.get("error").is_some() {
            anyhow::bail!("Wikipedia search failed")
        }
        for r in v["query"]["pages"].as_array().into_iter().flatten() {
            if let (Some(title), Some(url), Some(body)) = (
                r["title"].as_str(),
                r["fullurl"].as_str(),
                r["extract"].as_str(),
            ) {
                items.push(json!({"title":title,"url":url,"text":clean(body)}));
            }
        }
    } else if provider == "Crossref" {
        let v: Value = m
            .client
            .get("https://api.crossref.org/works")
            .query(&[("query.bibliographic", q), ("rows", "8")])
            .send()?
            .error_for_status()?
            .json()?;
        for r in v["message"]["items"]
            .as_array()
            .context("Crossref response")?
        {
            if let (Some(title), Some(url)) = (r["title"][0].as_str(), r["URL"].as_str()) {
                items.push(json!({"title":title,"url":url,"doi":r["DOI"],"text":clean(&format!("{title} {}",r["abstract"].as_str().unwrap_or("")))}))
            }
        }
    } else {
        let v: Value = m
            .client
            .get("https://www.ebi.ac.uk/europepmc/webservices/rest/search")
            .query(&[
                ("query", q),
                ("format", "json"),
                ("pageSize", "8"),
                ("resultType", "core"),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        for r in v["resultList"]["result"]
            .as_array()
            .context("Europe PMC response")?
        {
            if let (Some(title), Some(id), Some(source)) =
                (r["title"].as_str(), r["id"].as_str(), r["source"].as_str())
            {
                items.push(json!({"title":title,"url":format!("https://europepmc.org/article/{source}/{id}"),"doi":r["doi"],"text":clean(&format!("{title} {}",r["abstractText"].as_str().unwrap_or("")))}))
            }
        }
    }
    Ok(items)
}
pub fn report(m: &Models, q: &str) -> Result<Value> {
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    let mut unavailable = Vec::new();
    for provider in ["Europe PMC", "Crossref", "Wikipedia"] {
        match search(m, q, provider) {
            Ok(items) => {
                for mut item in items {
                    let key = item["doi"]
                        .as_str()
                        .unwrap_or(item["title"].as_str().unwrap_or(""))
                        .to_lowercase();
                    if seen.insert(key) {
                        item["id"] = json!(records.len() + 1);
                        item["text"] = json!(item["text"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(2400)
                            .collect::<String>());
                        records.push(item)
                    }
                }
            }
            Err(e) => unavailable.push(format!("{provider}: {e}")),
        }
    }
    ensure!(
        records.len() >= 2,
        "fewer than two independent records: {unavailable:?}"
    );
    let draft = m.structured(
        include_str!("../_prompts/research.txt"),
        json!({"question":q,"records":records}),
    )?;
    let mut out = json!({"question":q,"provider_errors":unavailable});
    for kind in ["findings", "conflicts"] {
        let mut verified = Vec::new();
        for finding in draft[kind]
            .as_array()
            .context("malformed research report")?
        {
            let mut evidence = Vec::new();
            let mut ids = HashSet::new();
            for cite in finding["evidence"].as_array().into_iter().flatten() {
                let Some(r) = records.iter().find(|r| r["id"] == cite["id"]) else {
                    continue;
                };
                let quote = cite["quote"].as_str().unwrap_or("").trim();
                if !quote.is_empty()
                    && r["text"].as_str().unwrap_or("").contains(quote)
                    && ids.insert(cite["id"].to_string())
                {
                    evidence.push(json!({"quote":quote,"url":r["url"],"title":r["title"]}))
                }
            }
            if evidence.len() < if kind == "conflicts" { 2 } else { 1 } {
                continue;
            }
            let claim = json!({"kind":kind,"claim":finding["claim"],"evidence":evidence});
            if m.structured(include_str!("../_prompts/verify.txt"), claim.clone())?["supported"]
                == true
            {
                verified.push(claim)
            }
        }
        out[kind] = json!(verified);
    }
    Ok(out)
}
