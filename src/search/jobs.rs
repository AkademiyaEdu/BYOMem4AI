use std::{
    collections::{BTreeMap, HashSet},
    sync::Mutex,
    time::Duration,
};

use tokio::{sync::Notify, time};

use super::Search;
use crate::{adapters::opencode::OpenCode, memory::Memory};

#[derive(Default)]
pub struct Jobs {
    sessions: Mutex<HashSet<(String, String)>>,
    wake: Notify,
}

impl Search {
    pub fn enqueue(&self, source: String, session_id: String) -> Result<(), &'static str> {
        if self.ready.get() == Some(&false) {
            return Err("Search indexing failed; check server logs and restart");
        }
        let mut sessions = self.jobs.sessions.lock().unwrap();
        let job = (source, session_id);
        if sessions.len() >= 1024 && !sessions.contains(&job) {
            return Err("Index queue is full; retry later");
        }
        sessions.insert(job);
        self.jobs.wake.notify_one();
        Ok(())
    }

    pub async fn run_jobs(&self, memory: &Memory, sources: &BTreeMap<String, OpenCode>) {
        let mut timer = time::interval(Duration::from_secs(60));
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = timer.tick() => {}
                _ = self.jobs.wake.notified() => {}
            }
            // Take work before awaiting I/O so a second change during a build
            // remains queued. Failed work is retried on the next wake or tick.
            let sessions = std::mem::take(&mut *self.jobs.sessions.lock().unwrap());
            let ids = memory.take_dirty();
            if !ids.is_empty()
                && let Err(err) = self.refresh_memories(memory, &ids).await
            {
                eprintln!("Memory indexing failed: {err}");
                memory.mark_dirty(ids);
            }
            for (source, session_id) in sessions {
                if let Err(err) = self
                    .refresh_session(&source, &sources[&source], &session_id)
                    .await
                {
                    eprintln!("Indexing {source}/{session_id} failed: {err}");
                    self.jobs
                        .sessions
                        .lock()
                        .unwrap()
                        .insert((source, session_id));
                }
            }
        }
    }
}
