//! A single ephemeral preview per active wrapper. No listener, polling service,
//! persistent scratch file, process lookup or command execution. The writer
//! never waits for a reader. Final reports never depend on this channel.
use super::{DirectoryId, Trace, Uuid, ledger, store};
use sha2::{Digest, Sha256};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED,
        WAIT_OBJECT_0,
    },
    System::{Memory::*, Threading::*},
};

const SIZE: usize = 256 * 1024;
const HEADER: usize = 4;
const WINDOW: usize = 24;

fn names(id: Uuid, home: DirectoryId) -> (Vec<u16>, Vec<u16>) {
    // Bind previews to a specific local registration, not a PID or a label.
    // The hash is a disambiguator, never an authorization token.
    let mut key = Sha256::new();
    key.update(id.as_bytes());
    key.update(home.volume.to_le_bytes());
    key.update(home.file_id);
    let name = format!(r"Local\TaskFoot.v1.{:x}", key.finalize());
    let wide = |value: String| value.encode_utf16().chain([0]).collect();
    (wide(format!("{name}.guard")), wide(name))
}

pub(super) struct Channel {
    mutex: OwnedHandle,
    mapping: OwnedHandle,
}
struct Locked<'a> {
    mutex: &'a OwnedHandle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: created and released on one thread, including on error.
        unsafe {
            if !self.view.Value.is_null() {
                UnmapViewOfFile(self.view);
            }
            ReleaseMutex(self.mutex.as_raw_handle());
        }
    }
}

/// Accept only owned non-null handles returned by the calls below. Reject
/// collisions, even for the same local identity. Never write to an old object.
unsafe fn owned(raw: HANDLE, created: bool) -> Option<OwnedHandle> {
    if raw.is_null() {
        return None;
    }
    let collision = created && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    (!collision).then_some(handle)
}

impl Channel {
    pub(super) fn new(id: Uuid, home: DirectoryId) -> Option<Self> {
        let (guard, name) = names(id, home);
        // SAFETY: default token ACL, non-inheritable objects, session-local
        // names and a fresh paging-file-backed region. No executable mapping.
        unsafe {
            let mutex = owned(CreateMutexW(ptr::null(), 0, guard.as_ptr()), true)?;
            let mapping = owned(
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    SIZE as u32,
                    name.as_ptr(),
                ),
                true,
            )?;
            Some(Self { mutex, mapping })
        }
    }
    fn reader(id: Uuid, home: DirectoryId) -> Option<Self> {
        let (guard, name) = names(id, home);
        unsafe {
            let mutex = owned(
                OpenMutexW(
                    SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
                    0,
                    guard.as_ptr(),
                ),
                false,
            )?;
            let mapping = owned(OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()), false)?;
            Some(Self { mutex, mapping })
        }
    }
    fn lock(&self, mode: FILE_MAP) -> Option<Locked<'_>> {
        // A reader waits at most 10 ms. Sampling never blocks on another process.
        // SAFETY: handles remain open for the entire lifetime of the guard.
        unsafe {
            let result = WaitForSingleObject(
                self.mutex.as_raw_handle(),
                if mode == FILE_MAP_READ { 10 } else { 0 },
            );
            if !matches!(result, WAIT_OBJECT_0 | WAIT_ABANDONED) {
                return None;
            }
            let mut guard = Locked {
                mutex: &self.mutex,
                view: Default::default(),
            };
            if result == WAIT_ABANDONED && mode == FILE_MAP_READ {
                return None;
            }
            guard.view = MapViewOfFile(self.mapping.as_raw_handle(), mode, 0, 0, SIZE);
            if guard.view.Value.is_null() {
                return None;
            }
            Some(guard)
        }
    }

    pub(super) fn publish(&self, t: &Trace) {
        let Some(end) = t.points.last() else { return };
        let mut start = t.points.len().saturating_sub(WINDOW);
        let bytes = loop {
            let mut points = t.points[start..].to_vec();
            points[0].gap_before = false;
            let snapshot = Trace {
                provisional: true,
                schema_version: t.schema_version,
                run_id: t.run_id,
                watch_seconds: t.watch_seconds,
                root_elapsed_ms: if end.after_exit {
                    t.root_elapsed_ms
                } else {
                    end.offset_ms
                },
                coarsened: t.coarsened || start > 0,
                sampler_failed: t.sampler_failed,
                points,
            };
            let Ok(bytes) = serde_json::to_vec(&snapshot) else {
                return;
            };
            if bytes.len() <= SIZE - HEADER {
                break bytes;
            }
            if start + 1 == t.points.len() {
                return;
            }
            start += (t.points.len() - start) / 2;
        };
        let Some(lock) = self.lock(FILE_MAP_WRITE) else {
            return;
        };
        // SAFETY: this writable view has exactly SIZE bytes. The length is
        // committed last, with zero marking an incomplete write.
        unsafe {
            let addr = lock.view.Value.cast::<u8>();
            ptr::write_volatile(addr.cast::<u32>(), 0);
            ptr::copy_nonoverlapping(bytes.as_ptr(), addr.add(HEADER), bytes.len());
            ptr::write_volatile(addr.cast::<u32>(), bytes.len() as u32);
        }
    }
    fn snapshot(&self) -> Option<Vec<u8>> {
        let lock = self.lock(FILE_MAP_READ)?;
        // SAFETY: copy out under the mutex. Do not expose a borrowed shared
        // slice or use untrusted offsets. Validate the JSON after unlocking.
        unsafe {
            let addr = lock.view.Value.cast::<u8>();
            let n = ptr::read_volatile(addr.cast::<u32>()) as usize;
            if !(1..=SIZE - HEADER).contains(&n) {
                return None;
            }
            let mut bytes = vec![0; n];
            ptr::copy_nonoverlapping(addr.add(HEADER), bytes.as_mut_ptr(), n);
            Some(bytes)
        }
    }
}

pub(super) fn active(h: &store::History) -> Option<Channel> {
    let channel = Channel::reader(h.start.run_id, h.start.home)?;
    let ctx = ledger::context(h).ok()?;
    if ctx.origin != ledger::Source::Command || ctx.owner != h.start.run_id {
        return None;
    }
    Some(channel)
}

pub(super) fn read(h: &store::History, channel: &Channel) -> Option<Trace> {
    let bytes = channel.snapshot()?;
    let t: Trace = serde_json::from_slice(&bytes).ok()?;
    if !t.provisional || t.run_id != h.start.run_id || t.points.len() > WINDOW || !t.valid() {
        return None;
    }
    if let Some(report) = &h.report
        && (t.root_elapsed_ms != report.elapsed_ms
            || (report.process.coverage != crate::contracts::Coverage::Job
                && t.points.iter().any(|p| p.memory.is_some())))
    {
        return None;
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_is_bound_exclusive_bounded_and_ephemeral() {
        let id = Uuid::new_v4();
        let dir = DirectoryId {
            volume: 35,
            file_id: [41; 16],
        };
        let writer = Channel::new(id, dir).unwrap();
        assert!(Channel::new(id, dir).is_none());
        assert!(Channel::reader(Uuid::new_v4(), dir).is_none());
        assert!(Channel::reader(id, DirectoryId { volume: 34, ..dir }).is_none());
        assert!(Channel::reader(id, dir).unwrap().snapshot().is_none());
        let t = super::super::tests::trace(&[8; 40]);
        writer.publish(&t);
        let bytes = Channel::reader(id, dir).unwrap().snapshot().unwrap();
        let preview: Trace = serde_json::from_slice(&bytes).unwrap();
        assert!(preview.provisional && preview.coarsened && preview.valid());
        assert_eq!(preview.points.len(), WINDOW);
        drop(writer);
        assert!(Channel::reader(id, dir).is_none());
    }
}
