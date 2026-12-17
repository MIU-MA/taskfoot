//! Presentation only. A description is never permission to modify a file.
use super::{
    art::Icon,
    draw::*,
    model::{caution, size},
};
use taskfoot::{
    desktop,
    disk::{Hint, SpaceRow, safety::LocationProbe},
};

pub fn shape(row: &SpaceRow) -> Icon {
    let reason = &row.protected_by_reason;
    if reason.contains_key("database") || reason.contains_key("postgres_data") {
        Icon::Database
    } else if row.archive_bytes > 0 && row.archive_bytes == row.logical_bytes() {
        Icon::Archive
    } else if row.review_bytes() == 0
        && row.protected_by_reason.is_empty()
        && row
            .other_types
            .first()
            .is_some_and(|k| k.kind == Hint::Media)
    {
        Icon::Media
    } else if row.kind == "directory" {
        Icon::Folder
    } else {
        Icon::File
    }
}

pub fn advice(row: &SpaceRow, probe: Option<&LocationProbe>) -> (&'static str, Icon, Color) {
    if let Some(p) = probe {
        if p.warnings.contains("identity_changed") {
            return ("位置已变，重新扫描", Icon::Warn, AMBER);
        }
        if p.busy_files > 0 {
            return ("文件占用中，暂缓", Icon::Lock, AMBER);
        }
        if let Some(w) = caution(p) {
            return (w, Icon::Warn, AMBER);
        }
    }
    let decision = desktop::summary(row);
    let (icon, tone) = match decision {
        desktop::Advice::Incomplete => (Icon::Warn, AMBER),
        desktop::Advice::Keep(_) => (Icon::Shield, AMBER),
        desktop::Advice::Review(_) => (Icon::Search, TEAL),
        desktop::Advice::Other(_) => (Icon::Info, DIM),
    };
    (decision.label(), icon, tone)
}

pub fn breakdown(row: &SpaceRow) -> String {
    let mut parts = Vec::with_capacity(4);
    for (name, bytes) in [
        ("依赖", row.dependency_bytes),
        ("归档", row.archive_bytes),
        ("保护", row.protected_bytes()),
        ("未分类", row.other_bytes()),
    ] {
        if bytes > 0 {
            parts.push(format!("{name} {}", size(bytes)));
        }
    }
    if parts.is_empty() {
        return "文件长度 0 B".to_owned();
    }
    parts.join("   ·   ")
}

pub fn hint(row: &SpaceRow, p: Option<&LocationProbe>) -> String {
    if let Some(p) = p {
        if p.warnings.contains("identity_changed") {
            return "位置已变化，请重新扫描。".to_owned();
        }
        if p.busy_files > 0 {
            return format!("发现 {} 条共享冲突，请等待相关程序退出。", p.busy_files);
        }
        if let Some(note) = caution(p) {
            return note.to_owned();
        }
        return format!(
            "已检查 {} 个路径，未见共享冲突，仍需核对用途。",
            p.checked_paths
        );
    }
    if let Some(w) = row.warnings.iter().find(|&&w| w != "project_detected") {
        return format!("{}。请先核对完整依据。", desktop::explain(w));
    }
    if row.dependency_bytes > 0
        && row.protected_by_reason.keys().all(|&k| k == "source")
        && (row.warnings.contains(&"project_detected")
            || row.protected_by_reason.contains_key("source"))
    {
        return "保留项目文件，先核对依赖能否重装。".to_owned();
    }
    if !row.protected_by_reason.is_empty() {
        let reasons = row
            .protected_by_reason
            .keys()
            .map(|code| desktop::explain(code))
            .collect::<Vec<_>>()
            .join("、");
        return if row.kind == "directory" {
            format!("含{reasons}，请保留原目录。")
        } else {
            format!("保护原因    {reasons}，请保留。")
        };
    }
    if row.archive_bytes > 0 {
        return "归档可能包含唯一成果，核对其他可用副本前请保留。".to_owned();
    }
    if row.dependency_bytes > 0 {
        return "先核对项目清单和同级锁文件，确认依赖可重新安装。".to_owned();
    }
    desktop::guidance(row, false).to_owned()
}

/// Show a real relative example when it adds information to a directory
/// total. A missing example in a bounded ranking does not mean zero.
pub fn example(data: &taskfoot::disk::Inventory, row: &SpaceRow) -> Option<String> {
    if row.kind != "directory" {
        return None;
    }
    let relative = |path: &str| {
        path.split_once('/')
            .filter(|(top, _)| *top == row.path)
            .map(|(_, p)| p.to_owned())
    };
    if let Some(item) = data
        .review_groups
        .iter()
        .find(|g| g.path == row.path)
        .and_then(|g| g.largest_finding.as_ref())
        && let Some(path) = relative(&item.path)
    {
        return Some(format!("最大复核项   {}   ·   {}", size(item.bytes), path));
    }
    if row.review_bytes() == 0 && row.protected_by_reason.is_empty() {
        return data.other_files.iter().find_map(|f| {
            relative(&f.path).map(|p| format!("未分类示例   {}   ·   {}", size(f.bytes), p))
        });
    }
    None
}
