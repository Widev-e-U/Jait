use super::{MACHINES, definitions};
use crate::tools::{
    catalog::{CatalogTool, DirectTools, NativeCatalog},
    registry::ToolRegistry,
};
use serde_json::{Value, json};
use std::{collections::HashSet, rc::Rc};

fn catalog(input: Value, disabled: &[&str], context: Value, direct: DirectTools) -> Value {
    // Use real metadata and search ranking, without granting an executor.
    let mut registry = ToolRegistry::<()>::new(Rc::new(|| "test".into()));
    for definition in definitions().into_iter().chain([json!({
        "name":"terminal.run", "source":"builtin", "category":"terminal", "tier":"standard",
        "description":"Run a command", "parameters":{"type":"object","properties":{}}
    })]) {
        registry.register(
            definition,
            Rc::new(|_, _, _| panic!("discovery tried to execute a tool")),
        );
    }
    let disabled: HashSet<_> = disabled.iter().map(|name| name.to_string()).collect();
    let result = CatalogTool::new(NativeCatalog {
        registry: &registry,
        user_id: Some("owner"),
        disabled: &disabled,
    })
    .execute_with_direct(&input, &context, &direct);
    assert_eq!(result["ok"], true);
    result["data"].clone()
}

fn feature<'a>(data: &'a Value, id: &str) -> &'a Value {
    data["pages"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
        .unwrap()
}

#[test]
fn the_list_filter_can_name_any_visible_category_and_preserves_disablement() {
    use crate::tools::meta_tools::{list_metadata, list_registered};
    let category = &list_metadata()["parameters"]["properties"]["category"];
    assert_eq!(category["type"], "string");
    assert!(category.get("enum").is_none());
    let mut registry = ToolRegistry::<()>::new(Rc::new(|| "test".into()));
    for definition in definitions() {
        registry.register(
            definition,
            Rc::new(|_, _, _| panic!("filtering tried to execute a tool")),
        );
    }
    let list = |category: &str, disabled: HashSet<String>| {
        list_registered(
            &registry,
            &disabled,
            &json!({"category":category}),
            false,
            Some("owner"),
        )
        .data
        .unwrap()
    };
    let network = list("network", HashSet::new());
    assert_eq!(network["categories"], json!(["network"]));
    assert!(network["catalogue"].as_str().unwrap().contains(MACHINES));
    let skills = list("skills", HashSet::from(["skills.read".to_owned()]));
    assert_eq!(skills["categories"], json!(["skills"]));
    let text = skills["catalogue"].as_str().unwrap();
    assert!(text.contains("**skills.search**"));
    assert!(!text.contains("**skills.read**"));
    assert_eq!(list("absent", HashSet::new())["total"], 0);
}

#[test]
fn machine_questions_surface_the_real_schema_without_requiring_page_names() {
    for question in [
        "Which of my machines can you access over SSH?",
        "Which of my machines can you access?",
        "Can we activate Wake-on-LAN on all my devices?",
        "my servers",
        "Tailscale",
        "SSH",
        "Welche Rechner kannst du erreichen?",
        "meine Server",
        "Show my PCs",
        "my PC",
        "show my connected hosts",
        "Mit welchen Geräten bist du verbunden?",
        "List the computers in my network",
        "What hosts are on my network?",
        "Can you see my NAS?",
    ] {
        let data = catalog(
            json!({"query":question}),
            &[],
            json!({}),
            DirectTools::new(),
        );
        assert_eq!(data["pages"][0]["id"], "network", "{question}");
        assert_eq!(
            data["recommendations"][0]["availableToolRefs"],
            json!([MACHINES]),
            "{question}"
        );
        assert_eq!(data["matches"][0]["name"], MACHINES, "{question}");
        assert_eq!(
            data["matches"][0]["parameters"]["additionalProperties"],
            false
        );
    }
}

#[test]
fn agent_machine_discovery_distinguishes_worker_grants_from_inventory() {
    for question in [
        "Run a build on an available worker",
        "Remember a machine administrator password",
        "Manage agent machines",
        "Use an SSH host for tests",
    ] {
        let data = catalog(
            json!({"query": question}),
            &[],
            json!({}),
            DirectTools::new(),
        );
        let result = &data["recommendations"][0];
        assert_eq!(result["featureId"], "agent-machines", "{question}");
        assert_eq!(
            result["availableToolRefs"],
            json!(crate::tools::tool_names::MACHINE_TOOLS),
            "{question}",
        );
    }

    let network = json!({"pageId": "network"});
    for alias in ["terminal.run", "jait.terminal", "execute"] {
        let data = catalog(network.clone(), &[alias], json!({}), DirectTools::new());
        let workers = feature(&data, "agent-machines");
        assert_eq!(workers["availability"], "restricted", "{alias}");
        assert_eq!(workers["availableToolRefs"], json!([]));
        assert_eq!(
            feature(&data, "discovery")["availableToolRefs"],
            json!([MACHINES])
        );
    }
    let data = catalog(network, &["machine.exec"], json!({}), DirectTools::new());
    assert_eq!(
        feature(&data, "agent-machines")["availableToolRefs"],
        json!(["machine.list", "machine.doctor", "machine.run"]),
    );
}

#[test]
fn desktop_specific_requests_and_unavailable_schedules_remain_distinct() {
    for (query, expected) in [
        ("paired desktops", "computer.targets"),
        ("which machines can you access over SSH", "network.machines"),
        ("Find installed skills", "skills.search"),
    ] {
        let data = catalog(json!({"query":query}), &[], json!({}), DirectTools::new());
        assert_eq!(data["matches"][0]["name"], expected, "{query}");
    }
    let jobs = catalog(
        json!({"query":"show my scheduled jobs"}),
        &[],
        json!({}),
        DirectTools::new(),
    );
    assert_eq!(jobs["recommendations"][0]["pageId"], "jobs");
    assert_eq!(jobs["recommendations"][0]["availability"], "restricted");
    assert_eq!(jobs["matches"], json!([]));
}

#[test]
fn unavailable_actions_stay_out_of_recommendations_and_matches() {
    for (disabled, context) in [
        (vec![MACHINES], json!({})),
        (vec![], json!({"handoffToolScope":["skills.search"]})),
    ] {
        let data = catalog(
            json!({"query":"my machines over SSH"}),
            &disabled,
            context,
            DirectTools::new(),
        );
        let result = &data["recommendations"][0];
        assert_eq!(result["pageId"], "network");
        assert_eq!(result["availability"], "restricted");
        assert_eq!(result["toolAvailability"], "unavailable");
        assert_eq!(result["availableToolRefs"], json!([]));
        assert_eq!(data["matches"], json!([]));
    }
}

#[test]
fn direct_bindings_follow_scope_and_only_real_registry_entries_offer_schemas() {
    let chat = json!({"pageId":"chat"});
    let ordinary = catalog(chat.clone(), &[], json!({}), DirectTools::new());
    assert_eq!(
        feature(&ordinary, "workspace")["availableToolRefs"],
        json!(["terminal.run"])
    );
    let direct = DirectTools::from([
        ("jait.terminal".into(), "jait_core"),
        ("loop.status".into(), "jait_core"),
    ]);
    let data = catalog(chat.clone(), &[], json!({}), direct.clone());
    let workspace = feature(&data, "workspace");
    assert_eq!(workspace["directTools"]["jait.terminal"], "jait_core");
    assert_eq!(workspace["toolAvailability"], "partial");
    assert_eq!(
        feature(&data, "goal_loop")["availableToolRefs"],
        json!(["loop.status"])
    );
    assert!(
        data["matches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| !direct.contains_key(tool["name"].as_str().unwrap()))
    );
    let restricted = catalog(
        chat,
        &[],
        json!({"handoffToolScope":["loop.status"]}),
        direct,
    );
    assert!(feature(&restricted, "workspace")["directTools"].is_null());
    assert_eq!(
        feature(&restricted, "workspace")["availability"],
        "restricted"
    );
}
