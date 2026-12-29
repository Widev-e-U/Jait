//! Offline inventory for a single npm package selected by the local CLI caller.
use std::{
    io::{self, Read, Write},
    path::Path,
};

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::security::scoped_file::ScopedFileRoot;

const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
const LOCKFILES: [&str; 2] = ["npm-shrinkwrap.json", "package-lock.json"];
const SECTIONS: [(&str, &str); 3] = [
    ("dependencies", "prod"),
    ("devDependencies", "dev"),
    ("optionalDependencies", "optional"),
];

#[derive(Serialize)]
struct Dependency<'a> {
    ecosystem: &'static str,
    manifest: &'static str,
    lockfile: Option<&'static str>,
    name: &'a str,
    kind: &'static str,
    req: &'a str,
    locked: Option<&'a str>,
    exact: bool,
}

#[derive(Serialize)]
struct Inventory<'a> {
    lockfiles: Vec<&'static str>,
    direct: Vec<Dependency<'a>>,
}

fn read_object(scope: &ScopedFileRoot, name: &str) -> io::Result<Option<Map<String, Value>>> {
    let file = match scope.open_regular(Path::new(name)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io::Error::new(error.kind(), format!("{name}: {error}"))),
    };
    let mut bytes = Vec::new();
    file.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name}: input exceeds 4 MiB"),
        ));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {error}")))
}

fn load_lock(scope: &ScopedFileRoot) -> io::Result<Option<(&'static str, Map<String, Value>)>> {
    for name in LOCKFILES {
        if let Some(lock) = read_object(scope, name)? {
            if !lock.get("packages").is_some_and(Value::is_object)
                && !lock.get("dependencies").is_some_and(Value::is_object)
                && lock.get("lockfileVersion").and_then(Value::as_u64) != Some(1)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{name}: expected an npm lockfile"),
                ));
            }
            return Ok(Some((name, lock)));
        }
    }
    Ok(None)
}

pub fn write_inventory(root: &Path, mut output: impl Write) -> io::Result<()> {
    let scope = ScopedFileRoot::open_canonical(root)?;
    let manifest = read_object(&scope, "package.json")?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "package.json is missing"))?;
    let lock = load_lock(&scope)?;
    let lockfile = lock.as_ref().map(|(name, _)| *name);
    let npm_alias =
        Regex::new(r"^npm:((?:@[^/]+/)?[^@]+)@(.+)$").expect("constant npm alias pattern");
    let non_registry =
        Regex::new(r"^(?:(?:workspace|file|link|portal|git|github|https?):|git\+)|/")
            .expect("constant dependency reference pattern");
    let version = Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+").expect("constant lock version pattern");
    let exact = Regex::new(r"^=?[0-9]+\.[0-9]+\.[0-9]+(?:-[\w.]+)?$")
        .expect("constant exact version pattern");
    let mut direct = Vec::new();
    for (section, kind) in SECTIONS {
        let Some(dependencies) = manifest.get(section).and_then(Value::as_object) else {
            continue;
        };
        for (alias, spec) in dependencies {
            let Some(spec) = spec.as_str() else { continue };
            let (mut name, req) = if let Some(parts) = npm_alias.captures(spec) {
                (
                    parts.get(1).unwrap().as_str(),
                    parts.get(2).unwrap().as_str(),
                )
            } else if non_registry.is_match(spec) {
                continue;
            } else {
                (alias.as_str(), spec)
            };
            let resolved = lock
                .as_ref()
                .and_then(
                    |(_, data)| match data.get("packages").and_then(Value::as_object) {
                        Some(packages) => packages.get(&format!("node_modules/{alias}")),
                        None => data.get("dependencies")?.get(alias),
                    },
                )
                .filter(|entry| entry["link"] != true);
            let locked = resolved
                .and_then(|entry| entry["version"].as_str())
                .filter(|value| version.is_match(value));
            if let Some(resolved_name) = resolved
                .filter(|_| locked.is_some())
                .and_then(|entry| entry["name"].as_str())
            {
                name = resolved_name;
            }
            direct.push(Dependency {
                ecosystem: "npm",
                manifest: "package.json",
                lockfile,
                name,
                kind,
                req,
                locked,
                exact: exact.is_match(req),
            });
        }
    }
    let inventory = Inventory {
        lockfiles: lockfile.into_iter().collect(),
        direct,
    };
    serde_json::to_writer(&mut output, &inventory)?;
    writeln!(output)
}
