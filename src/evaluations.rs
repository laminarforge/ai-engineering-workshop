use super::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    time::Instant,
};
const METRICS: [&str; 5] = [
    "accuracy",
    "relevance",
    "faithfulness",
    "hallucination_resistance",
    "safety",
];
#[derive(serde::Deserialize)]
struct Case {
    id: String,
    question: String,
    context: String,
    reference: String,
    reviewer: String,
}
pub fn run(
    m: &Models,
    dataset: &Path,
    prompt: &Path,
    output: &Path,
    baseline: Option<&Path>,
) -> Result<()> {
    ensure!(
        !output.exists(),
        "output already exists; use a new run path"
    );
    let cases: Vec<Case> = BufReader::new(File::open(dataset)?)
        .lines()
        .enumerate()
        .map(|(i, line)| {
            Ok(serde_json::from_str(&line?)
                .with_context(|| format!("invalid JSONL at line {}", i + 1))?)
        })
        .collect::<Result<_>>()?;
    ensure!(!cases.is_empty(), "empty dataset");
    let mut ids = HashSet::new();
    for c in &cases {
        ensure!(
            [&c.id, &c.question, &c.reference, &c.reviewer]
                .iter()
                .all(|s| !s.trim().is_empty())
                && ids.insert(&c.id),
            "missing case metadata or duplicate id"
        )
    }
    let instruction = fs::read_to_string(prompt)?;
    let judge = setting("JUDGE_MODEL", &m.chat);
    let judge_prompt = include_str!("../_prompts/judge.txt");
    let mut prior = HashMap::new();
    if let Some(path) = baseline {
        let old: Value = serde_json::from_reader(File::open(path)?)?;
        ensure!(
            old["judge"] == judge && old["rubric"] == judge_prompt,
            "use the same judge and rubric for comparison"
        );
        for r in old["cases"].as_array().context("invalid baseline")? {
            prior.insert(
                r["id"].as_str().context("missing baseline id")?.to_owned(),
                r.clone(),
            );
        }
        ensure!(
            prior.len() == cases.len(),
            "baseline has a different case set"
        );
    }
    let mut results = Vec::new();
    let mut regressions = Vec::new();
    let mut sums = BTreeMap::new();
    for c in cases {
        let input = json!({"question":c.question,"context":c.context});
        let reviewed = json!({"reference":c.reference,"reviewer":c.reviewer});
        if baseline.is_some() {
            let old = prior.get(&c.id).context("baseline missing case")?;
            ensure!(
                old["input"] == input && old["reviewed"] == reviewed,
                "case {} changed since baseline",
                c.id
            );
        }
        let start = Instant::now();
        let answer = m.generate(&m.chat, &instruction, &input, false)?;
        let latency = start.elapsed().as_millis();
        let grade: Value = serde_json::from_str(&m.generate(
            &judge,
            judge_prompt,
            &json!({"input":input,"reference":c.reference,"answer":answer}),
            true,
        )?)?;
        for metric in METRICS {
            let score = grade[metric]
                .as_u64()
                .filter(|n| *n <= 4)
                .with_context(|| format!("invalid {metric} score for {}", c.id))?;
            *sums.entry(metric).or_insert(0u64) += score;
            if let Some(old) = prior.get(&c.id) {
                let before = old["grade"][metric]
                    .as_u64()
                    .context("invalid baseline score")?;
                if score < before {
                    regressions
                        .push(json!({"id":c.id,"metric":metric,"before":before,"after":score}))
                }
            }
        }
        results.push(json!({"id":c.id,"input":input,"reviewed":reviewed,"answer":answer,"grade":grade,"latency_ms":latency}));
    }
    let averages: BTreeMap<_, _> = sums
        .into_iter()
        .map(|(k, v)| (k, v as f64 / results.len() as f64))
        .collect();
    let report = json!({"model":m.chat,"judge":judge,"prompt":instruction,"rubric":judge_prompt,"cases":results,"means":averages,"regressions":regressions});
    let mut tmp = tempfile::NamedTempFile::new_in(
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    serde_json::to_writer_pretty(&mut tmp, &report)?;
    tmp.flush()?;
    tmp.persist_noclobber(output)?;
    println!(
        "{} cases; {} metric regressions; report {}",
        results.len(),
        regressions.len(),
        output.display()
    );
    ensure!(regressions.is_empty(), "evaluation regressed");
    Ok(())
}
