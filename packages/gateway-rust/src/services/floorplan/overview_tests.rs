use std::{fs, path::PathBuf};

use serde_json::json;

use super::FloorplanService;

const BUNDLED_ONLY_ARGUMENT: &str = "use-bundled-command";

struct Fixture {
    project: PathBuf,
    graph: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("floorplan-overview-{}", uuid::Uuid::new_v4()));
        let graph = project.join("floorplan/graph.json");
        fs::create_dir_all(graph.parent().unwrap()).unwrap();
        Self { project, graph }
    }

    fn bundled_service(&self) -> FloorplanService {
        FloorplanService::new(self.project.as_path()).with_node_bin("node")
    }

    fn service_without_node(&self) -> FloorplanService {
        FloorplanService::new(self.project.as_path())
            .with_node_bin(self.project.join("absent-node"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.project);
    }
}

#[tokio::test]
async fn native_overview_matches_bundled_command_for_generated_graphs() {
    let fixture = Fixture::new();
    let native = fixture.service_without_node();
    let bundled = fixture.bundled_service();
    let bundled_args = [BUNDLED_ONLY_ARGUMENT.to_owned()];
    let representative = json!({
        "project": {"name": "Ordérs 🧾", "summary": "A map\nfor local use"},
        "nodes": [
            {"id": "database", "label": "Database", "kind": "storage", "parent": "backend"},
            {"id": "backend", "label": "Backend", "kind": "subsystem", "summary": "Request handling"},
            {"id": "frontend", "label": "Frontend", "kind": "subsystem"},
            {"id": "handlers", "label": "Handlers", "kind": "module", "parent": "backend"}
        ],
        "files": [
            {"p": "src/orders.ts", "n": "handlers", "name": "Orders", "d": "Produces orders"},
            {"p": "src/view.ts", "n": "frontend", "name": "View"}
        ],
        "routes": [{"f": "src/orders.ts", "m": "GET", "p": "/orders", "name": "List orders"}],
        "links": [],
        "flows": [{
            "title": "Order flow",
            "steps": [{"ref": "n:frontend", "note": "Open orders"}, {"ref": "r:0", "note": "Fetch results"}]
        }],
        "recent": {
            "tasks": [
                {"title": "List orders", "request": "Show orders", "summary": "Added list endpoint"},
                {"title": "Storage", "request": "Store records", "summary": "Added storage"}
            ],
            "items": [
                {"id": "r:0", "note": "Routed", "task": 0},
                {"id": "n:database", "note": "Stored", "task": 1},
                {"id": "n:handlers", "note": "Handled", "task": 0}
            ]
        }
    })
    .to_string();
    let empty_recent = json!({
        "project": {"name": "Blank map"},
        "nodes": [],
        "files": [],
        "recent": {"tasks": [], "items": []}
    })
    .to_string();
    let with_bom = format!("\u{feff}{representative}");

    for (graph, expected) in [
        (representative, REPRESENTATIVE_OVERVIEW),
        (with_bom, REPRESENTATIVE_OVERVIEW),
        (empty_recent, EMPTY_RECENT_OVERVIEW),
    ] {
        fs::write(&fixture.graph, graph).unwrap();
        let bundled_output = bundled
            .query(&fixture.project, "overview", &bundled_args)
            .await;
        assert_eq!(bundled_output, expected);
        assert_eq!(
            native.query(&fixture.project, "overview", &[]).await,
            expected
        );
    }
}

#[tokio::test]
async fn overview_options_match_the_bundled_command_without_node() {
    let fixture = Fixture::new();
    fs::write(
        &fixture.graph,
        r#"{"project":{"name":"Orders 🧾"},"nodes":[],"files":[]}"#,
    )
    .unwrap();
    let bundled = fixture.bundled_service();
    let native = fixture.service_without_node();
    let fallback_arg = BUNDLED_ONLY_ARGUMENT.to_owned();

    let reference = bundled
        .query(
            &fixture.project,
            "overview",
            std::slice::from_ref(&fallback_arg),
        )
        .await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reference).unwrap()["project"],
        "Orders 🧾"
    );

    let supported: &[&[&str]] = &[
        &["--kind", "module"],
        &["--kind", "file"],
        &["--kind", "endpoint"],
        &["--kind", "symbol"],
        &["--limit", "4"],
        &["--kind", "module", "--limit", "4"],
        &["--limit", "4", "--kind", "module"],
    ];
    for case in supported {
        let args: Vec<_> = case.iter().map(|arg| (*arg).to_owned()).collect();
        let mut bundled_args = args.clone();
        bundled_args.push(fallback_arg.clone());
        assert_eq!(
            bundled
                .query(&fixture.project, "overview", &bundled_args)
                .await,
            reference,
            "{case:?}"
        );
        assert_eq!(
            native.query(&fixture.project, "overview", &args).await,
            reference,
            "{case:?}"
        );
    }

    let missing_node = native
        .query(
            &fixture.project,
            "overview",
            std::slice::from_ref(&fallback_arg),
        )
        .await;
    assert!(!missing_node.is_empty());
    assert_ne!(missing_node, reference);
    let fallback: &[&[&str]] = &[
        &["--kind"],
        &["--limit", "4", "--limit", "8"],
        &["--kind", "unknown"],
        &["--limit", ""],
        &["--limit", "+4"],
        &["--limit", "99999999999"],
    ];
    for case in fallback {
        let args: Vec<_> = case.iter().map(|arg| (*arg).to_owned()).collect();
        assert_eq!(
            native.query(&fixture.project, "overview", &args).await,
            missing_node,
            "{case:?}"
        );
        assert_eq!(
            bundled.query(&fixture.project, "overview", &args).await,
            reference,
            "{case:?}"
        );
    }
    let find_args = ["orders".into(), "--kind".into(), "module".into()];
    assert_eq!(
        bundled.query(&fixture.project, "find", &find_args).await,
        "[]"
    );
    assert_eq!(
        native.query(&fixture.project, "find", &find_args).await,
        missing_node
    );
}

#[tokio::test]
async fn overview_fallback_rewinds_unsupported_graphs_and_preserves_output_limits() {
    let fixture = Fixture::new();
    let bundled = fixture.bundled_service();
    let bundled_args = [BUNDLED_ONLY_ARGUMENT.to_owned()];
    let legacy = json!({
        "project": {"name": "Legacy map"},
        "nodes": [],
        "files": [],
        "routes": false,
    })
    .to_string();
    for (graph, marker) in [
        ("{invalid json}".to_owned(), "SyntaxError:"),
        (legacy, "\"project\": \"Legacy map\""),
    ] {
        fs::write(&fixture.graph, graph).unwrap();
        let reference = bundled
            .query(&fixture.project, "overview", &bundled_args)
            .await;
        assert!(reference.contains(marker), "{reference}");
        assert_eq!(
            bundled.query(&fixture.project, "overview", &[]).await,
            reference
        );
    }

    fs::write(
        &fixture.graph,
        r#"{"project":{"name":"Small output limit"},"nodes":[],"files":[]}"#,
    )
    .unwrap();
    let max_output_chars = 24;
    let capped = fixture
        .bundled_service()
        .with_max_output_chars(max_output_chars);
    let reference = capped
        .query(&fixture.project, "overview", &bundled_args)
        .await;
    assert!(reference.starts_with("{\n \"project\": \"Small out"));
    assert_eq!(reference.chars().count(), max_output_chars);
    assert_eq!(
        capped.query(&fixture.project, "overview", &[]).await,
        reference
    );

    let capped_without_node = fixture
        .service_without_node()
        .with_max_output_chars(max_output_chars);
    let spawn_error = capped_without_node
        .query(&fixture.project, "overview", &bundled_args)
        .await;
    assert!(!spawn_error.is_empty());
    assert_eq!(
        capped_without_node
            .query(&fixture.project, "overview", &[])
            .await,
        spawn_error
    );

    let mut oversized = fs::read(&fixture.graph).unwrap();
    // Trailing whitespace keeps the JSON shape valid while exceeding the native read bound.
    oversized.resize(2 * 1024 * 1024 + 1, b' ');
    fs::write(&fixture.graph, oversized).unwrap();
    let reference = bundled
        .query(&fixture.project, "overview", &bundled_args)
        .await;
    assert!(reference.contains("Small output limit"));
    assert_eq!(
        bundled.query(&fixture.project, "overview", &[]).await,
        reference
    );
    assert_eq!(
        fixture
            .service_without_node()
            .query(&fixture.project, "overview", &[])
            .await,
        spawn_error
    );
}

#[tokio::test]
async fn overview_keeps_missing_and_out_of_scope_graphs_closed() {
    let fixture = Fixture::new();
    let native = fixture.service_without_node();
    assert_eq!(native.query(&fixture.project, "overview", &[]).await, "");

    #[cfg(target_os = "linux")]
    {
        let outside = Fixture::new();
        fs::write(
            &outside.graph,
            r#"{"project":{"name":"Outside project"},"nodes":[],"files":[]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.graph.canonicalize().unwrap(), &fixture.graph).unwrap();
        assert_eq!(native.query(&fixture.project, "overview", &[]).await, "");
    }
}

// Captured from the bundled Node command for these inert fixtures.
const REPRESENTATIVE_OVERVIEW: &str = r#"{
 "project": "Ordérs 🧾",
 "summary": "A map\nfor local use",
 "systems": [
  {
   "id": "n:backend",
   "name": "Backend",
   "kind": "subsystem",
   "description": "Request handling",
   "modules": [
    "n:database Database",
    "n:handlers Handlers"
   ]
  },
  {
   "id": "n:frontend",
   "name": "Frontend",
   "kind": "subsystem",
   "description": "",
   "modules": []
  }
 ],
 "flows": [
  {
   "title": "Order flow",
   "steps": [
    "n:frontend Open orders",
    "r:0 Fetch results"
   ]
  }
 ],
 "counts": {
  "files": 2,
  "endpoints": 1
 },
 "recentWork": [
  {
   "title": "List orders",
   "request": "Show orders",
   "summary": "Added list endpoint",
   "changed": [
    "r:0 Routed",
    "n:handlers Handled"
   ]
  },
  {
   "title": "Storage",
   "request": "Store records",
   "summary": "Added storage",
   "changed": [
    "n:database Stored"
   ]
  }
 ]
}"#;

const EMPTY_RECENT_OVERVIEW: &str = r#"{
 "project": "Blank map",
 "summary": "",
 "systems": [],
 "flows": [],
 "counts": {
  "files": 0,
  "endpoints": 0
 },
 "recentWork": []
}"#;
