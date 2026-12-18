use super::{
    Cancellation, Event, HashSet, PathBuf, PreviewItem, Result, SyncPolicy, SyncUpdate, Worker,
    canonical_key, ensure, logging, mpsc, thread,
};
use crate::git::SyncPreview;

impl Worker {
    pub(super) fn handle_preview(
        &mut self,
        operation: Cancellation,
        mut ids: Vec<u64>,
        completed: &mpsc::SyncSender<SyncUpdate>,
    ) -> Result<()> {
        ensure!(
            ids.iter().all(|id| self
                .config
                .repositories
                .iter()
                .any(|repository| repository.id == *id)),
            "selected repository is no longer registered"
        );
        if ids.is_empty() {
            ids = self
                .config
                .repositories
                .iter()
                .map(|repository| repository.id)
                .collect();
        }
        self.emit(Event::PreviewStarted {
            operation: operation.clone(),
            count: ids.len(),
        });
        let order = ids.clone();
        let mut blocked = Vec::new();
        let mut work = Vec::new();
        let active_directories: HashSet<_> = self
            .active
            .values()
            .map(|active| active.common_directory.clone())
            .collect();
        let queued_directories: HashSet<_> = self
            .queued
            .iter()
            .filter_map(|(id, _)| {
                self.config
                    .repositories
                    .iter()
                    .find(|repository| repository.id == *id)
            })
            .map(|repository| {
                self.git
                    .common_directory(&repository.path, &self.shutdown)
                    .unwrap_or_else(|_| canonical_key(&repository.path))
            })
            .collect();
        let reserved_before: HashSet<_> = self.preview_directories.iter().cloned().collect();
        for id in ids {
            let repository = self
                .config
                .repositories
                .iter()
                .find(|repository| repository.id == id)
                .expect("validated preview repository exists")
                .clone();
            let mode = self.config.effective_sync_mode(&repository);
            let common_directory = self
                .git
                .common_directory(&repository.path, &self.shutdown)
                .unwrap_or_else(|_| canonical_key(&repository.path));
            if active_directories.contains(&common_directory)
                || queued_directories.contains(&common_directory)
                || reserved_before.contains(&common_directory)
            {
                blocked.push(PreviewItem {
                    id,
                    name: repository.name,
                    preview: SyncPreview {
                        mode,
                        blocker: Some(
                            "Synchronization is already active or queued. Try the preview when it finishes."
                                .into(),
                        ),
                        ..SyncPreview::default()
                    },
                });
            } else {
                self.previewing.insert(id);
                self.preview_directories.insert(common_directory.clone());
                work.push((
                    id,
                    repository.name.clone(),
                    repository.path,
                    common_directory,
                    SyncPolicy {
                        pull: mode.pulls(),
                        push: mode.pushes(),
                        branch: repository.branch,
                    },
                    mode,
                ));
            }
        }
        if work.is_empty() {
            self.emit(Event::PreviewReady {
                operation,
                previews: blocked,
            });
            self.refresh_activity();
            return Ok(());
        }
        let git = self.git.clone();
        let cancellation = operation.combined_with(&self.shutdown);
        let completed = completed.clone();
        let operation_for_job = operation.clone();
        let reserved: Vec<_> = work
            .iter()
            .map(|(id, _, _, directory, _, _)| (*id, directory.clone()))
            .collect();
        let job = thread::Builder::new()
            .name("gitnest-preview".into())
            .spawn(move || {
                let directories: Vec<PathBuf> = work
                    .iter()
                    .map(|(_, _, _, directory, _, _)| directory.clone())
                    .collect();
                let reserved_ids: Vec<_> = work.iter().map(|(id, _, _, _, _, _)| *id).collect();
                let blocked_fallback = blocked.clone();
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut previews = blocked;
                    let mut failures = Vec::new();
                    for (id, name, path, _, policy, mode) in &work {
                        match git.preview(path, policy, &cancellation) {
                            Ok(preview) => previews.push(PreviewItem {
                                id: *id,
                                name: name.clone(),
                                preview,
                            }),
                            Err(error) => {
                                let message = logging::redact(&format!("{error:#}"));
                                failures.push((*id, name.clone(), message.clone()));
                                previews.push(PreviewItem {
                                    id: *id,
                                    name: name.clone(),
                                    preview: SyncPreview {
                                        mode: *mode,
                                        blocker: Some(message),
                                        ..SyncPreview::default()
                                    },
                                });
                            }
                        }
                    }
                    (previews, failures)
                }));
                let (previews, failures) = match outcome {
                    Ok(result) => result,
                    Err(_) => {
                        let message = "Synchronization preview worker stopped unexpectedly; retry."
                            .to_owned();
                        let failures = reserved_ids
                            .iter()
                            .zip(&work)
                            .map(|(id, (_, name, _, _, _, _))| (*id, name.clone(), message.clone()))
                            .collect();
                        let mut previews = blocked_fallback;
                        previews.extend(
                            work.into_iter()
                                .map(|(id, name, _, _, _, mode)| PreviewItem {
                                    id,
                                    name,
                                    preview: SyncPreview {
                                        mode,
                                        blocker: Some(message.clone()),
                                        ..SyncPreview::default()
                                    },
                                })
                                .collect::<Vec<_>>(),
                        );
                        (previews, failures)
                    }
                };
                let _ = completed.send(SyncUpdate::PreviewComplete {
                    operation: operation_for_job,
                    order,
                    reserved: reserved_ids,
                    directories,
                    previews,
                    failures,
                });
            });
        match job {
            Ok(job) => {
                self.preview_jobs.push(job);
                self.refresh_activity();
                Ok(())
            }
            Err(error) => {
                for (id, directory) in reserved {
                    self.previewing.remove(&id);
                    self.preview_directories.remove(&directory);
                }
                self.refresh_activity();
                Err(error.into())
            }
        }
    }
}
