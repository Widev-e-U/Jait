#[path = "../evidence.rs"]
mod evidence;
// Runs reference implementation checks separately from backend-neutral HTTP contracts.
#[path = "../fixture_internal_contracts.rs"]
mod fixture_internal_contracts;
#[path = "../internal_contracts.rs"]
mod internal_contracts;
#[path = "../internal_driver.rs"]
mod internal_driver;
#[path = "../security_internal_contracts.rs"]
mod security_internal_contracts;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::Instant,
};
static CANCELLED: AtomicBool = AtomicBool::new(false);
const DEFAULT_WORKERS: usize = internal_driver::MAX_CONCURRENT_DRIVERS;
const WORKERS_ENV: &str = "JAIT_CONTRACT_INTERNAL_WORKERS";

fn worker_count() -> Result<usize> {
    let Some(value) = std::env::var_os(WORKERS_ENV) else {
        return Ok(DEFAULT_WORKERS);
    };
    let max = internal_driver::MAX_CONCURRENT_DRIVERS;
    value
        .to_str()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| (1..=max).contains(value))
        .with_context(|| format!("{WORKERS_ENV} must be an integer from 1 to {max}"))
}

fn cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}

fn case_report(id: &str, check: impl FnOnce() -> Result<()>) -> Value {
    let start = Instant::now();
    let (status, error) = match check() {
        Ok(()) => ("passed", Value::Null),
        Err(error) => ("failed", json!(format!("{error:#}"))),
    };
    let duration_ms = start.elapsed().as_millis();
    println!("{status}: {id}");
    if error != Value::Null {
        eprintln!("{error}");
    }
    json!({"id":id,"status":status,"error":error,"duration_ms":duration_ms})
}

fn run_vectors(
    root: &Path,
    directory: &Path,
    cases: &[fixture_internal_contracts::Case],
    workers: usize,
) -> Vec<Value> {
    let next = AtomicUsize::new(0);
    let mut reports = thread::scope(|scope| {
        let workers: Vec<_> = (0..workers.min(cases.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut reports = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(case) = cases.get(index) else { break };
                        let report = case_report(case.id(), || {
                            fixture_internal_contracts::check(root, directory, &cancelled, case)
                        });
                        reports.push((index, report));
                    }
                    reports
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("internal contract worker panicked"))
            .collect::<Vec<_>>()
    });
    // Keep evidence in registration order regardless of when workers finish.
    reports.sort_unstable_by_key(|(index, _)| *index);
    reports.into_iter().map(|(_, report)| report).collect()
}

fn run() -> Result<bool> {
    let workers = worker_count()?;
    ctrlc::set_handler(|| CANCELLED.store(true, Ordering::SeqCst))?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let directory = root
        .join(".jait/artifacts/contracts")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&directory)?;
    // Some vector drivers create fixtures beneath this parent with mkdtemp.
    fs::create_dir_all(root.join(".jait/artifacts/source-review"))?;
    println!("Artifacts: {}", directory.display());
    let source_fingerprints = evidence::snapshot(&root)?;
    let started = Instant::now();
    let mut cases: Vec<Value> = Vec::new();
    let vector_cases = fixture_internal_contracts::cases(&root)?;
    let static_cases = internal_contracts::CASES
        .iter()
        .chain(security_internal_contracts::CASES.iter());
    let mut ids = std::collections::BTreeSet::new();
    for id in static_cases
        .clone()
        .map(|(id, _)| *id)
        .chain(vector_cases.iter().map(|case| case.id()))
    {
        anyhow::ensure!(
            ids.insert(id.to_owned()),
            "duplicate internal scenario id: {id}"
        );
    }
    for (id, check) in static_cases {
        cases.push(case_report(id, || check(&root, &directory, &cancelled)));
    }
    println!("Running vector scenarios with {workers} workers");
    let reports = run_vectors(&root, &directory, &vector_cases, workers);
    for (case, report) in vector_cases.iter().zip(reports) {
        // A gated original test still runs its reviewed Rust oracle through the reuse
        // scenario. Record that registration under its own id so the audit reads the
        // execution that happened instead of an unlabelled gap.
        let alias = (report["status"] == "passed")
            .then(|| case.reused_declaration())
            .flatten()
            .filter(|declaration| ids.insert(declaration.clone()))
            .map(|id| json!({"id":id,"status":"passed","error":Value::Null,"duration_ms":report["duration_ms"]}));
        cases.push(report);
        cases.extend(alias);
    }
    let passed = cases
        .iter()
        .filter(|case| case["status"] == "passed")
        .count();
    let sources_unchanged = source_fingerprints == evidence::snapshot(&root)?;
    let success = passed == cases.len() && sources_unchanged;
    let report = json!({
        "source_fingerprints":source_fingerprints,"sources_unchanged":sources_unchanged,
        "schema_version":1,"contract_version":env!("CARGO_PKG_VERSION"),"backend_label":"typescript",
        "profile":"typescript-internal-reference","success":success,"duration_ms":started.elapsed().as_millis(),
        "summary":{"passed":passed,"required":cases.len()},"cases":cases,
        "not_covered":["Rust gateway runtime parity","HTTP routing, consent execution, scanner execution","provider streams and database recovery"],
        "limitations":["Requires Bun and current TypeScript source; test-only adapters invoke production functions; Rust owns inputs and expected outcomes","Each call has a fresh process and project-local home; 64 KiB input, 256 KiB per output stream, 10 second timeout"]
    });
    let path = directory.join("report.json");
    fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{passed}/{} required scenarios passed. Report: {}",
        cases.len(),
        path.display()
    );
    Ok(success)
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::from(2)
        }
    }
}
