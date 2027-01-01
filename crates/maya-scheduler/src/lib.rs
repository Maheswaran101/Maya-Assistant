use maya_observer::{WorkEvent, WorkEventKind};
use maya_security::is_sensitive_path;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, watch};

/// Signals whether a path inside an approved folder should be ignored as noise.
pub fn should_ignore_path(path: &Path) -> bool {
    if is_sensitive_path(path) {
        return true;
    }
    let raw = path.to_string_lossy().replace('\\', "/");
    raw.contains("/node_modules/")
        || raw.contains("/target/")
        || raw.contains("/dist/")
        || raw.contains("/__pycache__/")
        || raw.contains("/.git/objects/")
        || raw.contains("/.git/index")
        || raw.ends_with(".tmp")
        || raw.ends_with(".swp")
}

/// Reads the current Git HEAD value from `<repo>/.git/HEAD` without spawning a shell.
pub fn read_git_head(repo_path: &Path) -> Option<String> {
    let head_file = repo_path.join(".git").join("HEAD");
    let raw = fs::read_to_string(head_file).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Tracks Git HEAD changes across explicitly approved repositories.
#[derive(Debug, Default)]
pub struct GitChangeTracker {
    last_heads: HashMap<PathBuf, String>,
}

impl GitChangeTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a `GitCommit` work event whenever a repo's HEAD changed since the last check.
    pub fn check_repo(&mut self, repo_path: &Path) -> Option<WorkEvent> {
        let current = read_git_head(repo_path)?;
        let prev = self.last_heads.insert(repo_path.to_path_buf(), current.clone());
        match prev {
            Some(old) if old != current => {
                let project = repo_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("project")
                    .to_string();
                Some(WorkEvent {
                    project,
                    kind: WorkEventKind::GitCommit,
                    path: Some(repo_path.to_string_lossy().into_owned()),
                    signature: "git_head_changed".to_string(),
                    detail: format!("Git HEAD changed: {old} -> {current}"),
                })
            }
            _ => None,
        }
    }
}

/// Handle controlling a running background intelligence session (start/stop via watch channel).
pub struct SchedulerHandle {
    running: bool,
    stop_tx: Option<watch::Sender<bool>>,
    watcher: Option<RecommendedWatcher>,
}

impl Default for SchedulerHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerHandle {
    pub fn new() -> Self {
        Self {
            running: false,
            stop_tx: None,
            watcher: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Starts the event-driven approved-folder watcher and returns a stop receiver for background tasks.
    pub fn start_folder_watcher(
        &mut self,
        approved_folders: &[PathBuf],
        event_tx: mpsc::UnboundedSender<WorkEvent>,
    ) -> Result<watch::Receiver<bool>, notify::Error> {
        self.stop();

        let (stop_tx, stop_rx) = watch::channel(false);
        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(event) = res {
                for path in event.paths {
                    if should_ignore_path(&path) {
                        continue;
                    }
                    let project = path
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("workspace")
                        .to_string();
                    let _ = event_tx.send(WorkEvent {
                        project,
                        kind: WorkEventKind::FileChanged,
                        path: Some(path.to_string_lossy().into_owned()),
                        signature: "file_changed".to_string(),
                        detail: format!("File event {:?}: {}", event.kind, path.display()),
                    });
                }
            }
        })?;

        for folder in approved_folders {
            if folder.exists() {
                watcher.watch(folder, RecursiveMode::Recursive)?;
            }
        }

        self.stop_tx = Some(stop_tx);
        self.watcher = Some(watcher);
        self.running = true;
        Ok(stop_rx)
    }

    /// Marks the scheduler active even when no approved folders are configured yet.
    pub fn mark_running(&mut self) -> watch::Receiver<bool> {
        self.stop();
        let (stop_tx, stop_rx) = watch::channel(false);
        self.stop_tx = Some(stop_tx);
        self.running = true;
        stop_rx
    }

    /// Cleanly stops the watcher and signals any background Tokio tasks to exit.
    pub fn stop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(true);
        }
        self.watcher = None;
        self.running = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_sensitive_and_build_artifact_paths() {
        assert!(should_ignore_path(Path::new("/repo/.env")));
        assert!(should_ignore_path(Path::new("/repo/target/debug/app")));
        assert!(should_ignore_path(Path::new("/repo/node_modules/x/index.js")));
        assert!(should_ignore_path(Path::new("/repo/.git/objects/aa/bb")));
        assert!(!should_ignore_path(Path::new("/repo/src/main.rs")));
    }

    #[test]
    fn detects_git_head_change() {
        let dir = std::env::temp_dir().join("maya_scheduler_git_test");
        let git_dir = dir.join(".git");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let mut tracker = GitChangeTracker::new();
        assert!(tracker.check_repo(&dir).is_none());
        assert!(tracker.check_repo(&dir).is_none());

        fs::write(git_dir.join("HEAD"), "ref: refs/heads/feature-maya\n").unwrap();
        let evt = tracker.check_repo(&dir).unwrap();
        assert_eq!(evt.kind, WorkEventKind::GitCommit);
        assert!(evt.detail.contains("feature-maya"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scheduler_handle_starts_and_stops_cleanly() {
        let mut handle = SchedulerHandle::new();
        assert!(!handle.is_running());
        let rx = handle.mark_running();
        assert!(handle.is_running());
        assert!(!*rx.borrow());

        handle.stop();
        assert!(!handle.is_running());
        assert!(*rx.borrow());
    }
}
