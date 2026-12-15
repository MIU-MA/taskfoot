//! Process-local high-water marks, separate from Job Object accounting.
//! Capture late in the observation, before serializing the final output.
use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::GetCurrentProcess,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ToolMemory {
    pub peak_working_set_bytes: u64,
    pub peak_commit_bytes: u64,
}

impl ToolMemory {
    pub fn current() -> Option<Self> {
        let mut value = PROCESS_MEMORY_COUNTERS::default();
        // SAFETY: this pseudo-handle is borrowed, and the initialized
        // structure matches the supplied size. No other process is opened.
        let success = unsafe {
            GetProcessMemoryInfo(GetCurrentProcess(), &mut value, size_of_val(&value) as u32)
        };
        (success != 0 && value.PeakWorkingSetSize > 0 && value.PeakPagefileUsage > 0).then_some(
            Self {
                peak_working_set_bytes: value.PeakWorkingSetSize as u64,
                peak_commit_bytes: value.PeakPagefileUsage as u64,
            },
        )
    }
}
