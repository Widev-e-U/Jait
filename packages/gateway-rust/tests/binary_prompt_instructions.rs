use jait_gateway::prompts::GlobalInstructions;
use std::{fs, path::Path};

#[test]
fn owner_instruction_file_keeps_a_bounded_prefix_and_reloads_the_selected_path() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("owner-instructions-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let source = GlobalInstructions {
        soul_path: Some("~/selected.md".into()),
        legacy_path: None,
        state_directory: dir.clone(),
        home: dir.clone(),
        cwd: dir.clone(),
    };
    fs::write(dir.join("SOUL.md"), "must not fall back").unwrap();
    let file = dir.join("selected.md");
    fs::write(&file, "a".repeat(4 * 1024 * 1024)).unwrap();
    let text = source.load().unwrap().0;
    assert_eq!(
        text,
        ("a".repeat(12_000) + "\n\n[truncated]")
            .encode_utf16()
            .collect::<Vec<_>>()
    );
    assert!(text.capacity() <= 2 * text.len());

    // A replacement may have a long whitespace tail without being truncated.
    let replacement = format!("{}🌏ok{}", " ".repeat(8191), "\u{3000}".repeat(40_000));
    fs::write(&file, replacement).unwrap();
    assert_eq!(
        source.load().unwrap().0,
        "🌏ok".encode_utf16().collect::<Vec<_>>()
    );
    fs::remove_file(file).unwrap();
    assert!(source.load().is_none());
    fs::remove_file(dir.join("SOUL.md")).unwrap();
    fs::remove_dir(dir).unwrap();
}
