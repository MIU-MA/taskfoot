use super::{
    Budget, DirectoryId, HashMap, MAX_IDENTITIES, MAX_MEMBERS, Member, Memory, Point, Trace,
    disk_sample, io, ledger, store,
};
use crate::runner::{Job, Tail};
use std::{
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// There are always slots left for the follow-up period, even after a long build.
/// Keep the first sample and the most recent continuous window when thinning.
const ACTIVE_LIMIT: usize = 64;
const TICK_BUDGET: Budget = Budget {
    max_entries: 20_000,
    max_duration: Duration::from_millis(180),
};

pub(crate) struct Recorder {
    channel: Option<super::live::Channel>,
    disk_retry: Option<Instant>,
    home: PathBuf,
    ids: [DirectoryId; 3],
    instances: HashMap<(u32, u64), u32>,
    trace: Trace,
}

fn next_tick(seconds: u64, watch: u64) -> u64 {
    let step = match seconds {
        0..=19 => 2,
        20..=59 => 5,
        _ => 10.max(watch.div_ceil(40)),
    };
    (seconds + step).min(watch)
}

impl Recorder {
    pub(crate) fn new(h: &store::History, ctx: &ledger::Context, watch: Option<u64>) -> Self {
        Self {
            // Make the active registration discoverable before printing its ID.
            // An empty channel is "waiting", never a zero-valued sample.
            channel: super::live::Channel::new(h.start.run_id, h.start.home),
            disk_retry: None,
            home: h.tmp.parent().expect("registered tmp").to_owned(),
            ids: [h.start.data_id(), h.start.temp, ctx.work],
            instances: HashMap::new(),
            trace: Trace {
                schema_version: super::TRACE_VERSION,
                provisional: false,
                run_id: h.start.run_id,
                root_elapsed_ms: 0,
                // The lightweight default records the exit boundary without
                // imposing the historical two-second grace period. A longer
                // follow-up is explicit with --watch N.
                watch_seconds: watch.unwrap_or(0),
                coarsened: false,
                sampler_failed: false,
                points: Vec::new(),
            },
        }
    }

    fn memory(&mut self, job: &Job) -> Option<Memory> {
        let mut pids = job.pids()?;
        pids.sort_unstable();
        let count = pids.len();
        let mut processes = Vec::with_capacity(count.min(MAX_MEMBERS));
        for pid in pids.iter().copied().take(MAX_MEMBERS) {
            let Some(r) = job.reading(pid) else { continue };
            let next = self.instances.len() + 1;
            let key = (pid, r.born);
            if next > MAX_IDENTITIES && !self.instances.contains_key(&key) {
                continue;
            }
            let instance = *self.instances.entry(key).or_insert(next as u32);
            processes.push(Member {
                instance,
                pid,
                name: r
                    .name
                    .filter(|s| s.len() <= 128 && crate::contracts::safe_display(s)),
                private_bytes: r.private_bytes,
                working_set_bytes: r.working_set_bytes,
            });
        }
        // Losing or acquiring members while reading must not create a trend.
        if count <= MAX_MEMBERS {
            let mut again = job.pids()?;
            again.sort_unstable();
            if again != pids {
                return None;
            }
        }
        Some(Memory::new(count, processes))
    }

    fn take(&mut self, job: Option<&Job>, base: Instant, after_exit: bool) {
        let offset_ms = base.elapsed().as_millis() as u64;
        let memory = job.and_then(|j| self.memory(j));
        // Large build trees can outgrow the tick budget. Keep checking the
        // process, but avoid rescanning the same prefix every two seconds.
        // Always try both boundaries of the post-exit observation.
        let boundary = after_exit
            && (self.trace.points.last().is_none_or(|p| !p.after_exit)
                || offset_ms >= self.trace.watch_seconds * 1000
                || memory.as_ref().is_some_and(|m| m.process_count == 0));
        let disk = if !boundary && self.disk_retry.is_some_and(|when| Instant::now() < when) {
            super::Disk::unknown("disk_backoff")
        } else {
            let sample = disk_sample(&self.home, self.ids, TICK_BUDGET, None, None);
            self.disk_retry = sample
                .warnings
                .iter()
                .any(|w| w == "scan_limit")
                .then(|| Instant::now() + Duration::from_secs(30));
            sample
        };
        if !after_exit && self.trace.points.len() >= ACTIVE_LIMIT {
            self.trace.coarsened = true;
            let mut i = 0;
            self.trace.points.retain_mut(|point| {
                let keep = i >= ACTIVE_LIMIT / 2 || i & 1 == 0;
                if keep && i > 0 && i <= ACTIVE_LIMIT / 2 {
                    point.gap_before = true;
                }
                i += 1;
                keep
            });
        }
        self.trace.points.push(Point {
            gap_before: false,
            offset_ms,
            after_exit,
            memory,
            disk,
        });
        if let Some(channel) = &self.channel {
            channel.publish(&self.trace);
        }
    }

    /// The waiting thread records the root exit instant directly. A slow scan
    /// must not add to the reported runtime or delay signalling the sampler.
    pub(crate) fn during(
        &mut self,
        job: Option<&Job>,
        started: Instant,
        wait: impl FnOnce() -> io::Result<Instant>,
    ) -> io::Result<Instant> {
        let (tx, rx) = mpsc::channel::<()>();
        let result = thread::scope(|scope| {
            let recorder = &mut *self;
            let worker = thread::Builder::new().spawn_scoped(scope, move || {
                let mut due = Duration::from_secs(1);
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(due.saturating_sub(started.elapsed()))
                {
                    recorder.take(job, started, false);
                    let step = match started.elapsed().as_secs() {
                        0..=19 => 2,
                        20..=59 => 5,
                        60..=299 => 10,
                        _ => 30,
                    };
                    due = (due + Duration::from_secs(step))
                        .max(started.elapsed() + Duration::from_millis(500));
                }
            });
            let result = wait();
            drop(tx);
            let failed = !worker.is_ok_and(|handle| handle.join().is_ok());
            (result, failed)
        });
        self.trace.sampler_failed = result.1;
        let exited = result.0?;
        self.trace.root_elapsed_ms = exited.duration_since(started).as_millis() as u64;
        self.trace
            .points
            .retain(|p| p.offset_ms <= self.trace.root_elapsed_ms);
        Ok(exited)
    }

    fn empty(&self) -> bool {
        self.trace
            .points
            .last()
            .and_then(|p| p.memory.as_ref())
            .is_some_and(|m| m.process_count == 0)
    }

    pub(crate) fn watch_seconds(&self) -> u64 {
        self.trace.watch_seconds
    }

    fn follow(&mut self, tail: &Tail) {
        let limit = self.trace.watch_seconds;
        let mut due = 2;
        while due < limit && !self.empty() {
            due = next_tick(due, limit);
            thread::sleep(Duration::from_secs(due).saturating_sub(tail.exited.elapsed()));
            self.take(tail.job.as_ref(), tail.exited, true);
            due = due.max(tail.exited.elapsed().as_secs());
        }
    }

    /// Persist the original +2s report independently of optional later samples.
    /// Even when the follow-up is interrupted, the bill remains readable.
    pub(crate) fn finish(
        &mut self,
        tail: Tail,
        save_report: impl FnOnce() -> bool,
    ) -> (bool, &Trace) {
        self.take(tail.job.as_ref(), tail.exited, true);
        let saved = if self.trace.watch_seconds > 2 && !self.empty() {
            let (saved, failed) = thread::scope(|scope| {
                let worker = thread::Builder::new().spawn_scoped(scope, || self.follow(&tail));
                let saved = save_report();
                (saved, !worker.is_ok_and(|handle| handle.join().is_ok()))
            });
            self.trace.sampler_failed |= failed;
            saved
        } else {
            save_report()
        };
        (saved, &self.trace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_observation_windows_end_at_limit_and_fit() {
        for watch in 2..=3600 {
            let mut t = 2;
            let mut n = 1;
            while t < watch {
                t = next_tick(t, watch);
                n += 1;
                assert!(n + ACTIVE_LIMIT <= super::super::MAX_POINTS);
            }
            assert_eq!(t, watch);
        }
    }
}
