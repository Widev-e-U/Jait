//! Bounded conversion for reviewed OpenAPI 3 GET operations.
#[cfg(test)]
use super::digest;
use super::{MAX_TOOLS, plain_template};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    openapi: String,
    info: Info,
    servers: [Server; 1],
    paths: Value,
    #[serde(default, deserialize_with = "present")]
    components: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    security: Option<Value>,
}

fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Info {
    title: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Path {
    get: Operation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Operation {
    operation_id: String,
    description: String,
    #[serde(default)]
    parameters: Vec<Value>,
    responses: Value,
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn matching_header_scheme(doc: &Document, header: &str) -> Option<()> {
    let components = doc.components.as_ref()?.as_object()?;
    let schemes = components.get("securitySchemes")?.as_object()?;
    let (name, scheme) = schemes.iter().next()?;
    let declared = scheme["name"].as_str()?;
    (components.len() == 1
        && schemes.len() == 1
        && identifier(name)
        && declared.eq_ignore_ascii_case(header)
        && *scheme == json!({"type":"apiKey","in":"header","name":declared})
        && doc.security.as_ref() == Some(&json!([{(name):[]}])))
    .then_some(())
}

fn operation_inputs(parameters: &[Value], local: bool, header: Option<&str>) -> Option<Value> {
    let mut inputs = json!({"type":"object","properties":{}});
    match (parameters, header) {
        ([], _) if header.is_none() || !local => {}
        ([parameter], Some(header)) if parameter["in"] == "header" => {
            let declared = parameter["name"].as_str()?;
            if !declared.eq_ignore_ascii_case(header)
                || *parameter
                    != json!({"name":declared,"in":"header","required":true,"schema":{"type":"string"}})
            {
                return None;
            }
            // Jait removes the vault-backed header from the SDK tool inputs.
            inputs["required"] = json!([]);
        }
        ([parameter], _) if !local => {
            let name = parameter["name"].as_str()?;
            if !identifier(name) || crate::tools::registry::utcp_input_field(name, false).1 {
                return None;
            }
            let mut expected = json!({
                "name": name, "in": "query", "schema": {"type": "string"}
            });
            let required = match parameter.get("required") {
                Some(Value::Bool(required)) => {
                    expected["required"] = json!(required);
                    *required
                }
                None => false,
                _ => return None,
            };
            let description = match parameter.get("description") {
                Some(value) => {
                    expected["description"] = value.clone();
                    value.as_str()?
                }
                None => "",
            };
            if *parameter != expected {
                return None;
            }
            inputs["properties"][name] = json!({"description":description, "type":"string"});
            if required {
                inputs["required"] = json!([name]);
            }
        }
        _ => return None,
    }
    Some(inputs)
}

pub(super) fn convert(
    body: &[u8],
    id: &str,
    activation_socket: Option<SocketAddr>,
    header_auth: Option<(&Value, &str)>,
) -> Option<Vec<Value>> {
    let doc: Document = serde_json::from_slice(body).ok()?;
    let title = doc.info.title.replace(' ', "_");
    let paths = doc.paths.as_object()?;
    let local = activation_socket.is_some();
    if doc.openapi != "3.0.0"
        || doc.info.version.is_empty()
        || !identifier(&title)
        || !identifier(id)
        || !(1..=MAX_TOOLS).contains(&paths.len())
        || (local && paths.len() != 1)
    {
        return None;
    }
    let base = &doc.servers[0].url;
    let origin = url::Url::parse(base).ok()?;
    let origin_allowed = match activation_socket {
        Some(SocketAddr::V4(socket)) => {
            *socket.ip() == Ipv4Addr::LOCALHOST
                && socket.port() >= 1024
                && *base == format!("http://{socket}")
        }
        Some(SocketAddr::V6(_)) => false,
        None => origin.scheme() == "https",
    };
    if !origin_allowed || origin.origin().ascii_serialization() != *base {
        return None;
    }
    let auth = match header_auth {
        Some((auth, discovery_url)) => {
            let header = auth["var_name"].as_str()?;
            matching_header_scheme(&doc, header)?;
            if url::Url::parse(discovery_url).ok()?.origin() != origin.origin() {
                return None;
            }
            Some((auth, header))
        }
        None if doc.components.is_none() && doc.security.is_none() => None,
        None => return None,
    };

    let mut names = HashSet::with_capacity(paths.len());
    paths
        .iter()
        .map(|(path, entry)| {
            let Path { get } = Path::deserialize(entry).ok()?;
            let response = get.responses["200"]["description"].as_str()?;
            if !identifier(path.strip_prefix('/')?)
                || !identifier(&get.operation_id)
                || get.responses != json!({"200":{"description":response}})
                || !names.insert(get.operation_id.clone())
            {
                return None;
            }
            let inputs = operation_inputs(&get.parameters, local, auth.map(|(_, header)| header))?;
            let mut template = json!({"name":title,"call_template_type":"http","http_method":"GET",
                "url":format!("{base}{path}")});
            if !plain_template(&template, local) {
                return None;
            }
            // The converter adds these constants from the supported SDK shape.
            template["content_type"] = json!("application/json");
            template["timeout"] = json!(30);
            if let Some((auth, _)) = auth {
                template["auth"] = auth.clone();
            }
            Some(
                json!({"name":format!("{id}.{}",get.operation_id),"description":get.description,
                "inputs":inputs,"outputs":{},"tags":[],"tool_call_template":template}),
            )
        })
        .collect()
}

#[test]
fn utcp_query_inputs_never_advertise_sensitive_keys() {
    for name in [
        "proxyAuthorization",
        "proxyauthorization",
        "scope_proxyauthorization",
        "api_key",
        "accessToken",
        "cookie",
        "clientSecret",
        "auth",
        "id_token",
        "jobId",
        "token_id",
        "region",
    ] {
        let parameter = json!({"name":name, "in":"query","schema":{"type":"string"}});
        let inputs = operation_inputs(&[parameter], false, None);
        assert_eq!(
            inputs.is_some(),
            matches!(name, "jobId" | "token_id" | "region"),
            "{name}"
        );
    }
}

#[test]
fn utcp_intake_openapi_get() {
    use super::{Discovery, Review};
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let config = json!({"id":"fixture","name":"Fixture","ownerId":"owner","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/manual"},
        "approvedToolDigest":fixture["digest"]});
    let mut slot = Discovery::new(&config).unwrap();
    let mut check = |doc: &Value| {
        let attempt = slot.begin("owner").unwrap();
        slot.finish(attempt, doc.to_string().as_bytes())
    };
    let doc = &fixture["document"];
    assert_eq!(check(doc), Review::DigestMatches);
    let mut without_parameters = doc.clone();
    without_parameters["paths"]["/ping"]["get"]
        .as_object_mut()
        .unwrap()
        .remove("parameters");
    assert_eq!(check(&without_parameters), Review::DigestMatches);

    let mut authenticated = without_parameters.clone();
    authenticated["components"] =
        json!({"securitySchemes":{"reviewKey":{"type":"apiKey","in":"header","name":"X-API-Key"}}});
    authenticated["security"] = json!([{"reviewKey":[]}]);
    let header = json!({"auth_type":"api_key","location":"header","var_name":"X-API-Key","api_key":"fixture"});
    let convert_authenticated = |doc: &Value| {
        convert(
            doc.to_string().as_bytes(),
            "fixture",
            None,
            Some((&header, "https://example.org/manual")),
        )
    };
    let scheme_only = convert_authenticated(&authenticated).unwrap();
    assert_eq!(
        scheme_only[0]["inputs"],
        json!({"type":"object","properties":{}})
    );
    authenticated["paths"]["/ping"]["get"]["parameters"] = json!([]);
    assert_eq!(convert_authenticated(&authenticated).unwrap(), scheme_only);

    authenticated["paths"]["/ping"]["get"]["parameters"] =
        json!([{"name":"X-API-Key","in":"header","required":true,"schema":{"type":"string"}}]);
    let declared_header = convert_authenticated(&authenticated).unwrap();
    assert_eq!(
        declared_header[0]["inputs"],
        json!({"type":"object","properties":{},"required":[]})
    );
    assert_ne!(
        digest(&declared_header).unwrap(),
        digest(&scheme_only).unwrap()
    );

    let mut custom_auth = header.clone();
    custom_auth["var_name"] = json!("X-Service-Key");
    let convert_custom = |doc: &Value| {
        convert(
            doc.to_string().as_bytes(),
            "fixture",
            None,
            Some((&custom_auth, "https://example.org/manual")),
        )
    };
    assert!(convert_custom(&authenticated).is_none());
    authenticated["components"]["securitySchemes"]["reviewKey"]["name"] = json!("x-service-key");
    assert!(convert_custom(&authenticated).is_none());
    authenticated["paths"]["/ping"]["get"]["parameters"][0]["name"] = json!("x-service-key");
    let tools = convert_custom(&authenticated).unwrap();
    assert_eq!(tools[0]["tool_call_template"]["auth"], custom_auth);
    assert_eq!(
        tools[0]["inputs"],
        json!({"type":"object","properties":{},"required":[]})
    );

    without_parameters["paths"]["/ping"]["get"]["parameters"] = Value::Null;
    assert_eq!(check(&without_parameters), Review::Invalid);
    let mut changed = doc.clone();
    changed["paths"]["/ping"]["get"]["description"] = json!("Updated service");
    assert_eq!(check(&changed), Review::NeedsReview);
    assert_eq!(
        convert(changed.to_string().as_bytes(), "fixture", None, None)
            .and_then(|tools| digest(&tools))
            .as_deref(),
        Some("19f2aa8af7cf022e1d50231ef3a3516d5d9d34d81670587986fe45dc03bfa9b1")
    );
    for key in ["security", "components", "tools", "headers"] {
        let mut bad = doc.clone();
        bad[key] = json!([]);
        assert_eq!(check(&bad), Review::Invalid);
    }
    for url in [
        "https://127.0.0.1",
        "http://example.org",
        "https://user@example.org",
        "https://example.org/?x=1",
    ] {
        let mut bad = doc.clone();
        bad["servers"][0]["url"] = json!(url);
        assert_eq!(check(&bad), Review::Invalid);
    }
    for (mut query, auth) in [
        (doc.clone(), None),
        (
            authenticated,
            Some((&custom_auth, "https://example.org/manual")),
        ),
    ] {
        query["paths"]["/ping"]["get"]["parameters"] = json!([
            {"name":"term", "in":"query", "required":true, "schema":{"type":"string"}}
        ]);
        let convert_query =
            |doc: &Value| convert(doc.to_string().as_bytes(), "fixture", None, auth);
        let tools = convert_query(&query).unwrap();
        assert_eq!(
            tools[0]["tool_call_template"].get("auth"),
            auth.map(|(auth, _)| auth)
        );
        let definition = super::tool_definition(&config, &tools[0]).unwrap();
        assert_eq!(
            definition["parameters"],
            json!({"type":"object", "properties":{"term":{"type":"string", "description":""}}, "required":["term"]})
        );
        query["paths"]["/ping"]["get"]["parameters"][0]["required"] = json!(false);
        let optional = convert_query(&query).unwrap();
        assert_eq!(
            optional[0]["inputs"],
            json!({"type":"object", "properties":{"term":{"type":"string", "description":""}}})
        );
        assert_ne!(digest(&tools).unwrap(), digest(&optional).unwrap());
        query["paths"]["/ping"]["get"]["parameters"][0]
            .as_object_mut()
            .unwrap()
            .remove("required");
        assert_eq!(convert_query(&query), Some(optional));
        query["paths"]["/ping"]["get"]["parameters"][0]["required"] = Value::Null;
        assert!(convert_query(&query).is_none());
        query["paths"]["/ping"]["get"]["parameters"][0]["required"] = json!(false);
        query["paths"]["/ping"]["get"]["parameters"][0]["name"] = json!("apiKey");
        assert!(convert_query(&query).is_none());
    }
    for key in ["security", "parameters", "requestBody", "summary"] {
        let mut bad = doc.clone();
        bad["paths"]["/ping"]["get"][key] = json!([{}]);
        assert_eq!(check(&bad), Review::Invalid);
    }
}

#[test]
fn utcp_intake_openapi_get_batch() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let mut doc = fixture["document"].clone();
    let ping = doc["paths"]["/ping"].clone();
    let mut status = ping.clone();
    status["get"]["operationId"] = json!("status");
    doc["paths"] = json!({"/status":status, "/ping":ping});
    let convert_public = |doc: &Value| convert(doc.to_string().as_bytes(), "fixture", None, None);
    let tools = convert_public(&doc).unwrap();
    assert_eq!(tools.len(), 2);
    for (name, path) in [("fixture.ping", "ping"), ("fixture.status", "status")] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(
            tool["tool_call_template"]["url"],
            format!("https://example.org/{path}")
        );
    }
    doc["paths"] = json!({"/ping":ping, "/status":status});
    assert_eq!(digest(&tools), digest(&convert_public(&doc).unwrap()));

    let mut unsupported = doc.clone();
    unsupported["paths"]["/status"]["post"] = status["get"].clone();
    assert!(convert_public(&unsupported).is_none());
    let mut duplicate = doc.clone();
    duplicate["paths"]["/status"]["get"]["operationId"] = json!("ping");
    assert!(convert_public(&duplicate).is_none());

    let header = json!({"auth_type":"api_key","api_key":"${JAIT_API_KEY}",
        "location":"header","var_name":"X-API-Key"});
    let mut authenticated = doc.clone();
    authenticated["components"] =
        json!({"securitySchemes":{"reviewKey":{"type":"apiKey","in":"header","name":"X-API-Key"}}});
    authenticated["security"] = json!([{"reviewKey":[]}]);
    let auth_tools = convert(
        authenticated.to_string().as_bytes(),
        "fixture",
        None,
        Some((&header, "https://example.org/manual")),
    )
    .unwrap();
    assert_eq!(auth_tools.len(), 2);
    assert!(
        auth_tools
            .iter()
            .all(|tool| tool["tool_call_template"]["auth"] == header)
    );
    assert!(
        convert(
            authenticated.to_string().as_bytes(),
            "fixture",
            None,
            Some((&header, "https://other.example/manual")),
        )
        .is_none()
    );

    let local_origin = json!("http://127.0.0.1:19876");
    let socket = "127.0.0.1:19876".parse().unwrap();
    doc["servers"][0]["url"] = local_origin.clone();
    assert!(convert(doc.to_string().as_bytes(), "fixture", Some(socket), None).is_none());
    authenticated["servers"][0]["url"] = local_origin;
    assert!(
        convert(
            authenticated.to_string().as_bytes(),
            "fixture",
            Some(socket),
            Some((&header, "http://127.0.0.1:19876/manual")),
        )
        .is_none()
    );

    doc["servers"][0]["url"] = json!("https://example.org");
    let paths: serde_json::Map<String, Value> = (0..=MAX_TOOLS)
        .map(|n| {
            let mut entry = ping.clone();
            entry["get"]["operationId"] = json!(format!("ping_{n}"));
            (format!("/ping_{n}"), entry)
        })
        .collect();
    doc["paths"] = Value::Object(paths);
    assert!(convert_public(&doc).is_none());
    doc["paths"]
        .as_object_mut()
        .unwrap()
        .shift_remove(&format!("/ping_{MAX_TOOLS}"));
    assert_eq!(convert_public(&doc).unwrap().len(), MAX_TOOLS);
}
