use super::{Mail, Notice, Reply, model};
use crate::monitor::Monitor;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};
use tao::event_loop::EventLoopProxy;
use taskfoot::{contracts::DirectoryId, disk::Progress};
use uuid::Uuid;

pub enum Job {
    Sample(Uuid),
    Reset,
    Recent(Uuid),
    Scan(Uuid, PathBuf, Option<DirectoryId>, Arc<Progress>),
}

// A single bounded reader. There is no callback thread sampling while a
// window is minimized, and no process collection during a folder scan.
pub fn worker(proxy: EventLoopProxy<Notice>) -> mpsc::SyncSender<Job> {
    let (tx, rx) = mpsc::sync_channel(4);
    thread::spawn(move || {
        let mut monitor = Monitor::default();
        while let Ok(job) = rx.recv() {
            let (token, result) = match job {
                Job::Reset => {
                    monitor.reset();
                    continue;
                }
                Job::Sample(id) => (id, monitor.sample(2048).map(Reply::Process)),
                Job::Recent(id) => {
                    monitor.reset();
                    (id, model::recent().map(Reply::Tasks))
                }
                Job::Scan(id, path, expected, progress) => {
                    monitor.reset();
                    if progress.cancelled() {
                        continue;
                    }
                    let data = model::Folder::read(&path, expected, &progress);
                    if progress.cancelled() {
                        continue;
                    }
                    (id, data.map(Box::new).map(Reply::Disk))
                }
            };
            if proxy
                .send_event(Notice::Home(Box::new(Mail { token, result })))
                .is_err()
            {
                break;
            }
        }
    });
    tx
}
