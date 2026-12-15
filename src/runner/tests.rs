use super::*;
use crate::{contracts::DirectoryId, disk::directory_id};
use std::fs;
use uuid::Uuid;
use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

#[path = "test_support.rs"]
mod support;

#[test]
fn assignment_failure_executes_once_and_preserves_exit_and_files() {
    let run_id = Uuid::new_v4();
    let temp = support::temp(run_id);
    let spec = RunSpec {
        run_id,
        exe: support::probe().into(),
        args: ["--count", "--file", "result.bin", "317", "--exit", "7"]
            .map(Into::into)
            .into(),
    };
    let (obs, _) = execute_with(&spec, &temp, false, |_, root| {
        // A real failing call on the suspended root, only in the test build.
        unsafe { AssignProcessToJobObject(std::ptr::null_mut(), root.as_raw_handle()) != 0 }
    })
    .unwrap();
    assert_eq!(obs.exit_code, Some(7));
    assert_eq!(obs.coverage, Coverage::Unavailable);
    assert_eq!(obs.warnings, ["job_unavailable"]);
    let json = serde_json::to_value(&obs).unwrap();
    for field in [
        "remaining",
        "cpu_ms",
        "peak_commit_bytes",
        "observed_after_ms",
    ] {
        assert!(json.get(field).unwrap().is_null());
    }
    assert_eq!(
        fs::read_to_string(temp.join("launches.txt")).unwrap(),
        format!("{run_id}\n")
    );
    assert_eq!(fs::metadata(temp.join("result.bin")).unwrap().len(), 317);
}
