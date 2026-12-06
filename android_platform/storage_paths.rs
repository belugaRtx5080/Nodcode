// Android app-scoped storage resolver.
//
// Desktop projects keep their databases beside the project in
// `<project>/.nodcode/db/`. Android grants no such freedom: the app owns
// `/data/data/<package>/files/` for private state and the shared
// `/storage/emulated/0/NodCode/` tree for user-visible projects. This module
// centralizes that decision so every caller can keep using a project root.
use std::path::{Path, PathBuf};

/// Android application id used by the manifest and the JNI host.
pub const ANDROID_PACKAGE: &str = "dev.nodcode.app";

/// Resolved storage locations for one workspace.
#[derive(Clone, Debug)]
pub struct StoragePaths {
    /// Directory that stores user projects.
    pub projects_root: PathBuf,
    /// Private app-scoped directory for databases and settings.
    pub internal_root: PathBuf,
    /// User-visible shared directory.
    pub shared_root: PathBuf,
}

impl StoragePaths {
    /// Resolves every path for the given workspace root.
    pub fn resolve(project_root: &Path) -> Self {
        let internal_root = internal_root();
        let shared_root = shared_root();
        #[cfg(target_os = "android")]
        let projects_root = shared_root.join("projects");
        #[cfg(not(target_os = "android"))]
        let projects_root = project_root.to_path_buf();
        Self {
            projects_root,
            internal_root,
            shared_root,
        }
    }

    /// Directory that owns `code_history.db`, `browser_runtime.db` and
    /// `harness_usage.jsonl`.
    pub fn db_dir(&self, project_root: &Path) -> PathBuf {
        if cfg!(target_os = "android") {
            self.internal_root.join("db")
        } else {
            project_root.join(".nodcode").join("db")
        }
    }

    /// Persisted settings file for the active project.
    pub fn settings_file(&self, project_root: &Path) -> PathBuf {
        if cfg!(target_os = "android") {
            self.internal_root.join("settings.json")
        } else {
            project_root.join(".nodcode").join("settings.json")
        }
    }

    /// Creates the private and shared roots, ignoring read-only failures.
    pub fn ensure(&self) {
        let _ = std::fs::create_dir_all(&self.internal_root);
        let _ = std::fs::create_dir_all(&self.shared_root);
        let _ = std::fs::create_dir_all(&self.projects_root);
    }
}

#[cfg(target_os = "android")]
fn internal_root() -> PathBuf {
    if let Ok(home) = std::env::var("NODCODE_HOME") {
        return PathBuf::from(home);
    }
    let data = std::env::var("ANDROID_DATA").unwrap_or_else(|_| "/data".to_owned());
    PathBuf::from(data)
        .join("data")
        .join(ANDROID_PACKAGE)
        .join("files")
}

#[cfg(not(target_os = "android"))]
fn internal_root() -> PathBuf {
    std::env::var("NODCODE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("nodcode"))
}

#[cfg(target_os = "android")]
fn shared_root() -> PathBuf {
    if let Ok(shared) = std::env::var("NODCODE_SHARED_HOME") {
        return PathBuf::from(shared);
    }
    if let Ok(external) = std::env::var("EXTERNAL_STORAGE") {
        return PathBuf::from(external).join("NodCode");
    }
    PathBuf::from("/storage/emulated/0/NodCode")
}

#[cfg(not(target_os = "android"))]
fn shared_root() -> PathBuf {
    internal_root()
}
