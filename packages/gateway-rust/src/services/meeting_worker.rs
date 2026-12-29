//! One supervised worker resumes meeting jobs from their last durable checkpoint.
use super::{
    meeting_jobs::{MeetingJobStore, Recording},
    meeting_recordings::{self, MeetingConfiguration, ParticipantVoices},
    user_secrets::UserSecretService,
};
use crate::{
    db::worker::{DatabaseError, DatabaseWorker},
    execution::process_runner::ProcessCancellation,
    text::js_trim,
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Notify, task::JoinHandle};

#[derive(Clone)]
pub struct MeetingWorker {
    db: DatabaseWorker,
    secrets: UserSecretService,
    client: reqwest::Client,
    ready: Arc<Notify>,
    stop: ProcessCancellation,
    provider: Option<meeting_recordings::MeetingProvider>,
}

impl MeetingWorker {
    pub fn new(db: DatabaseWorker, secrets: UserSecretService, client: reqwest::Client) -> Self {
        Self {
            db,
            secrets,
            client,
            ready: Arc::new(Notify::new()),
            stop: ProcessCancellation::default(),
            provider: None,
        }
    }

    pub(crate) fn set_provider(&mut self, provider: meeting_recordings::MeetingProvider) {
        self.provider = Some(provider);
    }

    pub(crate) fn completion(&self, owner: &str) -> Option<meeting_recordings::MeetingCompletion> {
        self.provider
            .as_ref()
            .map(|provider| provider(owner.to_owned()))
    }

    pub fn wake(&self) {
        self.ready.notify_one();
    }

    pub fn close(&self) {
        self.stop.cancel();
    }

    pub fn start(self) -> MeetingWorkerTask {
        let worker = self.clone();
        let task = tokio::spawn(async move {
            loop {
                let result = tokio::select! {
                    biased;
                    _ = worker.stop.wait_cancelled() => break,
                    result = worker.advance() => result,
                };
                match result {
                    Ok(true) => continue,
                    Ok(false) => tokio::select! {
                        _ = worker.stop.wait_cancelled() => break,
                        _ = worker.ready.notified() => {},
                    },
                    Err(error) => {
                        eprintln!(
                            "Meeting worker could not advance a database checkpoint: {error}"
                        );
                        tokio::select! {
                            _ = worker.stop.wait_cancelled() => break,
                            _ = tokio::time::sleep(Duration::from_secs(1)) => {},
                        }
                    }
                }
            }
        });
        MeetingWorkerTask { worker: self, task }
    }

    async fn advance(&self) -> Result<bool, DatabaseError> {
        let Some(mut row) = self.db.run(|db| Ok(MeetingJobStore(db).next()?)).await? else {
            return Ok(false);
        };
        let owner = row.user_id.clone();
        let secrets = self.secrets.clone();
        // Keep one settings snapshot through this run's durable checkpoints.
        // Review, retry and restart admit a new run with current settings.
        let configuration = match self
            .db
            .run(move |db| MeetingConfiguration::load(db, &secrets, &owner))
            .await
        {
            Ok(configuration) => Some(configuration),
            Err(DatabaseError::Operation(_)) => None,
            Err(error) => return Err(error),
        };
        loop {
            let result = match &configuration {
                Some(configuration) => self.process(&row, configuration).await?,
                None => None,
            };
            let legacy = configuration
                .as_ref()
                .is_some_and(MeetingConfiguration::has_nemotron_endpoint);
            let Some(next) = self.checkpoint(row, result, legacy).await? else {
                return Ok(true);
            };
            row = next;
        }
    }

    async fn checkpoint(
        &self,
        row: Recording,
        result: Option<Checkpoint>,
        legacy: bool,
    ) -> Result<Option<Recording>, DatabaseError> {
        self.db
            .run(move |db| {
                let store = MeetingJobStore(db);
                match result {
                    Some(Checkpoint::Transcript(transcript, keep_audio)) => {
                        let auto_save = row.live_edits.is_none() || row.auto_save;
                        store.checkpoint_transcript(&row, &transcript, auto_save, keep_audio)?;
                        if !auto_save {
                            return Ok(None);
                        }
                    }
                    Some(Checkpoint::Summary(summary)) => {
                        store.checkpoint_summary(&row, &summary)?;
                    }
                    Some(Checkpoint::Note(path, markdown)) => {
                        if store.complete(&row, &path, &markdown).is_err() {
                            store.fail(&row, "Jait Memory could not save the note.")?;
                        }
                        return Ok(None);
                    }
                    None => {
                        let reason = match row.stage.as_str() {
                            "transcribing" => "Parakeet could not transcribe this recording.",
                            "summarizing" if legacy => {
                                "Nemotron could not summarize this transcript."
                            }
                            "summarizing" => {
                                "The meeting chat provider could not summarize this transcript."
                            }
                            _ => "Jait Memory could not save the note.",
                        };
                        store.fail(&row, reason)?;
                        return Ok(None);
                    }
                }
                Ok(store.find(&row.user_id, &row.id)?)
            })
            .await
    }

    async fn finish_audio(
        &self,
        row: &Recording,
        configuration: &MeetingConfiguration,
    ) -> Result<(), DatabaseError> {
        let collection = if let Some((endpoint, enrollment)) = configuration.collection_identity() {
            let id = row.id.clone();
            let owner = row.user_id.clone();
            let audio = self
                .db
                .run(move |db| Ok(MeetingJobStore(db).audio(&owner, &id)?))
                .await?;
            if let Some(audio) = audio {
                meeting_recordings::speaker_candidates(
                    &self.client,
                    configuration,
                    audio,
                    &row.mime_type,
                )
                .await
                .map(|candidates| (endpoint.to_owned(), enrollment.to_owned(), candidates))
            } else {
                None
            }
        } else {
            None
        };
        let owner = row.user_id.clone();
        let id = row.id.clone();
        let started_at = row.started_at.clone();
        let secrets = self.secrets.clone();
        let stop = self.stop.clone();
        self.db
            .run(move |db| {
                if stop.is_cancelled() {
                    return Ok(());
                }
                // Candidate collection is optional. Failed collection must not block the meeting note.
                if let Some((endpoint, enrollment, candidates)) = collection
                    && let Ok(current) = MeetingConfiguration::load(db, &secrets, &owner)
                    && !stop.is_cancelled()
                {
                    let _ = current.remember_participants(
                        ParticipantVoices {
                            db,
                            secrets: &secrets,
                            owner: &owner,
                        },
                        (&endpoint, &enrollment),
                        &started_at,
                        &candidates,
                    );
                }
                MeetingJobStore(db).clear_audio(&owner, &id)?;
                Ok(())
            })
            .await
    }

    async fn process(
        &self,
        row: &Recording,
        configuration: &MeetingConfiguration,
    ) -> Result<Option<Checkpoint>, DatabaseError> {
        if row.stage == "transcribing" {
            let id = row.id.clone();
            let owner = row.user_id.clone();
            let audio = self
                .db
                .run(move |db| Ok(MeetingJobStore(db).audio(&owner, &id)?))
                .await?;
            let Some(audio) = audio else { return Ok(None) };
            let Some(mut transcript) = meeting_recordings::transcribe(
                &self.client,
                configuration,
                audio,
                &row.mime_type,
                row.live_edits.is_some(),
            )
            .await
            else {
                return Ok(None);
            };
            if let Some(edits) = row.live_edits.as_ref().filter(|edits| !edits.is_empty()) {
                transcript = js_trim(&format!(
                    "{transcript}\n\nLive edits and speaker assignments\n{edits}"
                ))
                .to_owned();
            }
            return Ok(Some(Checkpoint::Transcript(
                transcript,
                configuration.collects_voices(),
            )));
        }
        let Some(transcript) = row.transcript.as_deref() else {
            return Ok(None);
        };
        if row.stage == "summarizing" {
            self.finish_audio(row, configuration).await?;
            return Ok(meeting_recordings::summarize(
                &self.client,
                configuration,
                transcript,
                self.completion(&row.user_id).as_ref(),
            )
            .await
            .map(Checkpoint::Summary));
        }
        let (Some(summary), Some(date)) = (row.summary.as_deref(), row.started_at.get(..10)) else {
            return Ok(None);
        };
        if uuid::Uuid::parse_str(&row.id).is_err()
            || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
        {
            return Ok(None);
        }
        let path = format!(
            "Meetings/{}/{}/{date} Meeting {}.md",
            &date[..4],
            &date[5..7],
            row.id
        );
        let transcript = transcript
            .split('\n')
            .map(|line| format!("    {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let owner = row.user_id.clone();
        let meeting_id = row.id.clone();
        let screenshots = self
            .db
            .run(move |db| Ok(MeetingJobStore(db).attachments_list(&owner, &meeting_id)?))
            .await?;
        let screenshots_section = if screenshots.is_empty() {
            String::new()
        } else {
            format!(
                "\n\n## Screenshots\n\n{}",
                screenshots
                    .iter()
                    .map(|item| format!(
                        "![{}](attachments/{})",
                        item.name.replace(['[', ']'], ""),
                        item.id
                    ))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            )
        };
        let markdown = format!(
            "# Meeting {date}\n\nRecorded at {}\n\n{summary}{screenshots_section}\n\n## Transcript\n\n{transcript}\n",
            row.started_at
        );
        Ok(Some(Checkpoint::Note(path, markdown)))
    }
}

enum Checkpoint {
    Transcript(String, bool),
    Summary(String),
    Note(String, String),
}

pub struct MeetingWorkerTask {
    worker: MeetingWorker,
    task: JoinHandle<()>,
}

impl MeetingWorkerTask {
    pub async fn shutdown(mut self) -> Result<(), tokio::task::JoinError> {
        self.worker.close();
        (&mut self.task).await
    }
}

impl Drop for MeetingWorkerTask {
    fn drop(&mut self) {
        self.worker.close();
    }
}
