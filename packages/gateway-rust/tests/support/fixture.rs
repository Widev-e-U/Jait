//! Process and directory ownership for isolated binary tests.
#[path = "gateway.rs"]
mod process;
use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
};

pub(super) struct Gateway {
    child: Child,
    pub(super) directory: PathBuf,
    pub(super) base: String,
}

impl Gateway {
    pub(super) fn launch(
        name: &str,
        secret: &str,
        configure: impl FnOnce(&Path, &mut Command),
    ) -> Self {
        let directory = process::directory(name);
        let (child, base) =
            process::launch(&directory, secret, |command| configure(&directory, command));
        Self {
            child,
            directory,
            base,
        }
    }

    // Only the persistence suites restart an unconfigured process on the same database.
    #[allow(dead_code)]
    pub(super) fn restart(&mut self, secret: &str) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = process::launch(&self.directory, secret, |_| {});
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
