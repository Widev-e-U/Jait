//! Native entrypoint for `packages/gateway/scripts/package-desktop.mjs`.
//!
//! The reference script resolves the repository root from its own location and
//! copies the running Node executable into the staged desktop bundle. Native
//! runs use `JAIT_GATEWAY_PACKAGE_ROOT` when present; otherwise the checkout
//! containing this package at build time is the deterministic equivalent of
//! the reference's source-tree location. The host Node executable is located on
//! `PATH` because a native process is not itself a Node runtime.
use jait_gateway_build_tools::packaging::package_desktop::{PackageOptions, package_desktop};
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
        None => jait_gateway_build_tools::gateway_workspace_root()
            .join("../gateway")
            .to_path_buf(),
    };
    fs::canonicalize(&candidate).map_err(|_| "gateway package root is not accessible")
}

fn repository_root(gateway_package: &Path) -> Result<PathBuf, &'static str> {
    gateway_package
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or("gateway package is not inside a repository")
}

fn host_node() -> Result<PathBuf, &'static str> {
    let program = if cfg!(windows) { "node.exe" } else { "node" };
    let path = env::var_os("PATH").ok_or("PATH is not set; cannot locate host Node")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join(program);
        if candidate.is_file() {
            return fs::canonicalize(&candidate)
                .map_err(|_| "host Node executable is not accessible");
        }
    }
    Err("package-desktop needs a Node 22+ executable on PATH")
}

fn run() -> Result<String, String> {
    let gateway =
        gateway_package_root(env::var_os("JAIT_GATEWAY_PACKAGE_ROOT")).map_err(str::to_owned)?;
    let root = repository_root(&gateway).map_err(str::to_owned)?;
    let runtime_binary = host_node().map_err(str::to_owned)?;
    let mut options = PackageOptions::new(root);
    options.runtime_binary = Some(runtime_binary);
    let report = package_desktop(&options).map_err(|error| error.to_string())?;
    Ok(report.summary())
}

fn main() -> ExitCode {
    match run() {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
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
    fn repository_root_is_two_levels_above_gateway_package() {
        assert_eq!(
            repository_root(Path::new("/repo/packages/gateway")).unwrap(),
            PathBuf::from("/repo")
        );
        assert!(repository_root(Path::new("/")).is_err());
    }

    #[test]
    fn configured_gateway_root_must_be_absolute() {
        assert!(gateway_package_root(Some("relative".into())).is_err());
    }
}
