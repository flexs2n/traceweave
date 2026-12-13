//! `ccc-watch` — debounced working-tree drift watcher and optional background
//! auto-reindexer (Step 6 T2, TIS §7.6).
//!
//! Uses git HEAD + porcelain status via `ccc_service::index_current` so it works
//! identically on Windows, macOS, and Linux without holding OS directory handles
//! that block renames or cleanups.

use ccc_domain::CccError;
use ccc_service::{AppContext, EventBus, ServiceEvent};
use ccc_storage::RepositoryStore;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct WatchConfig {
    pub interval: Duration,
    pub auto_reindex: bool,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(2),
            auto_reindex: false,
        }
    }
}

/// Runs one drift-check sweep across all registered repositories, emitting
/// `ServiceEvent::IndexDrift` whenever a repository's `index_current` state
/// changes (or on first observation). Returns the number of drifted repos.
pub async fn watch_once(
    ctx: &AppContext,
    events: &EventBus,
    last_state: &mut HashMap<String, bool>,
    auto_reindex: bool,
) -> Result<usize, CccError> {
    let repos = ctx.store.list_repositories().await?;
    let mut drifted = 0usize;
    for repo in repos {
        let id = repo.repository_id.to_string();
        let current = ccc_service::index_current(&ctx.store, &repo)
            .await
            .unwrap_or(false);
        let prev = last_state.insert(id.clone(), current);
        if prev != Some(current) {
            events.publish(ServiceEvent::IndexDrift {
                repository_id: id.clone(),
                index_current: current,
                timestamp: ccc_domain::now_rfc3339(),
            });
        }
        if !current {
            drifted += 1;
            if auto_reindex {
                match ccc_service::index_repo_record(ctx, &repo, false, None, None).await {
                    Ok(_) => {
                        last_state.insert(id.clone(), true);
                        events.publish(ServiceEvent::IndexDrift {
                            repository_id: id,
                            index_current: true,
                            timestamp: ccc_domain::now_rfc3339(),
                        });
                    }
                    Err(e) => {
                        tracing::warn!(repo = %repo.repository_id, error = %e, "watch auto-reindex failed");
                    }
                }
            }
        }
    }
    Ok(drifted)
}

/// Spawns a background watcher loop onto the current Tokio runtime.
pub fn spawn_watcher(
    ctx: Arc<AppContext>,
    events: EventBus,
    cfg: WatchConfig,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_state = HashMap::new();
        let mut ticker = tokio::time::interval(cfg.interval);
        loop {
            ticker.tick().await;
            if let Err(e) = watch_once(&ctx, &events, &mut last_state, cfg.auto_reindex).await {
                tracing::warn!(error = %e, "watch sweep failed");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[tokio::test]
    async fn watch_once_detects_drift_and_emits_event() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let _ = ccc_config::write_default_config(&data_dir).unwrap();
        let ctx = AppContext::open(&data_dir).await.unwrap();

        let repo_dir = tmp.path().join("repo");
        std::fs::create_dir_all(repo_dir.join("src")).unwrap();
        std::fs::write(repo_dir.join("src/lib.rs"), "pub fn f() -> u8 { 1 }\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "t@e.com"],
            &["config", "user.name", "t"],
            &["add", "."],
            &["commit", "-q", "-m", "init"],
        ] {
            let st = Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(st.success());
        }

        ccc_service::repo_add(&ctx, &repo_dir, None).await.unwrap();
        ccc_service::index_repo(&ctx, Some(&repo_dir), false, None)
            .await
            .unwrap();

        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let mut state = HashMap::new();

        // Clean repo -> 0 drifted, emits index_current=true.
        assert_eq!(watch_once(&ctx, &bus, &mut state, false).await.unwrap(), 0);
        let ev = rx.try_recv().unwrap();
        assert!(matches!(
            ev,
            ServiceEvent::IndexDrift {
                index_current: true,
                ..
            }
        ));

        // Dirty file -> 1 drifted, emits index_current=false.
        std::fs::write(repo_dir.join("src/lib.rs"), "pub fn f() -> u8 { 2 }\n").unwrap();
        assert_eq!(watch_once(&ctx, &bus, &mut state, false).await.unwrap(), 1);
        let ev2 = rx.try_recv().unwrap();
        assert!(matches!(
            ev2,
            ServiceEvent::IndexDrift {
                index_current: false,
                ..
            }
        ));
    }
}
