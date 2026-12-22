use crate::{
    audit, baseline,
    cli::{self, Action},
    hooks, ledger, locations, operations, report, store, timeline, trace,
};
use serde_json::json;
use std::io::{self, Write};
use taskfoot::{contracts::*, disk, runner};
use uuid::Uuid;

// A caller may close its diagnostic pipe as soon as it has the UUID.
// A failed diagnostic must never prevent the launch or change the root's status.
fn diagnostic(message: std::fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}
pub(crate) fn failure(json: bool, code: i32, key: &str, message: &str) -> i32 {
    if json {
        println!("{}", json!({"schema_version":1,"error":key}));
    }
    diagnostic(format_args!("{message}"));
    code
}
fn history(id: Uuid, verify: bool, json: bool) -> i32 {
    let Ok(h) = store::load(id) else {
        return failure(
            json,
            3,
            "invalid_history",
            "报告缺失、格式错误或状态目录不可信",
        );
    };
    if h.report.is_none()
        && let Ok(b) = ledger::get(&h)
        && b.source != ledger::Source::Command
    {
        if verify {
            return failure(
                json,
                4,
                "observer_only",
                "事件快照不支持复测，请查看 bill。",
            );
        }
        return operations::bill(id, json);
    }
    if verify {
        let measured = if h.report.is_some() {
            store::measure(&h)
        } else {
            Err("interrupted")
        };
        let c = report::compare(id, h.report.as_ref(), measured);
        if json {
            println!("{}", serde_json::to_string(&c).unwrap())
        } else {
            print!("{}", report::difference(&c));
            println!("范围        仅 tmp。核对工作目录与同卷隔离量可运行 taskfoot audit {id}");
        }
        return if c.comparable { 0 } else { 4 };
    }
    if let Some(r) = &h.report {
        if json {
            println!("{}", serde_json::to_string(r).unwrap())
        } else {
            print!("{}", report::render(r));
            if let Ok(b) = ledger::get(&h) {
                print!("{}", ledger::brief(&b))
            }
            if trace::load(&h).is_ok_and(|v| v.is_some()) {
                println!("资源走势    taskfoot trace {id} --now");
            }
        }
    } else if json {
        println!(
            "{}",
            json!({"schema_version":1,"run_id":id,"label":h.start.label,"started_at":h.start.started_at,"status":"interrupted","holds":["interrupted","unknown_processes","incomplete_scan"],"process":null,"scan":null})
        )
    } else {
        println!(
            "任务编号    {id}\n范围        本次专用临时目录\n暂缓处理    {}。不会重试命令。",
            report::explain("interrupted")
        );
    }
    if !json {
        println!("历史路径    {}", h.tmp.display());
        if !disk::directory_id(&h.tmp).is_ok_and(|x| x == h.start.temp) {
            println!(
                "警告        {}，无法比较，请勿按此路径处理",
                report::explain("identity_changed")
            )
        }
    }
    0
}
pub(crate) fn run(label: String, spec: RunSpec, options: cli::RunOptions) -> i32 {
    let cli::RunOptions {
        cargo_target,
        guard,
        brief,
        watch,
    } = options;
    let id = spec.run_id;
    let cwd = std::env::current_dir().unwrap_or_default();
    let plan = match crate::guard::prepare(&cwd, &guard, cargo_target) {
        Ok(v) => v,
        Err(e) => return failure(false, 4, "guard_blocked", &e),
    };
    let Ok(h) = store::begin_with(id, label, plan.as_ref()) else {
        return failure(
            false,
            2,
            "state_error",
            "无法安全建立本地状态或专用临时目录，程序未启动",
        );
    };
    let Ok(context) = ledger::register(
        &h,
        ledger::Source::Command,
        id,
        &cwd,
        cargo_target,
        None,
        false,
    ) else {
        return failure(
            false,
            2,
            "registration_error",
            "工作目录登记失败，程序未启动",
        );
    };
    let mut recorder = trace::Recorder::new(&h, &context, watch);
    diagnostic(format_args!("任务编号    {id}"));
    if disk::directory_id(&h.tmp).ok() != Some(h.start.temp)
        || disk::directory_id(&h.tmp.with_file_name("work")).ok() != Some(context.work)
    {
        return failure(
            false,
            2,
            "identity_changed",
            "启动前专用目录身份发生变化，程序未启动",
        );
    }
    if cargo_target {
        diagnostic(format_args!(
            "已为子进程设置独立 CARGO_TARGET_DIR，可能触发重编译，工作产物将保留。"
        ));
    }
    if let Some(p) = &plan {
        if let Err(e) = p.check() {
            return failure(false, 4, "guard_blocked", &e);
        }
        if !brief {
            diagnostic(format_args!("启动防护    {}", p.preview()));
        }
    }
    let pool = plan.as_ref().and_then(|p| p.cache());
    let target = match &pool {
        Some((path, id)) => runner::Target::Reuse(path, *id),
        None if cargo_target => runner::Target::Isolated,
        None => runner::Target::Inherit,
    };
    let Ok((process, elapsed, tail)) = runner::tracked(&spec, &h.tmp, target, &mut recorder) else {
        return failure(
            false,
            2,
            "launch_error",
            "程序启动或等待失败，请检查可执行文件及权限。不会自动重试。",
        );
    };
    let code = process.exit_code.unwrap_or(2) as i32;
    let (saved, trace) = recorder.finish(tail, || {
        let scan = store::measure(&h).unwrap_or_else(|key| {
            let mut s = ScanResult::empty(Scope::RunTemp);
            s.complete = false;
            s.warnings.push(key.into());
            s
        });
        let r = report::assemble(&h.start, process, elapsed, scan);
        let saved = store::save(&h.start, &r).is_ok();
        if !saved {
            diagnostic(format_args!(
                "报告写入失败，任务编号 {id}，请检查状态目录与剩余空间"
            ))
        } else {
            let outcome = if code == 0 {
                ledger::Outcome::Succeeded
            } else {
                ledger::Outcome::Failed
            };
            match ledger::account(&h, &context, outcome, &cwd, Some(&r)) {
                Ok(b) if brief => {
                    diagnostic(format_args!("{}", ledger::receipt(&b)));
                    return true;
                }
                Ok(b) => diagnostic(format_args!(
                    "{}工作路径    {}",
                    ledger::brief(&b),
                    h.tmp.with_file_name("work").display()
                )),
                Err(_) => diagnostic(format_args!(
                    "资源账单未能保存，原始报告仍可读取。任务编号 {id}"
                )),
            }
        }
        if brief {
            diagnostic(format_args!(
                "本次结算不完整，请保留专用目录。用 taskfoot show {id} 核对记录。"
            ));
            return saved;
        }
        diagnostic(format_args!(
            "{}历史路径    {}\n报告与临时文件持续保留，请定期人工复核。",
            report::render(&r),
            h.tmp.display()
        ));
        saved
    });
    if saved {
        if trace.save(&h.start).is_err() {
            diagnostic(format_args!(
                "资源采样保存失败，原始报告已保留。任务编号 {id}"
            ));
        } else if !brief || watch.is_some() {
            let summary = trace.summary();
            let state = match summary.last_process_count {
                None => "末次进程数未知".to_string(),
                Some(n) => format!("末次仍运行 {n} 个"),
            };
            let note = if summary.growing_at_end > 0 {
                " · 私有提交持续增长，请排查"
            } else if summary.rising_floor_at_end > 0 {
                " · 内存低位抬升，请排查"
            } else if summary.slow_rise_at_end > 0 {
                " · 私有提交缓慢抬升，建议复查"
            } else if summary.high_plateau_at_end > 0 {
                " · 私有提交增长后高位趋稳"
            } else if summary.growth_before_exit {
                " · 有进程在离开作业前出现内存增长"
            } else if !trace.complete() {
                " · 采样不完整"
            } else {
                ""
            };
            diagnostic(format_args!(
                "资源走势    {} 次采样 · {state}{note} · taskfoot trace {id}",
                summary.samples
            ));
        }
    }
    code
}
pub fn dispatch(args: Vec<std::ffi::OsString>) -> i32 {
    let json_requested =
        args.first().is_none_or(|a| a != "run") && args.iter().any(|a| a == "--json");
    let Some((action, json)) = cli::parse(args) else {
        return failure(
            json_requested,
            2,
            "invalid_arguments",
            "参数错误，请运行 taskfoot --help",
        );
    };
    match action {
        Action::Help => {
            println!("TaskFoot {VERSION}{HELP}");
            0
        }
        Action::Version => {
            println!("TaskFoot {VERSION}");
            0
        }
        Action::Run(label, spec, options) => run(label, spec, options),
        Action::Guard(action) => crate::guard::cli(action, json),
        Action::Space(scope, save) => crate::space::run(scope, save, json),
        Action::Hook(source, bound) => hooks::handle(source, bound),
        Action::Connect(mode) => crate::connect::run(mode, json),
        Action::Locations(options) => locations::run(&options, json),
        Action::Review(path, top) => operations::review(&path, top, json),
        Action::Worktrees(path) => crate::worktrees::run(path.as_deref(), json),
        Action::Baseline(path, top, by_allocated) => baseline::save(&path, top, by_allocated, json),
        Action::Baselines(path, top) => baseline::list(&path, top, json),
        Action::Changes(path, id) => baseline::compare(&path, id, json),
        Action::Bill(id) => operations::bill(id, json),
        Action::Trace(id, now, top) => trace::run(id, now, top, json),
        Action::Audit(id, top) => audit::run(id, top, json),
        Action::Vault => operations::vault(json),
        Action::Timeline(limit, out) => timeline::run(limit, out.as_deref(), json),
        Action::Manage(id, request) => operations::manage(id, request, json),
        Action::History(id, verify) => history(id, verify, json),
        Action::Scan(options) => {
            let scan = if options.by_allocated {
                disk::inventory_by_allocation(&options.root, options.budget, options.top)
            } else if options.space {
                disk::inventory_with_space(&options.root, options.budget, options.top)
            } else {
                disk::inventory(&options.root, options.budget)
            };
            let mut inventory = match scan {
                Ok(s) => s,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return failure(
                        json,
                        2,
                        "permission_denied",
                        "没有读取指定目录元数据的权限。未扫描其他位置。",
                    );
                }
                Err(_) => {
                    return failure(
                        json,
                        2,
                        "invalid_root",
                        "拒绝扫描，请指定可读的本地 NTFS 普通目录，避开盘根、主目录、系统目录及重解析点",
                    );
                }
            };
            let status = if inventory.scan.complete { 0 } else { 4 };
            if let Some(out) = options.out.as_deref() {
                if let Err(code) = locations::write_inventory(&inventory, &options.root, out, json)
                {
                    return code;
                }
                inventory.stats.tool_memory = taskfoot::memory::ToolMemory::current();
            }
            if json {
                inventory.scan.findings.truncate(options.top);
                inventory.review_groups.truncate(options.top);
                let mut stdout = io::BufWriter::new(io::stdout().lock());
                #[derive(serde::Serialize)]
                struct Output<'a> {
                    #[serde(flatten)]
                    report: &'a disk::Inventory,
                    #[serde(skip_serializing_if = "Option::is_none")]
                    written: Option<bool>,
                }
                let response = Output {
                    report: &inventory,
                    written: options.out.as_ref().map(|_| true),
                };
                if serde_json::to_writer(&mut stdout, &response).is_err()
                    || writeln!(stdout).and_then(|_| stdout.flush()).is_err()
                {
                    diagnostic(format_args!("无法写入完整的扫描结果"));
                    return 4;
                }
            } else {
                let output = report::inventory(&inventory, &options);
                if io::stdout().lock().write_all(output.as_bytes()).is_err() {
                    return 4;
                }
            }
            status
        }
    }
}
