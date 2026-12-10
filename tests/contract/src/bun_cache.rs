use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn transpiler_cache(root: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let mut path = root
        .canonicalize()
        .context("resolve reference source root")?;
    for component in [".jait", "artifacts", "contract-bun-cache"] {
        path.push(component);
        #[cfg(unix)]
        let created = fs::DirBuilder::new().mode(0o700).create(&path);
        #[cfg(not(unix))]
        let created = fs::create_dir(&path);
        if let Err(error) = created
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(error).context("create reference transpiler cache");
        }
        ensure!(
            fs::symlink_metadata(&path)
                .context("inspect reference transpiler cache")?
                .is_dir(),
            "reference transpiler cache must use a physical directory: {}",
            path.display()
        );
    }
    #[cfg(unix)]
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
        .context("restrict reference transpiler cache")?;
    Ok(path)
}
