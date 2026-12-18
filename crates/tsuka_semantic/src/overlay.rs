use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use tsrs_core::tspath;
use tsrs_vfs::{Entries, FS, FileInfo, FileMode};

use crate::FileOverride;

const READ_ONLY_ERROR: &str = "overlay filesystem is read-only";

/// A read-only view over `inner` where `overrides` replace or hide specific files in memory.
pub(crate) struct OverlayFs {
    inner: &'static dyn FS,
    case_sensitive: bool,
    /// Canonical normalized absolute path -> replacement content or deletion marker.
    overrides: BTreeMap<String, FileOverride>,
    /// Canonical filenames deleted in each canonical directory path.
    deleted_in_dir: BTreeMap<String, BTreeSet<String>>,
    /// Canonical filename -> display filename added or replaced in each canonical directory path.
    added_in_dir: BTreeMap<String, BTreeMap<String, String>>,
    /// Canonical child name -> display name for virtual subdirectories needed to reach added files.
    added_subdirs_in_dir: BTreeMap<String, BTreeMap<String, String>>,
}

impl OverlayFs {
    pub(crate) fn new(inner: &'static dyn FS, root: &str, overlay: &BTreeMap<String, FileOverride>) -> Self {
        let mut fs = Self {
            inner,
            case_sensitive: inner.use_case_sensitive_file_names(),
            overrides: BTreeMap::new(),
            deleted_in_dir: BTreeMap::new(),
            added_in_dir: BTreeMap::new(),
            added_subdirs_in_dir: BTreeMap::new(),
        };
        for (rel, override_) in overlay {
            let full = tspath::combine_paths(root, &[rel]);
            fs.insert_override(&full, override_.clone());
        }
        fs
    }

    pub(crate) fn insert_override(&mut self, path: &str, override_: FileOverride) {
        let normalized = normalize_key_path(path);
        let key = tspath::get_canonical_file_name(&normalized, self.case_sensitive);
        if let Some((dir_norm, name)) = split_dir_and_name(&normalized) {
            let dir_key = tspath::get_canonical_file_name(dir_norm, self.case_sensitive);
            let name_key = tspath::get_canonical_file_name(name, self.case_sensitive);
            match &override_ {
                FileOverride::Delete => {
                    self.deleted_in_dir.entry(dir_key.clone()).or_default().insert(name_key.clone());
                    if let Some(added) = self.added_in_dir.get_mut(&dir_key) {
                        added.remove(&name_key);
                        if added.is_empty() {
                            self.added_in_dir.remove(&dir_key);
                        }
                    }
                }
                FileOverride::Replace(_) => {
                    if let Some(deleted) = self.deleted_in_dir.get_mut(&dir_key) {
                        deleted.remove(&name_key);
                        if deleted.is_empty() {
                            self.deleted_in_dir.remove(&dir_key);
                        }
                    }
                    self.added_in_dir.entry(dir_key).or_default().insert(name_key, name.to_owned());
                    self.register_virtual_ancestors(dir_norm);
                }
            }
        }
        self.overrides.insert(key, override_);
    }

    fn register_virtual_ancestors(&mut self, dir_norm: &str) {
        let mut cur = dir_norm;
        while !self.inner.directory_exists(cur) {
            let Some((parent_norm, child)) = split_dir_and_name(cur) else {
                break;
            };
            let parent_key = tspath::get_canonical_file_name(parent_norm, self.case_sensitive);
            let child_key = tspath::get_canonical_file_name(child, self.case_sensitive);
            self.added_subdirs_in_dir.entry(parent_key).or_default().insert(child_key, child.to_owned());
            if parent_norm == cur {
                break;
            }
            cur = parent_norm;
        }
    }

    fn lookup(&self, path: &str) -> Option<&FileOverride> {
        if self.overrides.is_empty() {
            return None;
        }
        if self.case_sensitive && is_normalized_posix(path) {
            return self.overrides.get(path);
        }
        self.overrides.get(&key_of(path, self.case_sensitive))
    }
}

fn split_dir_and_name(normalized: &str) -> Option<(&str, &str)> {
    let (dir, name) = normalized.rsplit_once('/')?;
    if name.is_empty() {
        return None;
    }
    let root_len = tspath::get_root_length(normalized);
    let dir_norm = if dir.is_empty() {
        "/"
    } else if dir.len() + 1 == root_len {
        normalized.get(..root_len)?
    } else {
        dir
    };
    Some((dir_norm, name))
}

fn is_normalized_posix(path: &str) -> bool {
    if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
        return false;
    }
    if path.len() > 1 && path.ends_with('/') {
        return false;
    }
    let Some(tail) = path.get(1..) else {
        return false;
    };
    !tail.contains("//") && tail.split('/').all(|seg| seg != "." && seg != "..")
}

fn normalize_key_path(path: &str) -> String {
    let mut normalized = tspath::normalize_path(path);
    let root_len = tspath::get_root_length(&normalized);
    while normalized.len() > root_len && normalized.ends_with('/') {
        normalized.pop();
    }
    normalized
}

fn key_of(path: &str, case_sensitive: bool) -> String {
    let normalized = normalize_key_path(path);
    tspath::get_canonical_file_name(&normalized, case_sensitive)
}

fn merge_entries(target: &mut Vec<String>, added: &BTreeMap<String, String>, case_sensitive: bool) {
    for (canon, name) in added {
        if !target.iter().any(|existing| tspath::get_canonical_file_name(existing, case_sensitive) == *canon) {
            target.push(name.clone());
        }
    }
}

impl FS for OverlayFs {
    fn use_case_sensitive_file_names(&self) -> bool {
        self.case_sensitive
    }

    fn file_exists(&self, path: &str) -> bool {
        match self.lookup(path) {
            Some(FileOverride::Replace(_)) => true,
            Some(FileOverride::Delete) => false,
            None => self.inner.file_exists(path),
        }
    }

    fn read_file(&self, path: &str) -> Option<String> {
        match self.lookup(path) {
            Some(FileOverride::Replace(content)) => Some(content.clone()),
            Some(FileOverride::Delete) => None,
            None => self.inner.read_file(path),
        }
    }

    fn write_file(&self, _path: &str, _data: &str) -> Result<(), String> {
        Err(READ_ONLY_ERROR.into())
    }

    fn append_file(&self, _path: &str, _data: &str) -> Result<(), String> {
        Err(READ_ONLY_ERROR.into())
    }

    fn remove(&self, _path: &str) -> Result<(), String> {
        Err(READ_ONLY_ERROR.into())
    }

    fn chtimes(&self, _path: &str, _a_time: SystemTime, _m_time: SystemTime) -> Result<(), String> {
        Err(READ_ONLY_ERROR.into())
    }

    fn directory_exists(&self, path: &str) -> bool {
        if self.inner.directory_exists(path) {
            return true;
        }
        let dir_key = key_of(path, self.case_sensitive);
        self.added_in_dir.contains_key(&dir_key) || self.added_subdirs_in_dir.contains_key(&dir_key)
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        let mut entries = self.inner.get_accessible_entries(path);
        let dir_key = key_of(path, self.case_sensitive);
        if let Some(deleted) = self.deleted_in_dir.get(&dir_key) {
            entries.files.retain(|name| !deleted.contains(&tspath::get_canonical_file_name(name, self.case_sensitive)));
        }
        if let Some(added) = self.added_in_dir.get(&dir_key) {
            merge_entries(&mut entries.files, added, self.case_sensitive);
        }
        if let Some(added_dirs) = self.added_subdirs_in_dir.get(&dir_key) {
            merge_entries(&mut entries.directories, added_dirs, self.case_sensitive);
        }
        entries
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        match self.lookup(path) {
            Some(FileOverride::Delete) => None,
            Some(FileOverride::Replace(content)) => {
                let normalized = normalize_key_path(path);
                let name = normalized.rsplit('/').next().unwrap_or(&normalized).to_owned();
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

#[cfg(test)]
mod tests {
    use super::*;

    struct MemFs {
        case_sensitive: bool,
        files: BTreeMap<String, String>,
        dirs: BTreeSet<String>,
    }

    impl MemFs {
        fn leaked(case_sensitive: bool, files: &[(&str, &str)]) -> &'static dyn FS {
            let mut file_map = BTreeMap::new();
            let mut dirs = BTreeSet::from(["/".to_owned()]);
            for &(path, content) in files {
                let norm = normalize_key_path(path);
                file_map.insert(norm.clone(), content.to_owned());
                let mut cur = norm.as_str();
                while let Some((parent, _)) = split_dir_and_name(cur) {
                    dirs.insert(parent.to_owned());
                    if parent == cur {
                        break;
                    }
                    cur = parent;
                }
            }
            Box::leak(Box::new(Self { case_sensitive, files: file_map, dirs }))
        }

        fn find_file(&self, path: &str) -> Option<(&String, &String)> {
            let needle = key_of(path, self.case_sensitive);
            self.files.iter().find(|(k, _)| key_of(k, self.case_sensitive) == needle)
        }
    }

    impl FS for MemFs {
        fn use_case_sensitive_file_names(&self) -> bool {
            self.case_sensitive
        }

        fn file_exists(&self, path: &str) -> bool {
            self.find_file(path).is_some()
        }

        fn read_file(&self, path: &str) -> Option<String> {
            self.find_file(path).map(|(_, v)| v.clone())
        }

        fn write_file(&self, _path: &str, _data: &str) -> Result<(), String> {
            Ok(())
        }

        fn append_file(&self, _path: &str, _data: &str) -> Result<(), String> {
            Ok(())
        }

        fn remove(&self, _path: &str) -> Result<(), String> {
            Ok(())
        }

        fn chtimes(&self, _path: &str, _a_time: SystemTime, _m_time: SystemTime) -> Result<(), String> {
            Ok(())
        }

        fn directory_exists(&self, path: &str) -> bool {
            let needle = key_of(path, self.case_sensitive);
            self.dirs.iter().any(|d| key_of(d, self.case_sensitive) == needle)
        }

        fn get_accessible_entries(&self, path: &str) -> Entries {
            let dir_key = key_of(path, self.case_sensitive);
            let mut files = Vec::new();
            let mut directories = Vec::new();
            for file in self.files.keys() {
                if let Some((parent, name)) = split_dir_and_name(file)
                    && key_of(parent, self.case_sensitive) == dir_key
                {
                    files.push(name.to_owned());
                }
            }
            for dir in &self.dirs {
                if let Some((parent, name)) = split_dir_and_name(dir)
                    && parent != dir
                    && key_of(parent, self.case_sensitive) == dir_key
                {
                    directories.push(name.to_owned());
                }
            }
            Entries { files, directories, symlinks: None }
        }

        fn stat(&self, path: &str) -> Option<FileInfo> {
            let (full, content) = self.find_file(path)?;
            let name = full.rsplit('/').next().unwrap_or(full).to_owned();
            let size = i64::try_from(content.len()).unwrap_or(i64::MAX);
            Some(FileInfo { name, size, mode: FileMode::empty(), mod_time: None })
        }

        fn realpath(&self, path: &str) -> String {
            path.to_owned()
        }
    }

    #[test]
    fn replaces_deletes_and_exposes_virtual_files_and_dirs() {
        let base = MemFs::leaked(true, &[("/repo/src/keep.ts", "keep"), ("/repo/src/drop.ts", "drop")]);
        let mut overrides = BTreeMap::new();
        overrides.insert("src/keep.ts".into(), FileOverride::Replace("replaced".into()));
        overrides.insert("src\\./drop.ts".into(), FileOverride::Delete);
        overrides.insert("src/new.ts".into(), FileOverride::Replace("added".into()));
        overrides.insert("virtual/nested/gen.ts".into(), FileOverride::Replace("gen".into()));

        let mut overlay = OverlayFs::new(base, "/repo", &overrides);
        overlay.insert_override("/repo/tsconfig.json", FileOverride::Replace("{}".into()));

        assert_eq!(overlay.read_file("/repo/src/keep.ts").as_deref(), Some("replaced"));
        assert!(!overlay.file_exists("/repo/src/drop.ts"));
        assert_eq!(overlay.read_file("/repo/src/drop.ts"), None);
        assert!(overlay.file_exists("/repo/src/new.ts"));
        assert_eq!(overlay.read_file("/repo/tsconfig.json").as_deref(), Some("{}"));

        let src_entries = overlay.get_accessible_entries("/repo/src");
        assert!(src_entries.files.contains(&"keep.ts".to_owned()));
        assert!(src_entries.files.contains(&"new.ts".to_owned()));
        assert!(!src_entries.files.contains(&"drop.ts".to_owned()));
        assert_eq!(src_entries.files.iter().filter(|f| f.as_str() == "keep.ts").count(), 1);

        assert!(overlay.directory_exists("/repo/virtual"));
        assert!(overlay.directory_exists("/repo/virtual/nested"));
        assert!(overlay.get_accessible_entries("/repo").directories.contains(&"virtual".to_owned()));
        assert!(overlay.get_accessible_entries("/repo/virtual").directories.contains(&"nested".to_owned()));
        assert!(overlay.get_accessible_entries("/repo/virtual/nested").files.contains(&"gen.ts".to_owned()));
    }

    #[test]
    fn case_insensitive_lookup_and_stat_normalize_paths() {
        let base = MemFs::leaked(false, &[("/Repo/Src/App.ts", "old"), ("/Repo/Src/Old.ts", "gone")]);
        let mut overrides = BTreeMap::new();
        overrides.insert("Src/App.ts".into(), FileOverride::Replace("hello!".into()));
        overrides.insert("Src/Old.ts".into(), FileOverride::Delete);

        let overlay = OverlayFs::new(base, "/Repo", &overrides);
        assert_eq!(overlay.read_file("/repo/src/app.ts").as_deref(), Some("hello!"));
        assert!(!overlay.file_exists("/repo/src/old.ts"));

        let info = overlay.stat(r"\repo\src\.\App.ts").unwrap();
        assert_eq!(info.name, "App.ts");
        assert_eq!(info.size, 6);
        assert!(overlay.stat("/repo/src/old.ts").is_none());

        let entries = overlay.get_accessible_entries("/repo/src/");
        assert!(!entries.files.iter().any(|f| f.eq_ignore_ascii_case("old.ts")));
        assert_eq!(entries.files.iter().filter(|f| f.eq_ignore_ascii_case("app.ts")).count(), 1);
    }

    #[test]
    fn mutation_methods_are_rejected_as_read_only() {
        let base = MemFs::leaked(true, &[("/repo/src/a.ts", "a")]);
        let overlay = OverlayFs::new(base, "/repo", &BTreeMap::new());
        assert_eq!(overlay.write_file("/repo/src/a.ts", "b").unwrap_err(), READ_ONLY_ERROR);
        assert_eq!(overlay.append_file("/repo/src/a.ts", "b").unwrap_err(), READ_ONLY_ERROR);
        assert_eq!(overlay.remove("/repo/src/a.ts").unwrap_err(), READ_ONLY_ERROR);
        assert_eq!(
            overlay.chtimes("/repo/src/a.ts", SystemTime::UNIX_EPOCH, SystemTime::UNIX_EPOCH).unwrap_err(),
            READ_ONLY_ERROR
        );
    }
}
