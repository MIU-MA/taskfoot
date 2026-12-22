use serde::{Deserialize, Serialize};
use std::{ffi::OsString, time::Duration};
use uuid::Uuid;

pub const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR"),
    env!("CARGO_PKG_VERSION_PATCH")
);
pub const HELP: &str = " · Windows 任务内存与磁盘追踪
  taskfoot space [--discover | --root <dir>] [--read-only] [--json]
  taskfoot space --today [--json]
  taskfoot guard [status | off] [--json]
  taskfoot guard set [--storage <dir>] [--min-free-gib N] [--reuse-cargo] [--json]
  taskfoot run [--label <name>] [--watch 0|2..3600] [--cargo-target] [--brief]
               [--storage <dir>] [--min-free-gib N] [--reuse-cargo] -- <exe> [args…]
  taskfoot trace <run-id> [--now [--top 1..128]] [--json]
  taskfoot scan --root <dir> [--deep] [--top N] [--space [--by-allocated] [--out <new.html>]] [--details] [--json]
                [--max-entries N] [--max-seconds N]
  taskfoot scan --brief --root <dir> [--top 0..128] [--deep] [--by-allocated]
  taskfoot show <run-id> [--json]
  taskfoot verify <run-id> [--json]
  taskfoot recheck <run-id> [--json]
  taskfoot review --root <dir> [--top 1..128] [--json]
                  [--space [--by-allocated] [--probe-seconds 1..30] [--since <baseline-id|latest>] [--out <new.html>]]
  taskfoot worktrees [--root <dir>] [--json]
  taskfoot baseline --root <dir> [--top 1..128] [--by-allocated] [--json]
  taskfoot baselines --root <dir> [--top 1..128] [--json]
  taskfoot changes --root <dir> --since <baseline-id|latest> [--json]
  taskfoot bill <run-id> [--json]
  taskfoot audit [--top 1..128 | <run-id>] [--json]
  taskfoot history [--limit 1..500] [--json]
  taskfoot dashboard --out <new.html> [--limit 1..500] [--json]
  taskfoot connect status [--json]
  taskfoot connect setup
  taskfoot connect codex [--install | --merge | --disable]
  taskfoot connect orca [--prepare | --disable]
  taskfoot hook codex|orca   (宿主通过 stdin 传递单个事件)
  taskfoot plan <run-id> [--json]
  taskfoot vault [--json]
  taskfoot quarantine <run-id> --confirm <token> [--json]
  taskfoot restore <run-id> --confirm <token> [--json]
space --today 只读查看今天的任务前后读数和优先建议。新版钩子与 run 自动采样，不常驻。
space 比较本机固定盘余量和回收站。--discover 抽查近期应用、临时目录和常用缓存，--root 复测自选目录。
两种目录检查都会自动对比已识别的深层缓存，列出具体相对路径。首次看到时只记录当前大小。
默认在本机更新同范围的上次读数。--read-only 只对比，不写入。不会删除文件或启动其他应用。
review 检查 Git、缓存特征和文件共享冲突，只读。plan 预览每处确认码。
worktrees 只读体检 Git 工作树、本地分支落后/已合入状态与跨工作树重复构建缓存，不联网也不删除。
review --space 复核留存最大的几个位置，短暂检查文件占用和保护原因，不运行 Git。
加 --since 对照手动保存的基线，按当前排行查看变化，未入选过的位置可能早已存在。
加 --out 导出到盘点范围外的本地新文件。含相对名称，请在分享前复核。
baseline 在本机保存手动盘点摘要。changes 核对同一目录与原排行，重扫不改写基线。
baselines 列出同一目录的基线，--since latest 选择其中最新的一份。
connect setup 为当前项目准备两种接入，已有其他 Codex 配置时暂停。不会自动批准宿主权限。
connect orca --prepare 登记当前工作区并生成本地插件。请在 Orca 中核对、安装并授权。
connect codex 预览当前项目配置。安装仅新建，显式合并或停用时会在 .codex 内保留原件。需在宿主中审核。
history 显示最近 30 条记录。dashboard 导出离线图表，默认 100 条，不覆盖已有文件。
audit 重新计量所有任务登记目录。加编号分列临时、工作、隔离和记录文件。
隔离仅限 run 自建目录下通过复核的缓存，同卷移动不释放空间。vault 列出已隔离目录。
scan --brief 只列留存排行和保留建议，默认前 5 处。不能与 --json、--out 或 --details 合用。
scan 按顶层目录汇总，根下归档单列。默认前 10 处，--top 0 仅看摘要，--details 另列单项和保护明细。
scan --space --out 仅导出元数据排行（前 1 至 128 处），不做文件占用探测，不运行 Git。
--space 另列留存排行和未分类构成，加 --details 查看未分类大文件（最多 128 项）。类型线索不能证明可删除。
--by-allocated 改按 NTFS 报告的文件分配量排序。分类与复核量仍按文件长度，不推算删除收益。
run 默认在根命令退出时取一次轻量快照，不额外等待。加 --watch N 才会在退出后继续观测 N 秒，作业清空时提前结束。N 取 2..3600。
trace 在运行中查看最近采样，结束后查看历史走势。--now 只读复测登记目录。不按旧 PID 查询当前进程。
trace --now 加 --top N 按 NTFS 分配量列当前文件，排除保护项和硬链接。仅本次输出含相对文件名，分享前请复核。
run --brief 缩短终端摘要，仍保存完整账单。可用 taskfoot bill <run-id> 或 taskfoot-gui --bill <run-id> 查看。
guard set 只为当前工作目录保存防护。--storage 选择项目外已有的本地文件夹。
--min-free-gib 在启动前检查存储盘余量，不限制运行中写入。--reuse-cargo 需要指定存储区，限可信项目。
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

/// Only the canonical hyphenated form reaches the local history store.
pub fn parse_id(s: &std::ffi::OsStr) -> Option<Uuid> {
    let s = s.to_str()?;
    let id = Uuid::parse_str(s).ok()?;
    id.to_string().eq_ignore_ascii_case(s).then_some(id)
}

pub struct RunSpec {
    pub run_id: Uuid,
    pub exe: OsString,
    pub args: Vec<OsString>,
}

pub type Warning = String; // stable snake_case codes only, never raw OS errors or paths

/// Reject terminal escapes, line breaks, and Unicode controls that can
/// reverse the apparent order of extensions or hide part of a displayed name.
pub fn safe_display(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(c,
        '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
        '\u{2028}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}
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
