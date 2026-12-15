use std::collections::BTreeMap;
use std::time::SystemTime;

use tsrs_core::tspath;
use tsrs_vfs::{Entries, FS, FileInfo, FileMode};

/// A read-only view over `inner` where `overrides` replace or hide specific files in memory.
pub(crate) struct OverlayFs {
    inner: &'static dyn FS,
    case_sensitive: bool,
    /// Normalized absolute path (lowercased when case-insensitive) -> `Some(content)` or `None` (deleted).
    overrides: BTreeMap<String, Option<String>>,
    /// Relative filenames deleted in each normalized directory path (lowercased when case-insensitive).
    deleted_in_dir: BTreeMap<String, Vec<String>>,
}

impl OverlayFs {
    pub(crate) fn new(inner: &'static dyn FS, root: &str, overlay: &BTreeMap<String, Option<String>>) -> Self {
        let case_sensitive = inner.use_case_sensitive_file_names();
        let mut overrides = BTreeMap::new();
        let mut deleted_in_dir: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (rel, content) in overlay {
            let full = tspath::combine_paths(root, &[rel]);
            let key = key_of(&full, case_sensitive);
            if content.is_none()
                && let Some((dir, name)) = full.rsplit_once('/')
            {
                let dir_key = key_of(if dir.is_empty() { "/" } else { dir }, case_sensitive);
                deleted_in_dir.entry(dir_key).or_default().push(key_of(name, case_sensitive));
            }
            overrides.insert(key, content.clone());
        }
        Self { inner, case_sensitive, overrides, deleted_in_dir }
    }

    fn lookup(&self, path: &str) -> Option<&Option<String>> {
        self.overrides.get(&key_of(path, self.case_sensitive))
    }
}

fn key_of(path: &str, case_sensitive: bool) -> String {
    let normalized = tspath::normalize_path(path);
    if case_sensitive { normalized } else { normalized.to_ascii_lowercase() }
}

impl FS for OverlayFs {
    fn use_case_sensitive_file_names(&self) -> bool {
        self.case_sensitive
    }

    fn file_exists(&self, path: &str) -> bool {
        match self.lookup(path) {
            Some(Some(_)) => true,
            Some(None) => false,
            None => self.inner.file_exists(path),
        }
    }

    fn read_file(&self, path: &str) -> Option<String> {
        match self.lookup(path) {
            Some(content) => content.clone(),
            None => self.inner.read_file(path),
        }
    }

    fn write_file(&self, path: &str, data: &str) -> Result<(), String> {
        self.inner.write_file(path, data)
    }

    fn append_file(&self, path: &str, data: &str) -> Result<(), String> {
        self.inner.append_file(path, data)
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        self.inner.remove(path)
    }

    fn chtimes(&self, path: &str, a_time: SystemTime, m_time: SystemTime) -> Result<(), String> {
        self.inner.chtimes(path, a_time, m_time)
    }

    fn directory_exists(&self, path: &str) -> bool {
        self.inner.directory_exists(path)
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        let mut entries = self.inner.get_accessible_entries(path);
        if let Some(deleted) = self.deleted_in_dir.get(&key_of(path, self.case_sensitive)) {
            entries.files.retain(|name| !deleted.contains(&key_of(name, self.case_sensitive)));
        }
        entries
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        match self.lookup(path) {
            Some(None) => None,
            Some(Some(content)) => {
                let name = path.rsplit('/').next().unwrap_or(path).to_owned();
                let size = i64::try_from(content.len()).unwrap_or(i64::MAX);
                Some(FileInfo { name, size, mode: FileMode::empty(), mod_time: None })
            }
            None => self.inner.stat(path),
        }
    }

    fn realpath(&self, path: &str) -> String {
        self.inner.realpath(path)
    }
}
