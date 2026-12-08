use super::{Cancellation, Event, PreviewItem, Result, SyncPolicy, Worker, ensure, logging};

impl Worker {
    pub(super) fn handle_preview(&mut self, ids: Vec<u64>) -> Result<()> {
        ensure!(
            ids.iter().all(|id| self
                .config
                .repositories
                .iter()
                .any(|repository| repository.id == *id)),
            "selected repository is no longer registered"
        );
        let ids: Vec<_> = if ids.is_empty() {
            self.config
                .repositories
                .iter()
                .map(|repository| repository.id)
                .collect()
        } else {
            ids
        };
        self.emit(Event::PreviewStarted { count: ids.len() });
        let cancellation = Cancellation::new().combined_with(&self.shutdown);
        let mut previews = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(repository) = self
                .config
                .repositories
                .iter()
                .find(|repository| repository.id == id)
                .cloned()
            else {
                continue;
            };
            let mode = self.config.effective_sync_mode(&repository);
            let policy = SyncPolicy {
                pull: mode.pulls(),
                push: mode.pushes(),
                branch: repository.branch.clone(),
            };
            match self.git.preview(&repository.path, &policy, &cancellation) {
                Ok(preview) => previews.push(PreviewItem {
                    id,
                    name: repository.name,
                    preview,
                }),
                Err(error) => {
                    let message = logging::redact(&format!("{error:#}"));
                    self.emit(Event::PreviewFailed {
                        id,
                        name: repository.name.clone(),
                        message: message.clone(),
                    });
                    previews.push(PreviewItem {
                        id,
                        name: repository.name,
                        preview: crate::git::SyncPreview {
                            mode,
                            blocker: Some(message),
                            ..crate::git::SyncPreview::default()
                        },
                    });
                }
            }
        }
        self.emit(Event::PreviewReady(previews));
        Ok(())
    }
}
