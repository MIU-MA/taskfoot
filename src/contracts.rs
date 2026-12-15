use serde::{Deserialize, Serialize};
use std::{ffi::OsString, time::Duration};
use uuid::Uuid;

pub const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR"),
    env!("CARGO_PKG_VERSION_PATCH")
);
pub const HELP: &str = " · Windows 本地任务盘点
  taskfoot scan --root <dir> [--deep] [--top N] [--space] [--details] [--json]
                [--max-entries N] [--max-seconds N]
  taskfoot run [--label <name>] [--cargo-target] -- <exe> [args…]
  taskfoot show <run-id> [--json]
  taskfoot verify <run-id> [--json]
  taskfoot review --root <dir> [--top 1..128] [--json]
  taskfoot bill <run-id> [--json]
  taskfoot history [--limit 1..500] [--json]
  taskfoot dashboard --out <new.html> [--limit 1..500] [--json]
  taskfoot connect codex [--install]
  taskfoot hook codex|orca   (宿主通过 stdin 传递单个事件)
  taskfoot plan <run-id> [--json]
  taskfoot vault [--json]
  taskfoot quarantine <run-id> --confirm <token> [--json]
  taskfoot restore <run-id> --confirm <token> [--json]
review 检查 Git、缓存特征和文件共享冲突，只读。plan 预览每处确认码。
history 显示最近 30 条记录。dashboard 导出离线图表，默认 100 条，不覆盖已有文件。
隔离仅限 run 自建目录下通过复核的缓存，同卷移动不释放空间。vault 列出已隔离目录。
scan 按顶层目录汇总，根下归档单列。默认前 10 处，--top 0 仅看摘要，--details 另列单项和保护明细。
--space 另列所有文件的留存排行，含未分类及受保护内容，不能据此删除。
run --cargo-target 仅为这次运行设置 CARGO_TARGET_DIR 到独立工作目录，可能触发重编译。
默认最多 20 万项或 30 秒，--deep 最多 100 万项或 120 秒。自定义上限为 100 万项和 300 秒。
仅观察指定目录或任务专用 TEMP/TMP。复核量不等于可释放空间。
run 直接启动程序，脚本请显式指定解释器。任务记录与临时文件会保留，请定期人工复核。";

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub max_entries: usize,
    pub max_duration: Duration,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            max_entries: 200_000,
            max_duration: Duration::from_secs(30),
        }
    }
}
impl Budget {
    pub const DEEP: Self = Self {
        max_entries: 1_000_000,
        max_duration: Duration::from_secs(120),
    };
    pub const MAX_SECONDS: u64 = 300;
}
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryId {
    pub volume: u64,
    pub file_id: [u8; 16],
}

pub struct RunSpec {
    pub run_id: Uuid,
    pub exe: OsString,
    pub args: Vec<OsString>,
}

pub type Warning = String; // stable snake_case codes only, never raw OS errors or paths
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Dependency,
    Archive,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    ManualRoot,
    RunTemp,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Job,
    Unavailable,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Complete,
    Partial,
    Interrupted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub path: String,
    pub kind: Kind,
    pub bytes: u64,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Protection {
    pub path: String,
    pub reason: String,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanResult {
    pub scope: Scope,
    pub complete: bool,
    pub logical_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub other_bytes: u64,
    pub skipped_entries: u64,
    pub findings: Vec<Finding>,
    pub warnings: Vec<Warning>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protections: Vec<Protection>,
}
impl ScanResult {
    pub fn empty(scope: Scope) -> Self {
        Self {
            scope,
            complete: true,
            logical_bytes: 0,
            review_bytes: 0,
            protected_bytes: 0,
            other_bytes: 0,
            skipped_entries: 0,
            findings: vec![],
            warnings: vec![],
            protections: vec![],
        }
    }
    pub fn balanced(&self) -> bool {
        self.review_bytes
            .checked_add(self.protected_bytes)
            .and_then(|x| x.checked_add(self.other_bytes))
            == Some(self.logical_bytes)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Remaining {
    pub pid: u32,
    pub name: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunObservation {
    pub exit_code: Option<u32>,
    pub coverage: Coverage,
    pub cpu_ms: Option<u64>,
    pub peak_commit_bytes: Option<u64>,
    pub observed_after_ms: Option<u64>,
    pub remaining: Option<Vec<Remaining>>,
    pub warnings: Vec<Warning>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportV1 {
    pub schema_version: u32,
    pub run_id: Uuid,
    pub label: String,
    pub started_at: String,
    pub elapsed_ms: u64,
    pub status: Status,
    pub process: RunObservation,
    pub scan: ScanResult,
    pub holds: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub schema_version: u32,
    pub run_id: Uuid,
    pub comparable: bool,
    pub before_bytes: Option<u64>,
    pub after_bytes: Option<u64>,
    pub decrease_bytes: Option<i128>,
    pub warnings: Vec<Warning>,
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = include_str!("../fixtures/contracts/report-v1.json");
    fn fixture() -> ReportV1 {
        serde_json::from_str(SAMPLE).unwrap()
    }
    #[test]
    fn contract_round_trip() {
        assert_eq!(
            serde_json::to_value(fixture()).unwrap(),
            serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap()
        );
    }
    #[test]
    fn contract_totals() {
        let mut s = fixture().scan;
        assert!(s.balanced());
        s.other_bytes += 1;
        assert!(!s.balanced());
    }
    #[test]
    fn contract_unknown() {
        let mut p = fixture().process;
        p.remaining = None;
        p.cpu_ms = None;
        p.peak_commit_bytes = None;
        p.observed_after_ms = None;
        p.coverage = Coverage::Unavailable;
        let v = serde_json::to_value(&p).unwrap();
        for k in [
            "remaining",
            "cpu_ms",
            "peak_commit_bytes",
            "observed_after_ms",
        ] {
            assert!(v.get(k).unwrap().is_null());
        }
        p.remaining = Some(vec![]);
        assert_eq!(
            serde_json::to_value(p).unwrap()["remaining"],
            serde_json::json!([])
        );
    }
}
