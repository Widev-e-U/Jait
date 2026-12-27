//! Native entrypoint for `packages/gateway/scripts/bundle-messenger-runtime.mjs`.
//!
//! The reference script derives its package root from its own module URL and
//! spawns `bun` with inherited stdio. Native runs accept the same absolute root
//! convention as the other package-script ports, defaulting to the gateway
//! package that contained this crate at build time.
use jait_gateway_build_tools::packaging::bundle_messenger_runtime::bundle_messenger_runtime;
use std::{env, fs, path::PathBuf, process};

fn gateway_package_root(configured: Option<std::ffi::OsString>) -> Result<PathBuf, &'static str> {
    let candidate = match configured {
        Some(root) => {
            let root = PathBuf::from(root);
            if !root.is_absolute() {
                return Err("JAIT_GATEWAY_PACKAGE_ROOT must be an absolute path");
            }
            root
        }
        None => jait_gateway_build_tools::gateway_workspace_root()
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

fn main() {
    let root = match gateway_package_root(env::var_os("JAIT_GATEWAY_PACKAGE_ROOT")) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("{error}");
            process::exit(1);
        }
    };
    match bundle_messenger_runtime(&root) {
        Ok(code) => process::exit(code),
        Err(error) => {
            eprintln!("{error}");
            process::exit(1);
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
