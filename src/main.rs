mod cli;
mod git_check;
mod hooks;
mod ledger;
mod operations;
mod report;
mod store;
mod timeline;
use cli::Action;
use serde_json::json;
use std::io::{self, Write};
use taskfoot::{contracts::*, disk, runner};
use uuid::Uuid;

// A caller may close its diagnostic pipe as soon as it has the UUID.
// A failed diagnostic must never prevent the launch or change the root's status.
fn diagnostic(message: std::fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}
fn failure(json: bool, code: i32, key: &str, message: &str) -> i32 {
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
            print!("{}", report::difference(&c))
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
fn run(label: String, spec: RunSpec, cargo_target: bool) -> i32 {
    let id = spec.run_id;
    let Ok(h) = store::begin(id, label) else {
        return failure(
            false,
            2,
            "state_error",
            "无法安全建立本地状态或专用临时目录，程序未启动",
        );
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    let Ok(context) = ledger::register(&h, ledger::Source::Command, id, &cwd, cargo_target) else {
        return failure(
            false,
            2,
            "registration_error",
            "工作目录登记失败，程序未启动",
        );
    };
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
    let execute = if cargo_target {
        diagnostic(format_args!(
            "已为子进程设置独立 CARGO_TARGET_DIR，可能触发重编译，工作产物将保留。"
        ));
        runner::execute_with_cargo_target
    } else {
        runner::execute
    };
    let Ok((process, elapsed)) = execute(&spec, &h.tmp) else {
        return failure(
            false,
            2,
            "launch_error",
            "程序启动或等待失败，请检查可执行文件及权限。不会自动重试。",
        );
    };
    let code = process.exit_code.unwrap_or(2) as i32;
    let scan = store::measure(&h).unwrap_or_else(|key| {
        let mut s = ScanResult::empty(Scope::RunTemp);
        s.complete = false;
        s.warnings.push(key.into());
        s
    });
    let r = report::assemble(&h.start, process, elapsed, scan);
    if store::save(&h.start, &r).is_err() {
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
    diagnostic(format_args!(
        "{}历史路径    {}\n报告与临时文件持续保留，请定期人工复核。",
        report::render(&r),
        h.tmp.display()
    ));
    code
}
fn dispatch(args: Vec<std::ffi::OsString>) -> i32 {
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
        Action::Run(label, spec, cargo_target) => run(label, spec, cargo_target),
        Action::Hook(source) => hooks::handle(source),
        Action::Connect(install) => hooks::connect(install),
        Action::Review(path, top) => operations::review(&path, top, json),
        Action::Bill(id) => operations::bill(id, json),
        Action::Vault => operations::vault(json),
        Action::Timeline(limit, out) => timeline::run(limit, out.as_deref(), json),
        Action::Manage(id, request) => operations::manage(id, request, json),
        Action::History(id, verify) => history(id, verify, json),
        Action::Scan(options) => {
            let top = if options.space { options.top } else { 0 };
            let mut inventory = match disk::inventory_with_space(&options.root, options.budget, top)
            {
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
            if json {
                inventory.scan.findings.truncate(options.top);
                inventory.review_groups.truncate(options.top);
                let mut stdout = io::BufWriter::new(io::stdout().lock());
                if serde_json::to_writer(&mut stdout, &inventory).is_err()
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
fn main() {
    std::process::exit(dispatch(std::env::args_os().skip(1).collect()))
}
