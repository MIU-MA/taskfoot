//! Current storage under the controlled runs root. Historical bills may refer
//! to the same session many times and are never summed.
use crate::{
    failure,
    ledger::{self, Source, Usage},
    report::{self, size},
    store,
};
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeSet, path::Path};
use taskfoot::{
    contracts::Budget,
    disk::{self, SpaceRow, safety::Seal},
    memory::ToolMemory,
};
use uuid::Uuid;

pub fn run(id: Option<Uuid>, top: usize, as_json: bool) -> i32 {
    if let Some(id) = id {
        return detail(id, as_json);
    }
    match store::runs_root() {
        Err(_) => failure(
            as_json,
            3,
            "invalid_history",
            "无法安全定位本机任务登记目录。",
        ),
        Ok(None) => {
            let (pools, complete) = crate::guard::audit();
            let warnings: Vec<_> = (!complete)
                .then_some("pool_unavailable")
                .into_iter()
                .collect();
            if as_json {
                println!(
                    "{}",
                    json!({"schema_version":1,"scope":"taskfoot_runs","read_only":true,
                    "complete":complete,"logical_bytes":0,"locations":0,"items":[],"warnings":warnings,"storage_pools":pools,"safe_bytes":null})
                )
            } else {
                println!("本机尚无任务登记目录。");
                show_pools(&pools);
                if !complete {
                    println!("注意        {}", explain("pool_unavailable"));
                }
            }
            if complete { 0 } else { 4 }
        }
        Ok(Some(path)) => overview(&path, top, as_json),
    }
}
#[derive(Serialize)]
struct Row {
    run_id: Option<Uuid>,
    label: Option<String>,
    logical_bytes: u64,
    shared: bool,
    warnings: Vec<&'static str>,
}
fn show_pools(pools: &[crate::guard::Area]) {
    if pools.is_empty() {
        return;
    }
    println!("指定存储区  含各任务专用目录和项目共享缓存。分区独立去重，不与上面相加。");
    for pool in pools {
        if let (Some(path), Some(bytes)) = (&pool.path, pool.logical_bytes) {
            println!(
                "  {:>14}  {}{}",
                size(bytes),
                path.display(),
                if pool.complete {
                    ""
                } else {
                    " · 部分结果"
                }
            );
        } else {
            println!("  存储区身份无法核验，大小未知。");
        }
    }
}
fn shared(row: &SpaceRow) -> bool {
    row.warnings.contains(&"shared_file") || row.protected_by_reason.contains_key("shared_file")
}
fn overview(path: &Path, top: usize, as_json: bool) -> i32 {
    let Ok(data) = disk::inventory_with_space(path, Budget::DEEP, top) else {
        return failure(as_json, 4, "scan_failed", "无法计量任务登记目录。");
    };
    let mut rows = Vec::new();
    for r in &data.space {
        let record = (|| {
            let id = Uuid::parse_str(&r.path).ok()?;
            if id.to_string() != r.path || r.kind != "directory" {
                return None;
            }
            let (dir, start) = store::registration(id).ok()?;
            (disk::directory_id(&dir.path).ok()? == r.identity).then_some(start)
        })();
        let mut warnings = r.warnings.clone();
        if record.is_none() {
            warnings.push("invalid_registration");
        }
        rows.push(Row {
            run_id: record.as_ref().map(|r| r.run_id),
            label: record.map(|r| r.label),
            logical_bytes: r.logical_bytes(),
            shared: shared(r),
            warnings,
        });
    }
    if disk::directory_id(path).ok() != Some(data.root_id) {
        return failure(as_json, 4, "identity_changed", "登记目录已变化，无法核对。");
    }
    let mut warnings = data.scan.warnings;
    if rows.iter().any(|r| r.run_id.is_none()) {
        warnings.push("invalid_registration".into());
    }
    let (pools, pools_complete) = crate::guard::audit();
    if !pools_complete {
        warnings.push("pool_unavailable".into());
    }
    let complete = data.scan.complete && rows.iter().all(|r| r.run_id.is_some()) && pools_complete;
    let locations = data.stats.location_count.unwrap_or_default();
    let total = data.scan.logical_bytes;
    let memory = ToolMemory::current();
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"scope":"taskfoot_runs","read_only":true,"complete":complete,
            "logical_bytes":total,"locations":locations,"items":rows,"storage_pools":pools,"warnings":warnings,"safe_bytes":null,
            "entries_seen":data.stats.entries_seen,"skipped_entries":data.scan.skipped_entries,"tool_memory":memory})
        );
    } else {
        println!(
            "任务登记区  已观察 {} · {} 处有留存 · 显示前 {} 处 · {}",
            size(total),
            locations,
            rows.len(),
            if complete {
                "完整计量"
            } else {
                "部分结果"
            }
        );
        println!(
            "范围        runs 内的专用目录、同卷隔离与记录文件，按身份去重。未叠加各轮历史账单。"
        );
        for row in &rows {
            if let (Some(id), Some(label)) = (row.run_id, &row.label) {
                println!(
                    "  {:>14}  {label}  ·  {id}{}",
                    size(row.logical_bytes),
                    if row.shared {
                        "  · 含共享文件"
                    } else {
                        ""
                    }
                );
            } else {
                println!("  {:>14}  登记无法核验，保留", size(row.logical_bytes));
            }
        }
        show_pools(&pools);
        for w in &warnings {
            println!("注意        {}", explain(w));
        }
        println!(
            "进一步核对  taskfoot audit <任务编号> · 不能据此删除目录。\n{}",
            report::tool_memory(memory)
        );
    }
    if complete { 0 } else { 4 }
}
fn explain(code: &str) -> &str {
    match code {
        "pool_unavailable" => "部分指定存储区无法核验或未量完，已有数值仅为下界",
        "invalid_registration" => "存在无法核验的登记，保留",
        "unknown_storage" => "有未识别的记录或隔离目录，保留",
        "storage_limit" => "登记目录顶层项目过多，无法完整分组",
        "bill_missing" => "账单缺失、未结算或无法核对，仅展示当前观测",
        "owner_snapshot" => "同一会话共用目录，不计算单轮变化",
        "linked_storage" => "存在共享文件，分区归属不确定，停算分区变化",
        "held_changed" => "隔离目录当前大小与原凭据不符，请保留并核对",
        _ => ledger::explain(code),
    }
}
#[derive(Serialize)]
struct Area {
    before_bytes: Option<u64>,
    current_bytes: u64,
    decrease_bytes: Option<i128>,
}
impl Area {
    fn new(now: u64, previous: Option<&Usage>, can_compare: bool) -> Self {
        let before_bytes = previous.filter(|u| u.complete).map(|u| u.logical_bytes);
        Self {
            before_bytes,
            current_bytes: now,
            decrease_bytes: before_bytes
                .filter(|_| can_compare)
                .map(|v| v as i128 - now as i128),
        }
    }
    fn show(&self) -> String {
        let delta = match self.decrease_bytes {
            None => "不作比较".into(),
            Some(0) => "未变".into(),
            Some(x) if x > 0 => format!("比结算时减少 {}", size(x as u64)),
            Some(x) => format!("比结算时增加 {}", size((-x) as u64)),
        };
        format!("{} · {delta}", size(self.current_bytes))
    }
}

#[derive(Default)]
struct Totals {
    tmp: u64,
    work: u64,
    records: u64,
    held: u64,
    count: usize,
    other: u64,
}
fn refused(as_json: bool, id: Uuid) -> i32 {
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"run_id":id,"scope":"run_storage","read_only":true,"complete":false,
            "logical_bytes":null,"temp":null,"work":null,"held_bytes":null,"safe_bytes":null,"warnings":["identity_changed"]})
        );
    } else {
        println!(
            "任务编号    {id}\n无法核对    登记、临时或工作目录缺失、已被替换或不可读。请保留。"
        );
    }
    4
}
fn detail(id: Uuid, as_json: bool) -> i32 {
    let invalid = || {
        failure(
            as_json,
            3,
            "invalid_history",
            "登记或身份记录不完整，无法按编号核对工作目录。可用 audit 查看总量。",
        )
    };
    let Ok(request) = store::load(id) else {
        return invalid();
    };
    let Ok(context) = ledger::context(&request) else {
        return invalid();
    };
    let bill = ledger::get(&request)
        .ok()
        .filter(|b| b.source == context.origin && b.codex_turns == context.codex_turns);
    let owner = if context.owner == id {
        request
    } else {
        let Ok(original) = store::load(context.owner) else {
            return invalid();
        };
        original
    };
    let (Ok(dir), Ok(origin)) = (store::checked(&owner.start), ledger::context(&owner)) else {
        return invalid();
    };
    if origin.owner != context.owner
        || origin.origin != context.origin
        || origin.cwd != context.cwd
        || origin.registration != context.registration
        || origin.codex_turns != context.codex_turns
    {
        return invalid();
    }
    let Ok(pin) = owner.start.pin_data(&dir) else {
        return refused(as_json, id);
    };
    let home = pin.path();
    let relocated = owner.start.data_id() != owner.start.home;
    let ids_match = || {
        disk::directory_id(&home.join("tmp")).ok() == Some(owner.start.temp)
            && disk::directory_id(&home.join("work")).ok() == Some(origin.work)
    };
    if !ids_match() {
        return refused(as_json, id);
    }
    let Ok(data) = disk::inventory_layout(home) else {
        return refused(as_json, id);
    };
    if disk::directory_id(home).ok() != Some(data.root_id) || !ids_match() {
        return refused(as_json, id);
    }
    let mut warnings = BTreeSet::new();
    if bill.is_none() {
        warnings.insert("bill_missing");
    }
    if context.origin != Source::Command {
        warnings.insert("owner_snapshot");
    }
    let linked = data
        .scan
        .protections
        .iter()
        .any(|p| p.reason == "shared_file");
    if linked {
        warnings.insert("linked_storage");
    }
    let too_many = data.stats.location_count.unwrap_or(0) > data.space.len();
    if too_many {
        warnings.insert("storage_limit");
    }
    let mut totals = Totals::default();
    let receipts = if data.space.iter().any(|r| r.path.starts_with("held-")) {
        dir.read_limited::<Vec<Seal>>("receipts.json", 4 * 1024 * 1024)
            .ok()
            .filter(|v| v.len() <= 128)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for row in &data.space {
        let bytes = row.logical_bytes();
        match (row.path.as_str(), row.kind) {
            ("tmp", "directory") if row.identity == owner.start.temp => totals.tmp = bytes,
            ("work", "directory") if row.identity == origin.work => totals.work = bytes,
            ("tmp" | "work", _) => return refused(as_json, id),
            ("trace.json", "file")
                if !relocated && crate::trace::load(&owner).is_ok_and(|v| v.is_some()) =>
            {
                totals.records += bytes
            }
            ("codex-first.json", "file")
                if !relocated
                    && origin.codex_turns
                    && crate::hooks::valid_claim(&dir, context.owner) =>
            {
                totals.records += bytes
            }
            (
                "started.json" | "context.json" | "report.json" | "bill.json" | "receipts.json",
                "file",
            ) if !relocated => totals.records += bytes,
            (name, "directory") if name.starts_with("held-") => {
                let proof = receipts.iter().find(|s| {
                    name.strip_prefix("held-") == Some(&s.token(context.owner))
                        && s.matches_held(row.identity)
                });
                if let Some(seal) = proof {
                    totals.held += bytes;
                    totals.count += 1;
                    if seal.bytes != bytes {
                        warnings.insert("held_changed");
                    }
                } else {
                    warnings.insert("unknown_storage");
                }
            }
            _ => {
                warnings.insert("unknown_storage");
            }
        }
    }
    let observed = data.scan.logical_bytes;
    totals.other = observed - totals.tmp - totals.work - totals.held - totals.records;
    let complete = data.scan.complete
        && !too_many
        && !warnings
            .iter()
            .any(|&w| matches!(w, "unknown_storage" | "bill_missing" | "held_changed"));
    let can_compare = complete && !linked && context.origin == Source::Command;
    let temp = Area::new(
        totals.tmp,
        bill.as_ref().and_then(|b| b.temp.as_ref()),
        can_compare,
    );
    let work = Area::new(
        totals.work,
        bill.as_ref().and_then(|b| b.work.as_ref()),
        can_compare,
    );
    warnings.extend(data.scan.warnings.iter().map(String::as_str));
    let memory = ToolMemory::current();
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"scope":"run_storage","run_id":id,"storage_run_id":context.owner,
            "source":context.origin,"complete":complete,"relocated":relocated,"records_included":!relocated,"logical_bytes":observed,"temp":temp,"work":work,"records_bytes":totals.records,
            "held_bytes":totals.held,"held_locations":totals.count,"unclassified_bytes":totals.other,"warnings":warnings,
            "read_only":true,"safe_bytes":null,"tool_memory":memory,"entries_seen":data.stats.entries_seen,"skipped_entries":data.scan.skipped_entries})
        );
    } else {
        println!(
            "任务编号    {id}\n当前留存    {} · {} · 按文件身份去重",
            size(observed),
            if complete {
                "完整计量"
            } else {
                "部分结果，以下仅列已观察值"
            }
        );
        if context.owner != id {
            println!("共用登记    {}", context.owner);
        }
        println!("临时目录    {}\n工作目录    {}", temp.show(), work.show());
        println!(
            "隔离目录    {} · {} 处 · 仍留在同一卷",
            size(totals.held),
            totals.count
        );
        if relocated {
            println!(
                "其他留存    {} · 本次只计专用目录，不含本机账单和项目共享缓存",
                size(totals.other)
            );
        } else {
            println!(
                "记录文件    {} · 其他或未核验 {}",
                size(totals.records),
                size(totals.other)
            );
        }
        for w in warnings {
            println!("注意        {}", explain(w));
        }
        if totals.count > 0 {
            println!("恢复核验    taskfoot plan {}", context.owner);
        }
        println!(
            "留存路径    {}\n以上仅为当前文件长度，无法据此判断可删除量。\n{}",
            home.display(),
            report::tool_memory(memory)
        );
    }
    if complete { 0 } else { 4 }
}
