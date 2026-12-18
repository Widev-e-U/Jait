fn main() {
    // Embed the same QuickJS-NG WASM as the gateway package. A standalone
    // build may supply the pinned asset without installing Node or Bun.
    use sha2::{Digest, Sha256};
    use std::{env, fs, path::PathBuf};
    println!("cargo:rustc-check-cfg=cfg(jait_code_mode)");
    println!("cargo:rerun-if-env-changed=JAIT_CODE_MODE_WASM");
    let configured = env::var_os("JAIT_CODE_MODE_WASM");
    let path = if let Some(path) = configured.as_ref() {
        PathBuf::from(path)
    } else {
        // Prefer the gateway dependency when it is installed locally. A
        // workspace with hoisted dependencies has the same pinned reactor.
        let local = PathBuf::from("../gateway/node_modules/quickjs-wasi/quickjs.wasm");
        let hoisted = PathBuf::from("../../node_modules/quickjs-wasi/quickjs.wasm");
        match fs::metadata(&local) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => hoisted,
            _ => local,
        }
    };
    println!("cargo:rerun-if-changed={}", path.display());
    let wasm = match fs::read(&path) {
        Ok(data) => {
            assert_eq!(
                format!("{:x}", Sha256::digest(&data)),
                "52d4a276b33757cf918207d05ac1ce02985cbf5415fdb735e67e93bcf826eb24",
                "expected the pinned quickjs-wasi 3.0.0 reactor"
            );
            println!("cargo:rustc-cfg=jait_code_mode");
            data
        }
        Err(err) if configured.is_none() && err.kind() == std::io::ErrorKind::NotFound => {
            println!("cargo:warning=QuickJS WASM missing. Code Mode unavailable in this build.");
            vec![]
        }
        Err(err) => panic!("could not read QuickJS WASM: {err}"),
    };
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("quickjs.wasm"),
        wasm,
    )
    .unwrap();
    // Keep the existing gateway package as the release version source of truth.
    let package = "../gateway/package.json";
    println!("cargo:rerun-if-changed={package}");
    let source = std::fs::read_to_string(package).expect("read gateway package.json");
    let metadata: serde_json::Value = serde_json::from_str(&source).expect("gateway package JSON");
    let version = metadata["version"]
        .as_str()
        .expect("gateway package version");
    println!("cargo:rustc-env=JAIT_GATEWAY_VERSION={version}");
}
