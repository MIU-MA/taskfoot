//! Counts on the GUI started by this benchmark only. Never request object
//! names, stack traces, threads or a copy of the target address space.
use super::App;
use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::{Diagnostics::ProcessSnapshotting::*, Threading::GetCurrentProcess},
};

#[derive(Default, serde::Serialize)]
struct Totals {
    processes: u32,
    threads: u32,
    mutexes: u32,
    events: u32,
    sections: u32,
    semaphores: u32,
    other: u32,
}

struct Snapshot(HPSS);
impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: PssCaptureSnapshot allocated the snapshot in this process.
        unsafe {
            PssFreeSnapshot(GetCurrentProcess(), self.0);
        }
    }
}
struct Marker(HPSSWALK);
impl Drop for Marker {
    fn drop(&mut self) {
        // SAFETY: uniquely owned walk marker, never the target's handle.
        unsafe {
            PssWalkMarkerFree(self.0);
        }
    }
}

fn inspect(app: &App) -> io::Result<Totals> {
    let mut snap = ptr::null_mut();
    let mut cursor = ptr::null_mut();
    // SAFETY: the benchmark holds its original child handle. Outputs are
    // initialized by PSS on success and freed in reverse order on all exits.
    unsafe {
        let err = PssCaptureSnapshot(
            app.child.process,
            PSS_CAPTURE_HANDLES
                | PSS_CAPTURE_HANDLE_BASIC_INFORMATION
                | PSS_CAPTURE_HANDLE_TYPE_SPECIFIC_INFORMATION,
            0,
            &mut snap,
        );
        if err != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let snapshot = Snapshot(snap);
        let err = PssWalkMarkerCreate(ptr::null(), &mut cursor);
        if err != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let marker = Marker(cursor);
        let mut totals = Totals::default();
        loop {
            let mut e = PSS_HANDLE_ENTRY::default();
            match PssWalkSnapshot(
                snapshot.0,
                PSS_WALK_HANDLES,
                marker.0,
                (&raw mut e).cast(),
                size_of_val(&e) as u32,
            ) {
                ERROR_NO_MORE_ITEMS => return Ok(totals),
                ERROR_SUCCESS => {}
                err => return Err(io::Error::from_raw_os_error(err as i32)),
            }
            match e.ObjectType {
                PSS_OBJECT_TYPE_PROCESS => totals.processes += 1,
                PSS_OBJECT_TYPE_THREAD => totals.threads += 1,
                PSS_OBJECT_TYPE_MUTANT => totals.mutexes += 1,
                PSS_OBJECT_TYPE_EVENT => totals.events += 1,
                PSS_OBJECT_TYPE_SECTION => totals.sections += 1,
                PSS_OBJECT_TYPE_SEMAPHORE => totals.semaphores += 1,
                _ => totals.other += 1,
            }
        }
    }
}

pub(super) fn record(app: &App, phase: &str, round: usize) {
    let totals = inspect(app).ok();
    println!(
        "handles {}",
        serde_json::json!({"phase":phase,"round":round,"totals":totals})
    );
}
