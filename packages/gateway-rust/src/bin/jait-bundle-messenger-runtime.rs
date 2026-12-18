//! Native entrypoint for `packages/gateway/scripts/bundle-messenger-runtime.mjs`.
//!
//! The reference script derives its package root from its own module URL and
//! spawns `bun` with inherited stdio. Native runs accept the same absolute root
//! convention as the other package-script ports, defaulting to the gateway
//! package that contained this crate at build time.
use jait_gateway::packaging::bundle_messenger_runtime::bundle_messenger_runtime;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

fn gateway_package_root(configured: Option<std::ffi::OsString>) -> Result<PathBuf, &'static str> {
    let candidate = match configured {
        Some(root) => {
            let root = PathBuf::from(root);
            if !root.is_absolute() {
                return Err("JAIT_GATEWAY_PACKAGE_ROOT must be an absolute path");
            }
            root
        }
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../gateway")
            .to_path_buf(),
    };
    let root = fs::canonicalize(candidate).map_err(|_| "gateway package root is not accessible")?;
    if !root
        .join("src/services/messenger-matrix-runtime.ts")
        .is_file()
    {
        return Err("gateway package is missing the messenger runtime source");
    }
    Ok(root)
}

fn main() -> ExitCode {
    let root = match gateway_package_root(env::var_os("JAIT_GATEWAY_PACKAGE_ROOT")) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    match bundle_messenger_runtime(&root) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_gateway_root_must_be_absolute() {
        assert!(gateway_package_root(Some("relative".into())).is_err());
    }
}
