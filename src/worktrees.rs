//! Read-only Git worktree and local branch health inspector.
//! Never writes to `.git`, never accesses the network, and never deletes
//! branches or worktrees. All Git commands run offline inside a private Job.
use crate::{
    git_check::{
        self, Git, GitProbe, State, ahead_behind, bounded_with, clean_ref_text, has_custom_config,
        installed, invoke, invoke_limit, invoke_with_input, ordinary, resolve_base_ref,
        valid_git_root,
    },
    report::size,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use taskfoot::{
    contracts::{Budget, safe_display},
    disk::{self, Progress},
};

const MAX_WORKTREES: usize = 64;
const MAX_BRANCHES: usize = 64;
const MAX_PATCH_CHECKS: usize = 16;

#[derive(Debug, Clone, Serialize)]
pub struct EcoSize {
    pub logical: u64,
    pub allocated: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateCache {
    pub kind: String,
    pub label: String,
    pub worktree_count: usize,
    pub total_logical: u64,
    pub total_allocated: u64,
    pub duplicate_logical: u64,
    pub duplicate_allocated: u64,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeEntry {
    pub path: String,
    pub name: String,
    pub is_main: bool,
    pub is_current: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub head: String,
    pub detached: bool,
    pub bare: bool,
    pub missing: bool,
    pub prunable: bool,
    pub locked: bool,
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nested_in: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub upstream_gone: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<usize>,
    pub merged_by_ancestry: bool,
    pub merged_by_patch: bool,
    pub git: Git,
    pub git_summary: String,
    pub scan_complete: bool,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub artifact_logical: u64,
    pub artifact_allocated: u64,
    pub source_logical: u64,
    pub ecosystems: BTreeMap<String, EcoSize>,
    pub grade: &'static str,
    pub status_code: &'static str,
    pub status_label: String,
    pub advice: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_cmd: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BranchEntry {
    pub name: String,
    pub head: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub upstream_gone: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<usize>,
    pub merged_by_ancestry: bool,
    pub merged_by_patch: bool,
    pub grade: &'static str,
    pub status_code: &'static str,
    pub status_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_cmd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Summary {
    pub total_worktrees: usize,
    pub reclaimable_worktrees: usize,
    pub reclaimable_logical: u64,
    pub reclaimable_allocated: u64,
    pub behind_worktrees: usize,
    pub dirty_worktrees: usize,
    pub total_logical: u64,
    pub total_allocated: u64,
    pub artifact_logical: u64,
    pub artifact_allocated: u64,
    pub duplicate_artifact_logical: u64,
    pub duplicate_artifact_allocated: u64,
    pub unattached_branches: usize,
    pub reclaimable_branches: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeReport {
    pub schema_version: u32,
    pub inspected_root: String,
    pub repo_root: String,
    pub repo_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    pub discovered_from_parent: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_repos: Vec<String>,
    pub worktrees: Vec<WorktreeEntry>,
    pub branches: Vec<BranchEntry>,
    pub duplicate_caches: Vec<DuplicateCache>,
    pub summary: Summary,
    pub truncated_worktrees: bool,
    pub truncated_branches: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, Default)]
struct RawWorktree {
    path: PathBuf,
    head_full: String,
    head_short: String,
    branch: Option<String>,
    detached: bool,
    bare: bool,
    locked: bool,
    prunable: bool,
}

#[derive(Debug, Clone)]
struct RawBranch {
    name: String,
    head: String,
    upstream: Option<String>,
    upstream_gone: bool,
    committed_at: Option<String>,
}

struct GitMeta {
    base_ref: Option<String>,
    raw_worktrees: Vec<RawWorktree>,
    raw_branches: Vec<RawBranch>,
    truncated_worktrees: bool,
    truncated_branches: bool,
    wt_stats: Vec<RefStats>,
    branch_stats: Vec<(RawBranch, RefStats)>,
    custom_config: bool,
}

#[derive(Debug, Default, Clone)]
struct RefStats {
    ahead: Option<usize>,
    behind: Option<usize>,
    merged_by_ancestry: bool,
    merged_by_patch: bool,
}

fn normalize_win_path(raw: &str) -> PathBuf {
    let text = raw.replace('/', "\\");
    PathBuf::from(text)
}

fn normalized_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    s.trim_end_matches('\\').to_ascii_lowercase()
}

fn folder_label(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty() && safe_display(s))
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn safe_shell_arg(value: &str) -> Option<String> {
    if value.is_empty()
        || value.len() > 1024
        || !safe_display(value)
        || value.contains(['"', '`', '$', '\r', '\n', '\0'])
    {
        return None;
    }
    Some(format!("\"{value}\""))
}

fn worktree_remove_cmd(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let quoted = safe_shell_arg(&text)?;
    Some(format!("git worktree remove -- {quoted}"))
}

fn branch_delete_cmd(branch: &str, force: bool) -> Option<String> {
    let quoted = safe_shell_arg(branch)?;
    let flag = if force { "-D" } else { "-d" };
    Some(format!("git branch {flag} -- {quoted}"))
}

fn resolve_repo(root: &Path) -> io::Result<(PathBuf, bool, Vec<String>)> {
    let abs = std::path::absolute(root)?;
    disk::directory_id(&abs)?;
    if valid_git_root(&abs) {
        return Ok((abs, false, vec![]));
    }
    let mut children = Vec::new();
    for entry in fs::read_dir(&abs)?.take(64) {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() && ordinary(&meta) && valid_git_root(&path) {
            children.push(path);
        }
    }
    children.sort();
    let Some(first) = children.first().cloned() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "当前目录及直接子目录中未发现本地 Git 仓库",
        ));
    };
    let other_repos = children
        .iter()
        .skip(1)
        .take(8)
        .map(|p| folder_label(p))
        .collect();
    Ok((first, true, other_repos))
}

fn parse_worktrees_nul(bytes: &[u8]) -> (Vec<RawWorktree>, bool) {
    let mut out = Vec::new();
    let mut current: Option<RawWorktree> = None;
    let mut truncated = false;
    for chunk in bytes.split(|&b| b == 0) {
        if chunk.is_empty() {
            if let Some(wt) = current.take()
                && !wt.path.as_os_str().is_empty()
            {
                if out.len() >= MAX_WORKTREES {
                    truncated = true;
                    break;
                }
                out.push(wt);
            }
            continue;
        }
        let Ok(line) = std::str::from_utf8(chunk) else {
            continue;
        };
        apply_porcelain_field(line, &mut current);
    }
    if let Some(wt) = current
        && !wt.path.as_os_str().is_empty()
    {
        if out.len() < MAX_WORKTREES {
            out.push(wt);
        } else {
            truncated = true;
        }
    }
    (out, truncated)
}

fn parse_worktrees_lines(bytes: &[u8]) -> (Vec<RawWorktree>, bool) {
    let mut out = Vec::new();
    let mut current: Option<RawWorktree> = None;
    let mut truncated = false;
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (out, false);
    };
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(wt) = current.take()
                && !wt.path.as_os_str().is_empty()
            {
                if out.len() >= MAX_WORKTREES {
                    truncated = true;
                    break;
                }
                out.push(wt);
            }
            continue;
        }
        apply_porcelain_field(line, &mut current);
    }
    if let Some(wt) = current
        && !wt.path.as_os_str().is_empty()
    {
        if out.len() < MAX_WORKTREES {
            out.push(wt);
        } else {
            truncated = true;
        }
    }
    (out, truncated)
}

fn apply_porcelain_field(line: &str, current: &mut Option<RawWorktree>) {
    if let Some(path) = line.strip_prefix("worktree ") {
        let mut wt = RawWorktree::default();
        if safe_display(path) {
            wt.path = normalize_win_path(path);
        }
        *current = Some(wt);
        return;
    }
    let Some(wt) = current.as_mut() else {
        return;
    };
    if let Some(oid) = line.strip_prefix("HEAD ") {
        let oid = oid.trim();
        if oid.bytes().all(|b| b.is_ascii_hexdigit()) && oid.len() >= 7 {
            wt.head_full = oid.to_owned();
            wt.head_short = oid[..7].to_owned();
        }
    } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
        if safe_display(b) && b.len() <= 240 {
            wt.branch = Some(b.to_owned());
        }
    } else if line == "detached" {
        wt.detached = true;
    } else if line == "bare" {
        wt.bare = true;
    } else if line == "locked" || line.starts_with("locked ") {
        wt.locked = true;
    } else if line == "prunable" || line.starts_with("prunable ") {
        wt.prunable = true;
    }
}

fn parse_branches(bytes: &[u8]) -> (Vec<RawBranch>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (out, false);
    };
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\0').collect();
        if parts.len() < 6 {
            continue;
        }
        let name = parts[0];
        let head = parts[1];
        if name.is_empty() || !safe_display(name) || name.len() > 240 || !safe_display(head) {
            continue;
        }
        if out.len() >= MAX_BRANCHES * 2 {
            truncated = true;
            break;
        }
        let upstream =
            (!parts[2].is_empty() && safe_display(parts[2])).then(|| parts[2].to_owned());
        let upstream_gone = parts[3].trim() == "gone";
        let committed_at =
            (!parts[4].is_empty() && safe_display(parts[4])).then(|| parts[4].to_owned());
        out.push(RawBranch {
            name: name.to_owned(),
            head: head.to_owned(),
            upstream,
            upstream_gone,
            committed_at,
        });
    }
    (out, truncated)
}

fn first_patch_id(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let first = text.lines().next()?.split_whitespace().next()?;
    (first.len() >= 16 && first.bytes().all(|b| b.is_ascii_hexdigit())).then(|| first.to_owned())
}

fn check_merged_by_patch(
    probe: &GitProbe,
    git: &Path,
    repo: &Path,
    base: &str,
    target: &str,
    ahead: usize,
) -> bool {
    if ahead == 0 || ahead > 64 {
        return false;
    }
    // 1) `git cherry` detects rebase, cherry-pick, and 1-commit squash merges offline.
    if let Some((0, out)) = invoke(probe, git, repo, &["cherry", base, target])
        && let Ok(text) = std::str::from_utf8(&out)
    {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        if let Some(first) = lines.next()
            && first.starts_with("- ")
            && lines.all(|l| l.starts_with("- "))
        {
            return true;
        }
    }
    // 2) Multi-commit GitHub Squash & Merge detection (100% read-only):
    //    Compute the branch's squashed diff patch-id from merge-base..target
    //    and compare against recent commits on base since merge-base.
    let Some((0, mb_out)) = invoke(probe, git, repo, &["merge-base", base, target]) else {
        return false;
    };
    let Some(mb) = clean_ref_text(&mb_out) else {
        return false;
    };
    let Some((0, diff_bytes)) = invoke_limit(
        probe,
        git,
        repo,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            &mb,
            target,
        ],
        1_048_576,
    ) else {
        return false;
    };
    if diff_bytes.is_empty() {
        return true;
    }
    let Some((0, target_pid_out)) = invoke_with_input(
        probe,
        git,
        repo,
        &["patch-id", "--stable"],
        &diff_bytes,
        65_536,
    ) else {
        return false;
    };
    let Some(target_pid) = first_patch_id(&target_pid_out) else {
        return false;
    };
    let range = format!("{mb}..{base}");
    let Some((0, log_bytes)) = invoke_limit(
        probe,
        git,
        repo,
        &[
            "log",
            "-n",
            "30",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--first-parent",
            "-p",
            &range,
        ],
        4 * 1024 * 1024,
    ) else {
        return false;
    };
    if log_bytes.is_empty() {
        return false;
    }
    let Some((0, base_pids_out)) = invoke_with_input(
        probe,
        git,
        repo,
        &["patch-id", "--stable"],
        &log_bytes,
        262_144,
    ) else {
        return false;
    };
    let Ok(base_pids) = std::str::from_utf8(&base_pids_out) else {
        return false;
    };
    base_pids
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .any(|pid| pid == target_pid)
}

fn collect_git_meta(repo: &Path) -> Option<GitMeta> {
    let root = repo.to_path_buf();
    bounded_with(Duration::from_secs(8), move |probe| {
        let git = installed()?;
        if has_custom_config(&probe, &git, &root)? {
            return Some(GitMeta {
                base_ref: None,
                raw_worktrees: vec![],
                raw_branches: vec![],
                truncated_worktrees: false,
                truncated_branches: false,
                wt_stats: vec![],
                branch_stats: vec![],
                custom_config: true,
            });
        }
        let (raw_worktrees, truncated_worktrees) = if let Some((0, out)) = invoke(
            &probe,
            &git,
            &root,
            &["worktree", "list", "--porcelain", "-z"],
        ) {
            parse_worktrees_nul(&out)
        } else if let Some((0, out)) =
            invoke(&probe, &git, &root, &["worktree", "list", "--porcelain"])
        {
            parse_worktrees_lines(&out)
        } else {
            return None;
        };

        let (raw_branches, truncated_branches) = invoke(
            &probe,
            &git,
            &root,
            &[
                "for-each-ref",
                "--format=%(refname:short)%00%(objectname:short=7)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:iso-strict)%00%(worktreepath)",
                "refs/heads",
            ],
        )
        .filter(|(c, _)| *c == 0)
        .map(|(_, out)| parse_branches(&out))
        .unwrap_or_default();

        let base_ref = resolve_base_ref(&probe, &git, &root)
            .or_else(|| raw_worktrees.first().and_then(|wt| wt.branch.clone()));
        let base_short = base_ref
            .as_deref()
            .map(|b| b.strip_prefix("origin/").unwrap_or(b));

        let mut patch_budget = MAX_PATCH_CHECKS;
        let mut wt_stats = Vec::with_capacity(raw_worktrees.len());
        for (idx, wt) in raw_worktrees.iter().enumerate() {
            let mut stats = RefStats::default();
            let target = wt
                .branch
                .as_deref()
                .map(|b| format!("refs/heads/{b}"))
                .or_else(|| (!wt.head_full.is_empty()).then(|| wt.head_full.clone()));
            if let (Some(base), Some(target)) = (base_ref.as_deref(), target.as_deref())
                && let Some((behind, ahead)) = ahead_behind(&probe, &git, &root, base, target)
            {
                stats.behind = Some(behind);
                stats.ahead = Some(ahead);
                let is_base_branch = wt.branch.as_deref() == base_short;
                if idx > 0 && !is_base_branch {
                    stats.merged_by_ancestry = ahead == 0;
                    if !stats.merged_by_ancestry && ahead > 0 && patch_budget > 0 {
                        patch_budget -= 1;
                        stats.merged_by_patch =
                            check_merged_by_patch(&probe, &git, &root, base, target, ahead);
                    }
                }
            }
            wt_stats.push(stats);
        }

        let attached: HashMap<String, ()> = raw_worktrees
            .iter()
            .filter_map(|wt| wt.branch.clone().map(|b| (b, ())))
            .collect();
        let mut branch_stats = Vec::new();
        for branch in raw_branches
            .iter()
            .filter(|b| !attached.contains_key(&b.name))
        {
            if branch_stats.len() >= MAX_BRANCHES {
                break;
            }
            let mut stats = RefStats::default();
            if let Some(base) = base_ref.as_deref() {
                let target = format!("refs/heads/{}", branch.name);
                if let Some((behind, ahead)) = ahead_behind(&probe, &git, &root, base, &target) {
                    stats.behind = Some(behind);
                    stats.ahead = Some(ahead);
                    let is_base_branch = Some(branch.name.as_str()) == base_short;
                    if !is_base_branch {
                        stats.merged_by_ancestry = ahead == 0;
                        if !stats.merged_by_ancestry && ahead > 0 && patch_budget > 0 {
                            patch_budget -= 1;
                            stats.merged_by_patch =
                                check_merged_by_patch(&probe, &git, &root, base, &target, ahead);
                        }
                    }
                }
            }
            branch_stats.push((branch.clone(), stats));
        }

        Some(GitMeta {
            base_ref,
            raw_worktrees,
            raw_branches,
            truncated_worktrees,
            truncated_branches,
            wt_stats,
            branch_stats,
            custom_config: false,
        })
    })
}

fn artifact_ecosystems(raw: &BTreeMap<String, EcoSize>) -> (u64, u64) {
    let mut logical = 0u64;
    let mut allocated = 0u64;
    for (k, v) in raw {
        if matches!(k.as_str(), "rust" | "node" | "venv" | "pycache") {
            logical = logical.saturating_add(v.logical);
            allocated = allocated.saturating_add(v.allocated);
        }
    }
    (logical, allocated)
}

fn eco_label_and_advice(kind: &str, count: usize, total: u64, dup: u64) -> (&'static str, String) {
    let total_s = size(total);
    let dup_s = size(dup);
    match kind {
        "rust" => (
            "Rust target/",
            format!(
                "检测到 {count} 个工作树各自保留独立的 Rust target/（共 {total_s}，重复约 {dup_s}）。可在环境变量或 .cargo/config.toml 中配置共享 CARGO_TARGET_DIR，或使用 taskfoot run --cargo-target 隔离单次构建。"
            ),
        ),
        "node" => (
            "Node node_modules/",
            format!(
                "检测到 {count} 个工作树各自保留独立的 node_modules/（共 {total_s}，重复约 {dup_s}）。建议改用 pnpm 或 Bun 全局内容寻址存储，减少多工作树重复占用。"
            ),
        ),
        "venv" => (
            "Python 虚拟环境",
            format!(
                "检测到 {count} 个工作树各自保留 Python 虚拟环境（共 {total_s}，重复约 {dup_s}）。可考虑使用 uv 共享全局包缓存或按需复用环境。"
            ),
        ),
        _ => (
            "Python 字节码",
            format!(
                "检测到 {count} 个工作树均存在 __pycache__（共 {total_s}，重复约 {dup_s}），可随时安全重建。"
            ),
        ),
    }
}

/// Inspect a local Git repository (or a workspace folder containing one) and
/// return a read-only worktree, branch drift, and duplicate-cache health report.
pub fn inspect(root: &Path, progress: Option<&Progress>) -> io::Result<WorktreeReport> {
    let inspected_abs = std::path::absolute(root)?;
    let inspected_key = normalized_key(&inspected_abs);
    let (repo_root, discovered_from_parent, other_repos) = resolve_repo(&inspected_abs)?;
    if progress.is_some_and(Progress::cancelled) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let meta = collect_git_meta(&repo_root)
        .ok_or_else(|| io::Error::other("无法调用本机已安装的 Git，或检查超时"))?;
    if meta.custom_config {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "仓库包含自定义 Git filter、diff.external 或 include 配置，出于只读安全策略已跳过检查",
        ));
    }

    let branch_lookup: HashMap<String, &RawBranch> = meta
        .raw_branches
        .iter()
        .map(|b| (b.name.clone(), b))
        .collect();
    let base_label = meta.base_ref.as_deref().unwrap_or("基准分支");

    let mut worktrees = Vec::with_capacity(meta.raw_worktrees.len());
    let mut norm_paths = Vec::with_capacity(meta.raw_worktrees.len());
    let mut notes = Vec::new();
    if discovered_from_parent {
        notes.push(format!(
            "当前目录不是 Git 仓库，已自动检查子仓库 {}。",
            folder_label(&repo_root)
        ));
    }
    if !other_repos.is_empty() {
        notes.push(format!(
            "同一目录下还有其他本地仓库未展开：{}。",
            other_repos.join("、")
        ));
    }

    let scan_budget = Budget {
        max_entries: 150_000,
        max_duration: Duration::from_secs(4),
    };

    for (idx, (raw, stats)) in meta
        .raw_worktrees
        .iter()
        .zip(meta.wt_stats.iter())
        .enumerate()
    {
        if progress.is_some_and(Progress::cancelled) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let is_main = idx == 0;
        let norm = normalized_key(&raw.path);
        let is_current = norm == inspected_key;
        let exists = raw.path.is_dir();
        let missing = !exists;
        let verified = exists && disk::directory_id(&raw.path).is_ok();
        let git = if missing || raw.bare {
            Git::new(State::NotChecked)
        } else if verified {
            git_check::inspect_worktree(&raw.path)
        } else {
            Git::new(State::Unknown)
        };

        let mut scan_complete = false;
        let mut logical_bytes = 0u64;
        let mut allocated_bytes = 0u64;
        let mut ecosystems = BTreeMap::new();
        if verified && !raw.bare {
            match disk::interactive_bounded(&raw.path, scan_budget, progress) {
                Ok(inv) => {
                    scan_complete = inv.scan.complete;
                    logical_bytes = inv.scan.logical_bytes;
                    allocated_bytes = inv.stats.allocated_bytes.unwrap_or(inv.scan.logical_bytes);
                    for (k, v) in inv.insights.ecosystems {
                        if k != "worktrees" {
                            ecosystems.insert(
                                k.to_owned(),
                                EcoSize {
                                    logical: v.logical,
                                    allocated: v.allocated.unwrap_or(v.logical),
                                    files: v.files,
                                },
                            );
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(_) => {}
            }
        }

        let binfo = raw
            .branch
            .as_deref()
            .and_then(|b| branch_lookup.get(b).copied());
        let upstream = binfo.and_then(|b| b.upstream.clone());
        let upstream_gone = binfo.is_some_and(|b| b.upstream_gone);
        let committed_at = binfo.and_then(|b| b.committed_at.clone());

        let (grade, status_code, status_label, advice, cleanup_cmd) = classify_worktree(
            raw,
            stats,
            is_main,
            is_current,
            missing,
            verified,
            git,
            upstream_gone,
            base_label,
        );

        let (art_l, art_a) = artifact_ecosystems(&ecosystems);
        norm_paths.push(norm);
        worktrees.push(WorktreeEntry {
            path: raw.path.to_string_lossy().into_owned(),
            name: folder_label(&raw.path),
            is_main,
            is_current,
            branch: raw.branch.clone(),
            head: if raw.head_short.is_empty() {
                "unborn".into()
            } else {
                raw.head_short.clone()
            },
            detached: raw.detached,
            bare: raw.bare,
            missing,
            prunable: raw.prunable,
            locked: raw.locked,
            verified,
            nested_in: None,
            upstream,
            upstream_gone,
            committed_at,
            ahead: stats.ahead,
            behind: stats.behind,
            merged_by_ancestry: stats.merged_by_ancestry,
            merged_by_patch: stats.merged_by_patch,
            git,
            git_summary: git.summary(),
            scan_complete,
            logical_bytes,
            allocated_bytes,
            artifact_logical: art_l,
            artifact_allocated: art_a,
            source_logical: logical_bytes.saturating_sub(art_l),
            ecosystems,
            grade,
            status_code,
            status_label,
            advice,
            cleanup_cmd,
        });
    }

    // Deduplicate nested worktrees (e.g. Orca child worktrees inside the main worktree)
    // so parent totals and duplicate-cache sums never double-count children.
    let mut direct_parent: Vec<Option<usize>> = vec![None; worktrees.len()];
    for i in 0..worktrees.len() {
        let mut best: Option<(usize, usize)> = None;
        for j in 0..worktrees.len() {
            if i == j {
                continue;
            }
            let prefix = format!("{}\\", norm_paths[j]);
            if norm_paths[i].starts_with(&prefix) {
                let len = norm_paths[j].len();
                if best.is_none_or(|(_, bl)| len > bl) {
                    best = Some((j, len));
                }
            }
        }
        if let Some((parent_idx, _)) = best {
            direct_parent[i] = Some(parent_idx);
            worktrees[i].nested_in = Some(worktrees[parent_idx].name.clone());
        }
    }
    let raw_totals: Vec<(u64, u64)> = worktrees
        .iter()
        .map(|w| (w.logical_bytes, w.allocated_bytes))
        .collect();
    for (child_idx, parent_opt) in direct_parent.iter().enumerate() {
        let Some(parent_idx) = *parent_opt else {
            continue;
        };
        let (cl, ca) = raw_totals[child_idx];
        let parent = &mut worktrees[parent_idx];
        parent.logical_bytes = parent.logical_bytes.saturating_sub(cl);
        parent.allocated_bytes = parent.allocated_bytes.saturating_sub(ca);
        // Note: `disk::interactive` already tags nested linked worktrees under
        // the `"worktrees"` ecology kind instead of `"rust"`/`"node"`, so the
        // parent's artifact ecosystem counts already exclude nested children.
        parent.source_logical = parent.logical_bytes.saturating_sub(parent.artifact_logical);
    }

    // Cross-worktree duplicate build cache detection.
    let mut duplicate_caches = Vec::new();
    for kind in ["rust", "node", "venv", "pycache"] {
        let mut count = 0usize;
        let mut total_l = 0u64;
        let mut total_a = 0u64;
        let mut max_l = 0u64;
        let mut max_a = 0u64;
        for wt in &worktrees {
            if let Some(eco) = wt.ecosystems.get(kind)
                && eco.logical > 0
            {
                count += 1;
                total_l = total_l.saturating_add(eco.logical);
                total_a = total_a.saturating_add(eco.allocated);
                max_l = max_l.max(eco.logical);
                max_a = max_a.max(eco.allocated);
            }
        }
        if count >= 2 {
            let dup_l = total_l.saturating_sub(max_l);
            let dup_a = total_a.saturating_sub(max_a);
            let (label, advice) = eco_label_and_advice(kind, count, total_a, dup_a);
            duplicate_caches.push(DuplicateCache {
                kind: kind.to_owned(),
                label: label.to_owned(),
                worktree_count: count,
                total_logical: total_l,
                total_allocated: total_a,
                duplicate_logical: dup_l,
                duplicate_allocated: dup_a,
                advice,
            });
        }
    }
    duplicate_caches.sort_by_key(|b| std::cmp::Reverse(b.duplicate_logical));

    // Unattached local branches.
    let mut branches = Vec::with_capacity(meta.branch_stats.len());
    for (raw, stats) in &meta.branch_stats {
        let (grade, status_code, status_label, cleanup_cmd) =
            classify_branch(raw, stats, base_label);
        branches.push(BranchEntry {
            name: raw.name.clone(),
            head: raw.head.clone(),
            upstream: raw.upstream.clone(),
            upstream_gone: raw.upstream_gone,
            committed_at: raw.committed_at.clone(),
            ahead: stats.ahead,
            behind: stats.behind,
            merged_by_ancestry: stats.merged_by_ancestry,
            merged_by_patch: stats.merged_by_patch,
            grade,
            status_code,
            status_label,
            cleanup_cmd,
        });
    }
    branches.sort_by_key(|b| {
        let rank = match b.grade {
            "green" => 0,
            "amber" => 1,
            _ => 2,
        };
        (rank, b.name.clone())
    });

    // Sort worktrees: main first, then reclaimable green, amber drift, red active/dirty.
    worktrees.sort_by(|a, b| {
        let rank = |w: &WorktreeEntry| match (w.is_main, w.grade) {
            (true, _) => 0,
            (false, "green") => 1,
            (false, "amber") => 2,
            _ => 3,
        };
        rank(a)
            .cmp(&rank(b))
            .then(b.allocated_bytes.cmp(&a.allocated_bytes))
            .then(a.name.cmp(&b.name))
    });

    let mut summary = Summary {
        total_worktrees: worktrees.len(),
        unattached_branches: branches.len(),
        reclaimable_branches: branches.iter().filter(|b| b.grade == "green").count(),
        ..Summary::default()
    };
    for wt in &worktrees {
        summary.total_logical = summary.total_logical.saturating_add(wt.logical_bytes);
        summary.total_allocated = summary.total_allocated.saturating_add(wt.allocated_bytes);
        summary.artifact_logical = summary.artifact_logical.saturating_add(wt.artifact_logical);
        summary.artifact_allocated = summary
            .artifact_allocated
            .saturating_add(wt.artifact_allocated);
        if wt.grade == "green" {
            summary.reclaimable_worktrees += 1;
            summary.reclaimable_logical =
                summary.reclaimable_logical.saturating_add(wt.logical_bytes);
            summary.reclaimable_allocated = summary
                .reclaimable_allocated
                .saturating_add(wt.allocated_bytes);
        }
        if wt.behind.unwrap_or(0) > 0 {
            summary.behind_worktrees += 1;
        }
        if wt.git.state == State::Dirty {
            summary.dirty_worktrees += 1;
        }
    }
    for dup in &duplicate_caches {
        summary.duplicate_artifact_logical = summary
            .duplicate_artifact_logical
            .saturating_add(dup.duplicate_logical);
        summary.duplicate_artifact_allocated = summary
            .duplicate_artifact_allocated
            .saturating_add(dup.duplicate_allocated);
    }

    let main_repo_root = worktrees
        .iter()
        .find(|w| w.is_main)
        .map(|w| w.path.clone())
        .unwrap_or_else(|| repo_root.to_string_lossy().into_owned());
    let repo_name = folder_label(Path::new(&main_repo_root));

    Ok(WorktreeReport {
        schema_version: 1,
        inspected_root: inspected_abs.to_string_lossy().into_owned(),
        repo_root: main_repo_root,
        repo_name,
        base_ref: meta.base_ref,
        discovered_from_parent,
        other_repos,
        worktrees,
        branches,
        duplicate_caches,
        summary,
        truncated_worktrees: meta.truncated_worktrees,
        truncated_branches: meta.truncated_branches,
        notes,
    })
}

#[allow(clippy::too_many_arguments)]
fn classify_worktree(
    raw: &RawWorktree,
    stats: &RefStats,
    is_main: bool,
    is_current: bool,
    missing: bool,
    verified: bool,
    git: Git,
    upstream_gone: bool,
    base: &str,
) -> (&'static str, &'static str, String, String, Option<String>) {
    if !is_main && (missing || raw.prunable) {
        return (
            "green",
            "prunable",
            "目录已缺失 · 可清理登记".into(),
            "工作树目录已不存在，可运行 git worktree prune 清理残留登记记录。".into(),
            Some("git worktree prune".into()),
        );
    }
    if is_main {
        if git.state == State::Dirty {
            return (
                "red",
                "main_dirty",
                "主工作树 · 有未提交改动".into(),
                "主工作树存在未提交改动，请先提交、暂存或复核后再切换分支。".into(),
                None,
            );
        }
        if git.holds() && !raw.bare {
            return (
                "red",
                "main_unknown",
                "主工作树 · 状态未确认".into(),
                "未能完整核验主工作树 Git 状态，请保留并手动核对。".into(),
                None,
            );
        }
        if let Some(b) = stats.behind
            && b > 0
        {
            return (
                "amber",
                "main_behind",
                format!("主工作树 · 落后 {base} {b} 版"),
                format!("本地主分支已落后 {base} {b} 个提交，开新任务前建议先拉取同步。"),
                None,
            );
        }
        return (
            "base",
            "main_synced",
            "主工作树 · 已同步".into(),
            "作为仓库主工作树保留；可作为新建子工作树的基准。".into(),
            None,
        );
    }

    if !verified {
        return (
            "red",
            "unverified",
            "路径未通过校验 · 保留".into(),
            "该工作树路径不是本地普通 NTFS 目录或含重解析点，出于安全策略保持保留。".into(),
            None,
        );
    }
    if git.state == State::Dirty {
        return (
            "red",
            "dirty",
            "有未提交改动 · 保留".into(),
            "包含未提交或未跟踪文件，切勿直接删除；请先确认是否需要提交或暂存。".into(),
            None,
        );
    }
    if git.holds() {
        return (
            "red",
            "git_unknown",
            "Git 状态未确认 · 保留".into(),
            "存在子模块、跳过索引项或超时等限制，无法确认干净状态，建议保留。".into(),
            None,
        );
    }
    if raw.locked {
        return (
            "amber",
            "locked",
            "工作树已锁定 · 保留".into(),
            "该工作树已被 git worktree lock 锁定，如需回收请先人工核对并解锁。".into(),
            None,
        );
    }
    if stats.merged_by_ancestry || stats.merged_by_patch {
        let squash = stats.merged_by_patch && !stats.merged_by_ancestry;
        let code = if raw.detached {
            "detached_merged"
        } else if squash {
            "squash_merged"
        } else {
            "merged_reclaimable"
        };
        let label = if raw.detached {
            "游离 HEAD（已合入）· 可回收".into()
        } else if squash {
            "补丁已合入（Squash）· 可回收".into()
        } else {
            "已合入且干净 · 可回收".into()
        };
        let mut advice = if squash {
            format!(
                "该分支改动补丁已在 {base} 中找到且工作区干净，推测已通过 Squash / Rebase 合入，可复核后移除。"
            )
        } else {
            format!("提交已全部合入 {base} 且工作区干净，可安全移除工作树释放构建缓存。")
        };
        if is_current {
            advice.push_str("（当前正位于此目录，移除前请先切回主工作树）");
        }
        return ("green", code, label, advice, worktree_remove_cmd(&raw.path));
    }
    if raw.detached {
        return (
            "amber",
            "detached",
            "游离 HEAD · 清理前请确认".into(),
            "工作树处于游离 HEAD 状态且未检测到合入记录，请先核对提交历史。".into(),
            None,
        );
    }
    let ahead = stats.ahead.unwrap_or(0);
    let behind = stats.behind.unwrap_or(0);
    if ahead > 0 {
        if upstream_gone {
            return (
                "amber",
                "upstream_gone",
                format!("远程上游已删 · 领先 {ahead} 版"),
                format!(
                    "远端分支已删除，但本地仍有 {ahead} 个提交未在 {base} 中直接匹配；若系冲突后 Squash 合入，请人工核对后再移除。"
                ),
                None,
            );
        }
        let label = if behind > 0 {
            format!("领先 {ahead} 版 · 落后 {behind} 版")
        } else {
            format!("领先 {ahead} 版未合入 · 保留")
        };
        let advice = if behind > 0 {
            format!(
                "分支既有未合入提交又落后 {base} {behind} 版，建议尽快 rebase 或合入以防漂移扩大。"
            )
        } else {
            format!("存在 {ahead} 个未合入 {base} 的本地提交，请保留并确认是否继续开发或发起 PR。")
        };
        return (
            "red",
            if behind > 0 {
                "diverged"
            } else {
                "unmerged_ahead"
            },
            label,
            advice,
            None,
        );
    }
    if behind > 0 {
        return (
            "amber",
            "behind_base",
            format!("落后 {base} {behind} 版 · 建议同步"),
            format!("该工作树已落后 {base} {behind} 个提交，在此之上继续开发易引发合并冲突。"),
            None,
        );
    }
    (
        "amber",
        "active",
        "未检测到基准分支 · 请核对".into(),
        "未识别到对比基准（如 origin/main），请人工核对分支状态。".into(),
        None,
    )
}

fn classify_branch(
    raw: &RawBranch,
    stats: &RefStats,
    base: &str,
) -> (&'static str, &'static str, String, Option<String>) {
    if stats.merged_by_ancestry {
        return (
            "green",
            "merged",
            format!("已合入 {base} · 可安全删除"),
            branch_delete_cmd(&raw.name, false),
        );
    }
    if stats.merged_by_patch {
        return (
            "green",
            "squash_merged",
            format!("补丁已合入 {base}（Squash）· 可删除"),
            branch_delete_cmd(&raw.name, true),
        );
    }
    let ahead = stats.ahead.unwrap_or(0);
    let behind = stats.behind.unwrap_or(0);
    if raw.upstream_gone {
        return (
            "amber",
            "upstream_gone",
            format!("远程上游已删 · 本地领先 {ahead} 版（请核对后清理）"),
            branch_delete_cmd(&raw.name, true),
        );
    }
    if ahead == 0 && behind > 0 {
        return ("amber", "behind", format!("落后 {base} {behind} 版"), None);
    }
    if ahead > 0 {
        return (
            "red",
            if behind > 0 { "diverged" } else { "unmerged" },
            if behind > 0 {
                format!("领先 {ahead} 版 · 落后 {behind} 版")
            } else {
                format!("领先 {ahead} 版未合入 · 保留")
            },
            None,
        );
    }
    ("amber", "unknown", "请人工核对".into(), None)
}

pub fn render(report: &WorktreeReport) -> String {
    let mut out = String::new();
    let base = report.base_ref.as_deref().unwrap_or("未检测到基准");
    let _ = writeln!(out, "Git 工作树体检  {}（基准 {}）", report.repo_name, base);
    let _ = writeln!(out, "主仓库路径      {}", report.repo_root);
    let _ = writeln!(
        out,
        "工作树汇总      共 {} 个 · 可回收 {} 个（约 {}） · 落后基准 {} 个 · 未提交改动 {} 个",
        report.summary.total_worktrees,
        report.summary.reclaimable_worktrees,
        size(report.summary.reclaimable_allocated),
        report.summary.behind_worktrees,
        report.summary.dirty_worktrees
    );
    let _ = writeln!(
        out,
        "空间与产物      工作树占用 {}（其中构建产物 {} · 跨工作树重复产物约 {}）",
        size(report.summary.total_allocated),
        size(report.summary.artifact_allocated),
        size(report.summary.duplicate_artifact_allocated)
    );
    for note in &report.notes {
        let _ = writeln!(out, "说明            {note}");
    }
    if !report.duplicate_caches.is_empty() {
        out.push_str("\n跨工作树重复构建缓存\n");
        for dup in &report.duplicate_caches {
            let _ = writeln!(
                out,
                "  {}  {} 处共 {}（重复约 {}）\n    {}",
                dup.label,
                dup.worktree_count,
                size(dup.total_allocated),
                size(dup.duplicate_allocated),
                dup.advice
            );
        }
    }
    out.push_str("\n工作树列表\n");
    for wt in &report.worktrees {
        let badge = match wt.grade {
            "base" => "[主]",
            "green" => "[可回收]",
            "amber" => "[留意]",
            _ => "[保留]",
        };
        let branch = wt.branch.as_deref().unwrap_or("游离 HEAD");
        let _ = writeln!(
            out,
            "  {badge} {}  ({} @ {})  {}  ·  {}",
            wt.name,
            branch,
            wt.head,
            size(wt.allocated_bytes),
            wt.status_label
        );
        let _ = writeln!(
            out,
            "    路径 {} · 构建产物 {} · Git {}",
            wt.path,
            size(wt.artifact_allocated),
            wt.git_summary
        );
        if let Some(cmd) = &wt.cleanup_cmd {
            let _ = writeln!(out, "    参考命令 {cmd}");
        }
    }
    if !report.branches.is_empty() {
        let _ = writeln!(
            out,
            "\n未挂载工作树的本地分支（共 {} 个，可清理 {} 个）",
            report.summary.unattached_branches, report.summary.reclaimable_branches
        );
        for b in &report.branches {
            let badge = match b.grade {
                "green" => "[可删]",
                "amber" => "[留意]",
                _ => "[保留]",
            };
            let _ = writeln!(out, "  {badge} {} ({})  {}", b.name, b.head, b.status_label);
            if let Some(cmd) = &b.cleanup_cmd {
                let _ = writeln!(out, "    参考命令 {cmd}");
            }
        }
    }
    out.push_str(
        "\n提示：仅只读检查本地 Git 索引与元数据，不联网抓取，也不会自动删除分支或工作树。\n若刚在 GitHub 合并 PR，可先执行 git fetch --prune 再重新体检。\n",
    );
    out
}

pub fn run(root: Option<&Path>, json: bool) -> i32 {
    let target = match root {
        Some(p) => p.to_path_buf(),
        None => match std::env::current_dir() {
            Ok(p) => p,
            Err(_) => {
                return crate::failure(json, 2, "invalid_root", "无法读取当前工作目录");
            }
        },
    };
    let report = match inspect(&target, None) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return crate::failure(
                json,
                2,
                "not_a_git_repo",
                "指定目录及直接子目录中未发现本地 Git 仓库",
            );
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            return crate::failure(
                json,
                2,
                "git_custom_configuration",
                "仓库包含自定义 Git 配置或权限受限，已拒绝检查",
            );
        }
        Err(_) => {
            return crate::failure(
                json,
                2,
                "worktree_inspect_failed",
                "无法完成 Git 工作树体检，请确认目录为本地 NTFS 普通目录且本机已安装 Git",
            );
        }
    };
    if json {
        match serde_json::to_string(&report) {
            Ok(text) => println!("{text}"),
            Err(_) => return crate::failure(true, 4, "serialize_failed", "无法输出 JSON 结果"),
        }
    } else {
        print!("{}", render(&report));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use uuid::Uuid;

    fn run_git(dir: &Path, args: &[&str]) {
        let git = installed().expect("installed git required for worktree tests");
        let status = Command::new(&git)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_AUTHOR_NAME", "TaskFoot Test")
            .env("GIT_AUTHOR_EMAIL", "test@taskfoot.local")
            .env("GIT_COMMITTER_NAME", "TaskFoot Test")
            .env("GIT_COMMITTER_EMAIL", "test@taskfoot.local")
            .args(args)
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {:?} failed in {:?}", args, dir);
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("taskfoot-wt-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_merged_dirty_squash_nested_and_duplicate_caches() {
        let sandbox = temp_root("full");
        let main_dir = sandbox.join("repo");
        fs::create_dir_all(&main_dir).unwrap();
        run_git(&main_dir, &["init", "-b", "main"]);
        fs::write(main_dir.join(".gitignore"), "target/\nchild-merged/\n").unwrap();
        fs::write(main_dir.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::create_dir_all(main_dir.join("src")).unwrap();
        fs::write(main_dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        run_git(&main_dir, &["add", "."]);
        run_git(&main_dir, &["commit", "-m", "initial"]);

        // Create a Rust target/ artifact in main worktree (4 KiB).
        fs::create_dir_all(main_dir.join("target/debug")).unwrap();
        fs::write(main_dir.join("target/debug/main.bin"), vec![1u8; 4096]).unwrap();

        // 1) Linked worktree nested INSIDE main (like Orca), merged & clean, with its own target/ (8 KiB).
        let nested_merged = main_dir.join("child-merged");
        run_git(
            &main_dir,
            &[
                "worktree",
                "add",
                "-b",
                "feat/merged",
                nested_merged.to_str().unwrap(),
            ],
        );
        fs::create_dir_all(nested_merged.join("target/debug")).unwrap();
        fs::write(nested_merged.join("target/debug/sub.bin"), vec![2u8; 8192]).unwrap();

        // 2) Sibling linked worktree with multi-commit work that gets Squash-merged into main,
        //    followed by another commit advancing main (tests pure read-only patch-id detector!).
        let squash_wt = sandbox.join("wt-squash");
        run_git(
            &main_dir,
            &[
                "worktree",
                "add",
                "-b",
                "feat/squashed",
                squash_wt.to_str().unwrap(),
            ],
        );
        fs::write(
            squash_wt.join("src/feature.rs"),
            "pub fn one() -> u32 { 1 }\n",
        )
        .unwrap();
        run_git(&squash_wt, &["add", "."]);
        run_git(&squash_wt, &["commit", "-m", "step 1"]);
        fs::write(
            squash_wt.join("src/feature.rs"),
            "pub fn one() -> u32 { 1 }\npub fn two() -> u32 { 2 }\n",
        )
        .unwrap();
        run_git(&squash_wt, &["add", "."]);
        run_git(&squash_wt, &["commit", "-m", "step 2"]);

        // Squash-merge feat/squashed into main and advance main with one more commit.
        run_git(&main_dir, &["merge", "--squash", "feat/squashed"]);
        run_git(&main_dir, &["commit", "-m", "feat: squashed PR (#42)"]);
        fs::write(main_dir.join("README.md"), "# Demo\n").unwrap();
        run_git(&main_dir, &["add", "README.md"]);
        run_git(&main_dir, &["commit", "-m", "docs: add readme"]);

        // 3) Sibling dirty worktree with uncommitted file.
        let dirty_wt = sandbox.join("wt-dirty");
        run_git(
            &main_dir,
            &[
                "worktree",
                "add",
                "-b",
                "feat/wip",
                dirty_wt.to_str().unwrap(),
            ],
        );
        fs::write(dirty_wt.join("scratch.txt"), "uncommitted work").unwrap();

        // 4) Unattached merged branch.
        run_git(&main_dir, &["branch", "chore/old-merged", "HEAD~1"]);

        // Inspect from the nested child worktree to confirm linked-worktree entry works too!
        let report = inspect(&nested_merged, None).expect("inspect worktrees");
        assert_eq!(report.summary.total_worktrees, 4);
        assert_eq!(report.base_ref.as_deref(), Some("main"));

        let main_entry = report.worktrees.iter().find(|w| w.is_main).unwrap();
        assert_eq!(main_entry.grade, "base");

        let merged_entry = report
            .worktrees
            .iter()
            .find(|w| w.branch.as_deref() == Some("feat/merged"))
            .unwrap();
        assert!(merged_entry.is_current);
        assert_eq!(merged_entry.nested_in.as_deref(), Some("repo"));
        assert!(merged_entry.merged_by_ancestry);
        assert_eq!(merged_entry.grade, "green");
        assert!(
            merged_entry
                .cleanup_cmd
                .as_deref()
                .is_some_and(|c| c.starts_with("git worktree remove -- "))
        );
        // Nested deduplication: main's rust target should NOT include child-merged's 8 KiB target.
        assert_eq!(main_entry.ecosystems["rust"].logical, 4096);
        assert_eq!(merged_entry.ecosystems["rust"].logical, 8192);

        let squash_entry = report
            .worktrees
            .iter()
            .find(|w| w.branch.as_deref() == Some("feat/squashed"))
            .unwrap();
        assert!(!squash_entry.merged_by_ancestry);
        assert!(
            squash_entry.merged_by_patch,
            "multi-commit GitHub squash merge should be detected offline via patch-id"
        );
        assert_eq!(squash_entry.grade, "green");
        assert_eq!(squash_entry.status_code, "squash_merged");

        let dirty_entry = report
            .worktrees
            .iter()
            .find(|w| w.branch.as_deref() == Some("feat/wip"))
            .unwrap();
        assert_eq!(dirty_entry.grade, "red");
        assert_eq!(dirty_entry.status_code, "dirty");
        assert!(dirty_entry.cleanup_cmd.is_none());

        // Cross-worktree duplicate Rust target/ detection.
        let rust_dup = report
            .duplicate_caches
            .iter()
            .find(|d| d.kind == "rust")
            .expect("should detect duplicate rust target across main and nested worktree");
        assert_eq!(rust_dup.worktree_count, 2);
        assert_eq!(rust_dup.total_logical, 4096 + 8192);
        assert_eq!(rust_dup.duplicate_logical, 4096);

        // Unattached merged branch.
        let old_branch = report
            .branches
            .iter()
            .find(|b| b.name == "chore/old-merged")
            .expect("should list unattached branch");
        assert_eq!(old_branch.grade, "green");
        assert!(old_branch.merged_by_ancestry);
        assert_eq!(
            old_branch.cleanup_cmd.as_deref(),
            Some("git branch -d -- \"chore/old-merged\"")
        );

        // Also test inspecting the parent container folder (sandbox) auto-discovers `repo`.
        let parent_report = inspect(&sandbox, None).expect("parent container discovery");
        assert!(parent_report.discovered_from_parent);
        assert_eq!(parent_report.summary.total_worktrees, 4);

        let _ = fs::remove_dir_all(&sandbox);
    }
}
