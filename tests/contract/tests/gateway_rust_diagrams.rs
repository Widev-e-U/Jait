#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::security::path_guard::{PathGuard, PathTraversalError};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn work() -> PathBuf {
    let p = root()
        .join(".jait/artifacts/disposable")
        .join(format!("gateway-diagrams-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&p).unwrap();
    p
}
fn reference(dir: &Path, call: Value) -> Value {
    internal_driver::call(&root(), dir, json!({"version":1,"calls":[call]}), &|| false).unwrap()[0]
        .clone()
}
fn paths(dir: &Path, project: &Path, steps: Value, denied: Vec<String>, symlinks: bool) {
    let expected = reference(
        dir,
        json!({"op":"nativediagrams.paths","root":project,"steps":steps,"denied":denied,"checkSymlinks":symlinks}),
    );
    let guard = PathGuard::new(project, &denied, symlinks).unwrap();
    let results:Vec<_>=steps.as_array().unwrap().iter().map(|s|{
        let target=s["target"].as_str().unwrap();
        let value=if s["canonical"]==true{guard.validate_canonical_path(target,s["allowMissing"]==true)}else if s["symlink"]==true{guard.validate_with_symlink_check(target)}else{guard.validate(target)};
        match value {
            Ok(path)=>json!({"path":path,"allowed":guard.is_allowed(target),"root":guard.project_root()}),
            Err(e)=>if let Some(e)=e.downcast_ref::<PathTraversalError>() {
                json!({"error":e.message,"name":"PathTraversalError","code":PathTraversalError::CODE,"path":e.path,"boundary":e.boundary,"allowed":guard.is_allowed(target)})
            }else{json!({"error":true})}
        }
    }).collect();
    assert_eq!(json!(results), expected);
}
#[test]
fn path_normalization_boundary_null_precedence_denied_case_and_relative_roots() {
    let dir = work();
    let project = dir.join("root");
    fs::create_dir_all(&project).unwrap();
    let targets = vec![
        "",
        ".",
        "./file",
        "foo/../file",
        "foo//bar",
        "../root/file",
        "../other/file",
        "..",
        "../../../../../../etc/passwd",
        "a\0b",
        "../\0",
        ".ssh",
        ".SSH/id",
        ".ssh-other",
        "nested/.ssh/id",
        "custom/private",
        "custom/private-other",
        "C:\\Windows/system.ini",
        "\\windows",
        "/etc/passwd",
        "/usr/bin/x",
    ];
    let steps: Vec<_> = targets
        .iter()
        .map(|target| json!({"target":target}))
        .chain([
            json!({"target":project.join("absolute")}),
            json!({"target":dir.join("root-other/file")}),
        ])
        .collect();
    paths(
        &dir,
        &project,
        json!(steps),
        vec!["custom/private".into()],
        true,
    );
    // The native guard compares path components. The TypeScript guard rejects
    // even a contained basename with a leading pair of dots.
    let guard = PathGuard::new(&project, &[], true).unwrap();
    assert_eq!(
        guard.validate_with_symlink_check("..hidden").unwrap(),
        project.join("..hidden")
    );
    let reference = reference(
        &dir,
        json!({"op":"nativediagrams.paths","root":project,"steps":[{"target":"..hidden"}],"denied":[],"checkSymlinks":true}),
    );
    assert_eq!(reference[0]["name"], "PathTraversalError");
    assert_eq!(reference[0]["allowed"], false);

    paths(
        &dir,
        &root().join(".jait/artifacts/../artifacts"),
        json!([{"target":"."},{"target":"missing"},{"target":"../outside"}]),
        vec![],
        false,
    );
}
#[cfg(unix)]
#[test]
fn final_symlink_checks_internal_external_dangling_loops_and_disabled_checks() {
    use std::os::unix::fs::symlink;
    let dir = work();
    let project = dir.join("root");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("inside"), "in").unwrap();
    fs::write(dir.join("outside"), "out").unwrap();
    symlink("inside", project.join("internal")).unwrap();
    symlink("../outside", project.join("external")).unwrap();
    symlink("missing", project.join("dangling")).unwrap();
    symlink("loop", project.join("loop")).unwrap();
    fs::create_dir_all(dir.join("outside-dir")).unwrap();
    fs::write(dir.join("outside-dir/file"), "out").unwrap();
    symlink("../outside-dir", project.join("parent")).unwrap();
    let steps = json!([{"target":"internal","symlink":true},{"target":"external","symlink":true},{"target":"external"},{"target":"dangling","symlink":true},{"target":"loop","symlink":true},{"target":"missing","symlink":true},{"target":"parent/file","symlink":true}]);
    paths(&dir, &project, steps.clone(), vec![], true);
    paths(&dir, &project, steps, vec![], false);
}

#[cfg(unix)]
#[test]
fn canonical_paths_require_existing_trusted_roots_and_unaliased_ancestors() {
    use std::os::unix::fs::symlink;
    let dir = work();
    let project = dir.join("root");
    fs::create_dir_all(project.join("inside")).unwrap();
    fs::write(project.join("inside/file"), "data").unwrap();
    symlink("inside", project.join("alias")).unwrap();
    symlink("missing", project.join("dangling")).unwrap();
    symlink("../other", project.join("escape")).unwrap();
    fs::create_dir_all(dir.join("other")).unwrap();
    let steps = json!([
        {"canonical":true,"target":"."},
        {"canonical":true,"target":"inside/file"},
        {"canonical":true,"target":"inside/new/deep/file","allowMissing":true},
        {"canonical":true,"target":"inside/new/deep/file"},
        {"canonical":true,"target":"inside/file/child","allowMissing":true},
        {"canonical":true,"target":"alias/file"},
        {"canonical":true,"target":"alias/new","allowMissing":true},
        {"canonical":true,"target":"dangling","allowMissing":true},
        {"canonical":true,"target":"escape/new","allowMissing":true},
        {"canonical":true,"target":"../other"},
        {"canonical":true,"target":".ssh/new","allowMissing":true}
    ]);
    for check in [true, false] {
        paths(&dir, &project, steps.clone(), vec![], check);
    }
    assert!(!project.join("inside/new").exists());
    fs::rename(&project, dir.join("moved")).unwrap();
    symlink("moved", &project).unwrap();
    paths(
        &dir,
        &project,
        json!([{"canonical":true,"target":"."},{"canonical":true,"target":"inside/new","allowMissing":true}]),
        vec![],
        true,
    );
}

#[test]
fn diagram_tool_metadata_and_utf16_input_boundaries() {
    use jait_gateway::tools::diagrams::{metadata, render_diagram};
    let dir = work();
    assert_eq!(
        *metadata(),
        reference(&dir, json!({"op":"nativediagrams.metadata"}))
    );
    let mut values = vec![
        json!({}),
        json!({"diagram":null}),
        json!({"diagram":false}),
        json!({"diagram":0}),
        json!({"diagram":[]}),
        json!({"diagram":" "}),
        json!({"diagram":"  graph TD; A-->B \n"}),
        json!({"diagram":"graph LR","title":""}),
        json!({"diagram":"graph LR","title":null}),
        json!({"diagram":"graph LR","title":200}),
        json!({"diagram":"graph LR","title":"\u{feff} Name \n"}),
    ];
    for length in [19999, 20000, 20001] {
        values.push(json!({"diagram":"x".repeat(length)}));
    }
    for length in [99, 100, 101] {
        values.push(json!({"diagram":"graph TD","title":"😀".repeat(length)}));
    }
    for length in [9999, 10000, 10001] {
        values.push(json!({"diagram":"😀".repeat(length)}));
    }
    // Keep each reference request within the 64 KiB input ceiling.
    for chunk in values.chunks(1) {
        let expected = reference(&dir, json!({"op":"nativediagrams.render","values":chunk}));
        assert_eq!(
            json!(chunk.iter().map(render_diagram).collect::<Vec<_>>()),
            expected
        );
    }
}
