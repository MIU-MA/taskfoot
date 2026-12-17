//! Project-scoped onboarding. Host approval is a separate, interactive decision.
mod codex;
pub(crate) mod orca;
mod status;

use crate::{disk::settings::Project, failure};
use std::ffi::OsString;

/// This only checks the three definitions for this exact binary. The host
/// still decides trust. Without a real prompt callback the run stays open.
pub(crate) fn codex_ready(project: &Project) -> bool {
    matches!(codex::state(project), codex::State::Ready)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Status,
    Setup,
    OrcaPrepare,
    OrcaDisable,
    Preview,
    Install,
    Merge,
    Disable,
}

pub fn parse(args: &[OsString]) -> Option<(Mode, bool)> {
    let mode = match args {
        [] => Mode::Status,
        [cmd] if cmd == "status" => Mode::Status,
        [cmd] if cmd == "setup" => Mode::Setup,
        [cmd, flag] if cmd == "status" && flag == "--json" => return Some((Mode::Status, true)),
        [target] if target == "orca" => Mode::Status,
        [target, arg] if target == "orca" && arg == "--prepare" => Mode::OrcaPrepare,
        [target, arg] if target == "orca" && arg == "--disable" => Mode::OrcaDisable,
        [target] if target == "codex" => Mode::Preview,
        [target, arg] if target == "codex" => match arg.to_str()? {
            "--install" => Mode::Install,
            "--merge" => Mode::Merge,
            "--disable" => Mode::Disable,
            _ => return None,
        },
        _ => return None,
    };
    Some((mode, false))
}

pub fn run(mode: Mode, json: bool) -> i32 {
    let Ok(project) = std::env::current_dir().and_then(|cwd| Project::open(&cwd)) else {
        return failure(
            json,
            2,
            "unsafe_workspace",
            "请在本机 NTFS 普通项目目录内运行，不能使用重解析点、盘根、用户主目录或系统目录。",
        );
    };
    match mode {
        Mode::Status => status::show(&project, json),
        Mode::Setup => setup(&project),
        Mode::OrcaPrepare | Mode::OrcaDisable => {
            orca::configure(&project, mode == Mode::OrcaPrepare)
        }
        _ => codex::configure(&project, mode),
    }
}

/// Set up both without implicitly merging anyone else's hooks or rebinding
/// a changed workspace. Report partial success if a path changes after preflight.
fn setup(project: &Project) -> i32 {
    match codex::state(project) {
        codex::State::Missing | codex::State::Ready => (),
        codex::State::Other | codex::State::Partial | codex::State::Previous => {
            return failure(
                false,
                3,
                "config_preserved",
                "已有 Codex 配置，两个入口均未修改。请先审阅 taskfoot connect codex 的预览，确定后用 taskfoot connect codex --merge，再运行 taskfoot connect setup。",
            );
        }
        _ => {
            return failure(
                false,
                3,
                "config_conflict",
                "Codex 配置或程序路径无法核验，两个入口均未修改。请用 taskfoot connect status 检查。",
            );
        }
    }
    if matches!(
        orca::state(project),
        orca::State::Stale | orca::State::Unsafe
    ) || orca::preflight().is_err()
    {
        return failure(
            false,
            3,
            "orca_unavailable",
            "本地登记或接入包无法核验，尚未写入 Codex 配置。请先检查 taskfoot connect status。",
        );
    }
    let result = codex::configure(project, Mode::Install);
    if result != 0 {
        return result;
    }
    let result = orca::configure(project, true);
    if result != 0 {
        eprintln!(
            "Codex 的项目定义已就绪。Orca 登记未完成，请检查 taskfoot connect status，可单独重试 taskfoot connect orca --prepare。"
        );
    }
    result
}
