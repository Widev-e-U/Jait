use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::{Arc, Mutex},
};

use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_WRITE_DATA,
    READ_CONTROL,
};

use crate::security::{
    path_guard::PathGuard,
    project_source_restrictions::ProjectSourceRestrictions,
    windows_file::{
        ChildCreation, ChildKind, delete_on_close, directory_path, ensure_private_writes,
        file_information, open_child, open_directory_chain, rename_new, require_persistent_acl,
        user_descriptor, visit_directory_entries,
    },
};

const DIRECTORY_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL;

struct PinnedDirectory {
    file: File,
    enumeration: Mutex<()>,
    parent: Option<Arc<PinnedDirectory>>,
}

pub(crate) struct Directory(Arc<PinnedDirectory>);

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Skill root must be absolute",
            ));
        }
        let guard = PathGuard::new(path, &[], true)?;
        guard
            .validate(".")
            .map_err(|error| io::Error::other(error.to_string()))?;
        let mut parent = None;
        for file in open_directory_chain(path, DIRECTORY_ACCESS)? {
            parent = Some(Self::pin(file, parent).0);
        }
        Ok(Self(parent.expect("volume is open")))
    }

    fn pin(file: File, parent: Option<Arc<PinnedDirectory>>) -> Self {
        Self(Arc::new(PinnedDirectory {
            file,
            enumeration: Mutex::new(()),
            parent: parent,
        }))
    }

    pub fn identity(&self) -> io::Result<(u64, u64)> {
        let info = file_information(&self.0.file)?;
        let file_id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Ok((u64::from(info.dwVolumeSerialNumber), file_id))
    }

    pub fn same_as(&self, other: &Self) -> io::Result<bool> {
        Ok(self.identity()? == other.identity()?)
    }

    pub fn ensure_owned(&self) -> io::Result<()> {
        require_persistent_acl(&self.0.file)?;
        ensure_private_writes(&self.0.file)
    }

    fn open_child(&self, child: &str, access: u32, kind: ChildKind) -> io::Result<File> {
        open_child(
            &self.0.file,
            OsStr::new(child),
            access,
            kind,
            ChildCreation::Existing,
        )
    }

    pub fn child(&self, child: &str, create: bool) -> io::Result<Self> {
        let open = || self.open_child(child, DIRECTORY_ACCESS, ChildKind::Directory);
        let file = match open() {
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                match self.create_child(child) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => open()?,
                    result => return result,
                }
            }
            result => result?,
        };
        Ok(Self::pin(file, Some(Arc::clone(&self.0))))
    }

    pub fn create_child(&self, child: &str) -> io::Result<Self> {
        self.ensure_owned()?;
        let descriptor = user_descriptor()?;
        let file = open_child(
            &self.0.file,
            OsStr::new(child),
            DIRECTORY_ACCESS | DELETE,
            ChildKind::Directory,
            ChildCreation::New(Some(&descriptor)),
        )?;
        Ok(Self::pin(file, Some(Arc::clone(&self.0))))
    }

    fn entries(&self, limit: usize) -> io::Result<Vec<(String, bool)>> {
        let _enumeration = self
            .0
            .enumeration
            .lock()
            .map_err(|_| io::Error::other("Skill directory enumeration lock is poisoned"))?;
        let mut entries = Vec::new();
        visit_directory_entries(&self.0.file, |name, directory| {
            if entries.len() >= limit {
                return Err(io::Error::other("Skill directory entry budget exceeded"));
            }
            let name = String::from_utf16(name).map_err(io::Error::other)?;
            entries.push((name, directory));
            Ok(())
        })?;
        entries.sort();
        Ok(entries)
    }

    pub fn names(&self, limit: usize) -> io::Result<Vec<String>> {
        Ok(self
            .entries(limit)?
            .into_iter()
            .map(|(name, _)| name)
            .collect())
    }

    pub(crate) fn check_source(
        &self,
        path: &Path,
        sources: &ProjectSourceRestrictions,
    ) -> io::Result<()> {
        sources.check_open_source(path, &self.0.file)
    }

    pub fn read(&self, child: &str, limit: usize) -> io::Result<Vec<u8>> {
        self.read_verified(child, limit, |_| Ok(()))
    }

    pub fn read_single_link(&self, child: &str, limit: usize) -> io::Result<Vec<u8>> {
        self.read_checked(child, limit, true, |_| Ok(()))
    }

    pub(crate) fn read_verified(
        &self,
        child: &str,
        limit: usize,
        verify: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        self.read_checked(child, limit, false, verify)
    }

    fn read_checked(
        &self,
        child: &str,
        limit: usize,
        single_link: bool,
        verify: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        let file = self.open_child(
            child,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES,
            ChildKind::File,
        )?;
        if !file.metadata()?.is_file()
            || (single_link && file_information(&file)?.nNumberOfLinks != 1)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid skill input file",
            ));
        }
        verify(&file)?;
        let mut bytes = Vec::new();
        file.take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::Error::other("Skill file byte budget exceeded"));
        }
        Ok(bytes)
    }

    pub fn write_new(&self, child: &str, bytes: &[u8]) -> io::Result<()> {
        self.ensure_owned()?;
        let descriptor = user_descriptor()?;
        let mut file = open_child(
            &self.0.file,
            OsStr::new(child),
            FILE_WRITE_DATA | DELETE,
            ChildKind::File,
            ChildCreation::New(Some(&descriptor)),
        )?;
        let result = file.write_all(bytes).and_then(|()| file.sync_all());
        if result.is_err() {
            let _ = delete_on_close(&file);
        }
        result
    }

    pub fn exists(&self, child: &str) -> io::Result<bool> {
        match self.open_child(child, FILE_READ_ATTRIBUTES, ChildKind::Any) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn rename(
        &self,
        from: &str,
        destination: &Self,
        to: &str,
        replace: bool,
    ) -> io::Result<()> {
        self.ensure_owned()?;
        destination.ensure_owned()?;
        if replace && destination.exists(to)? {
            return Err(replacement_unavailable());
        }
        let source = self.open_child(
            from,
            FILE_READ_ATTRIBUTES | READ_CONTROL | DELETE,
            ChildKind::Any,
        )?;
        ensure_private_writes(&source)?;
        let info = file_information(&source)?;
        if source.metadata()?.is_file() && info.nNumberOfLinks != 1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Skill publication needs a single-link file",
            ));
        }
        rename_new(&source, &destination.0.file, OsStr::new(to))
    }

    pub fn remove_file(&self, child: &str) -> io::Result<()> {
        self.ensure_owned()?;
        let file = self.open_child(child, FILE_READ_ATTRIBUTES | DELETE, ChildKind::File)?;
        delete_on_close(&file)
    }

    pub fn remove_tree(&self, child: &str, budget: &mut usize, depth: usize) -> io::Result<()> {
        self.ensure_owned()?;
        if depth > 20 {
            return Err(io::Error::other("Skill cleanup budget exceeded"));
        }
        consume_entry(budget)?;
        let file = self.open_child(child, DIRECTORY_ACCESS | DELETE, ChildKind::Directory)?;
        let directory = Self::pin(file, Some(Arc::clone(&self.0)));
        directory.ensure_owned()?;
        for (name, is_directory) in directory.entries(*budget)? {
            if is_directory {
                directory.remove_tree(&name, budget, depth + 1)?;
            } else {
                consume_entry(budget)?;
                directory.remove_file(&name)?;
            }
        }
        delete_on_close(&directory.0.file)
    }

    pub fn stage_replacement(&self, _: &str, _: &Self, _: &str, _: &[u8]) -> io::Result<()> {
        Err(replacement_unavailable())
    }

    pub fn publish_replacement(&self, _: &str, _: &Self, _: &str) -> io::Result<()> {
        Err(replacement_unavailable())
    }

    pub fn remove_empty_staging(&self, child: &str, staging: &Self) -> io::Result<()> {
        let path = directory_path(&staging.0.file)?;
        if !staging
            .0
            .parent
            .as_ref()
            .is_some_and(|parent| Arc::ptr_eq(parent, &self.0))
            || path.file_name() != Some(OsStr::new(child))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Skill staging directory changed",
            ));
        }
        staging.ensure_owned()?;
        delete_on_close(&staging.0.file)
    }

    pub fn sync(&self) -> io::Result<()> {
        self.0.file.sync_all()
    }
}

fn consume_entry(budget: &mut usize) -> io::Result<()> {
    *budget = budget
        .checked_sub(1)
        .ok_or_else(|| io::Error::other("Skill cleanup budget exceeded"))?;
    Ok(())
}

fn replacement_unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "Secure replacement of an existing skill file is unavailable on Windows",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_and_cleans_up_skills_without_overwriting_existing_entries() {
        let temporary = tempfile::tempdir().unwrap();
        let root = Directory::open(temporary.path()).unwrap();
        root.ensure_owned().unwrap();
        let stage = root.create_child("stage").unwrap();
        let nested = stage.create_child("resources").unwrap();
        nested.write_new("guide.txt", b"reference").unwrap();
        stage.write_new("SKILL.md", b"instructions").unwrap();
        assert!(stage.write_new("SKILL.md", b"different bytes").is_err());
        assert!(stage.read("SKILL.md", 3).is_err());
        assert!(stage.names(1).is_err());
        assert_eq!(stage.names(2).unwrap(), ["SKILL.md", "resources"]);
        drop(nested);
        drop(stage);
        root.rename("stage", &root, "installed", false).unwrap();
        let installed = root.child("installed", false).unwrap();
        assert_eq!(
            installed.read_single_link("SKILL.md", 20).unwrap(),
            b"instructions"
        );
        installed.write_new("draft", b"different bytes").unwrap();
        assert!(
            installed
                .rename("draft", &installed, "SKILL.md", true)
                .is_err()
        );
        assert!(
            installed
                .rename("draft", &installed, "SKILL.md", false)
                .is_err()
        );
        assert_eq!(installed.read("SKILL.md", 20).unwrap(), b"instructions");
        let original = installed.identity().unwrap();
        drop(installed);
        root.rename("installed", &root, "tombstone", false).unwrap();
        let moved = root.child("tombstone", false).unwrap();
        assert_eq!(moved.identity().unwrap(), original);
        drop(moved);
        root.remove_tree("tombstone", &mut 12, 0).unwrap();
        assert!(root.names(1).unwrap().is_empty());
    }

    #[test]
    fn refuses_ambiguous_names_and_hard_link_inputs() {
        let temporary = tempfile::tempdir().unwrap();
        let root = Directory::open(temporary.path()).unwrap();
        for name in ["SKILL.md:stream", "SKILL.md.", "../outside", "..\\outside"] {
            assert_eq!(
                root.write_new(name, b"ignored").unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        root.write_new("SKILL.md", b"readable").unwrap();
        std::fs::hard_link(
            temporary.path().join("SKILL.md"),
            temporary.path().join("alias.md"),
        )
        .unwrap();
        assert!(root.read_single_link("SKILL.md", 16).is_err());
        assert!(root.rename("alias.md", &root, "copied.md", false).is_err());
    }
}
