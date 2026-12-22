//! Windows 单次启动和作业观测。每次只查询本次创建的匿名 Job。
//!
//! # 资源寿命
//! - 标准句柄原件和当前进程伪句柄只借用。启动函数返回时先释放已初始化的
//!   属性列表，再关闭为继承复制的标准句柄。环境快照由 vars_os 管理。
//! - 主线程句柄在唯一一次恢复后关闭，根进程句柄在读取退出码后关闭。
//! - Job 句柄在关联失败或完成观测后关闭。未设置关闭即终止的限制。
//! - OpenProcess 仅针对快照 PID，每次名称或内存查询结束即关闭，包括归属校验失败。
//!   所有自有句柄均由 OwnedHandle 在正常返回和提前返回时调用 CloseHandle。
//!
//! # 降级
//! - Job 创建或关联失败，仍等待根进程并保留退出码，返回 job_unavailable，
//!   作业指标与观测时点均未知。调用方仍在选定的观察边界扫描临时目录。
//! - CPU、峰值提交内存、PID 列表各自独立降级，警告码依次为 cpu_unavailable、
//!   peak_commit_unavailable、remaining_unavailable。取不到程序名时保留 PID。
//! - 创建、恢复、等待或读取退出码失败返回错误。切勿据此重试启动。
mod job;
mod launch;

use crate::contracts::{Coverage, RunObservation, RunSpec};
use crate::trace::Recorder;
pub(crate) use job::Job;
use std::{
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::Path,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{GetExitCodeProcess, INFINITE, ResumeThread, WaitForSingleObject},
};

/// Returns (observation, root elapsed_ms). The caller supplies a fresh, empty
/// temp directory. An error does not imply the command is safe to retry.
pub fn execute(spec: &RunSpec, temp_dir: &Path) -> io::Result<(RunObservation, u64)> {
    execute_with(spec, temp_dir, false, Job::assign)
}

/// Opt-in per-run Cargo target. Requires fresh empty tmp and sibling work
/// directories. Creates work/cargo-target without reusing an existing path.
pub fn execute_with_cargo_target(
    spec: &RunSpec,
    temp_dir: &Path,
) -> io::Result<(RunObservation, u64)> {
    execute_with(spec, temp_dir, true, Job::assign)
}

#[derive(Clone, Copy)]
pub(crate) enum Target<'a> {
    Inherit,
    Isolated,
    Reuse(&'a Path, crate::contracts::DirectoryId),
}

fn execute_with(
    spec: &RunSpec,
    temp_dir: &Path,
    cargo_target: bool,
    assign: fn(&Job, &OwnedHandle) -> bool,
) -> io::Result<(RunObservation, u64)> {
    let (observation, elapsed, _) = launch_observed(
        spec,
        temp_dir,
        if cargo_target {
            Target::Isolated
        } else {
            Target::Inherit
        },
        assign,
        None,
        2,
    )?;
    Ok((observation, elapsed))
}

/// Kept only until the caller finishes its bounded, synchronous observation.
pub(crate) struct Tail {
    pub job: Option<Job>,
    pub exited: Instant,
}

pub(crate) fn tracked(
    spec: &RunSpec,
    temp_dir: &Path,
    cargo_target: Target<'_>,
    recorder: &mut Recorder,
) -> io::Result<(RunObservation, u64, Tail)> {
    let grace_seconds = recorder.watch_seconds().min(2);
    launch_observed(
        spec,
        temp_dir,
        cargo_target,
        Job::assign,
        Some(recorder),
        grace_seconds,
    )
}

fn launch_observed(
    spec: &RunSpec,
    temp_dir: &Path,
    cargo_target: Target<'_>,
    assign: fn(&Job, &OwnedHandle) -> bool,
    recorder: Option<&mut Recorder>,
    grace_seconds: u64,
) -> io::Result<(RunObservation, u64, Tail)> {
    let job = Job::new();
    let (process, primary, started) = launch::suspended(spec, temp_dir, cargo_target)?;
    let job = job.filter(|job| assign(job, &process));
    // SAFETY: these are the owned primary thread and process handles from
    // CreateProcessW. There is exactly one resume, even if assignment failed.
    if unsafe { ResumeThread(primary.as_raw_handle()) } == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    drop(primary);
    let wait = || {
        if unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Instant::now())
    };
    let exited = if let Some(r) = recorder {
        r.during(job.as_ref(), started, wait)?
    } else {
        wait()?
    };
    let elapsed_ms = exited.duration_since(started).as_millis() as u64;
    let mut code = 0;
    if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(process);

    // Keep the same grace period before the caller scans the directory even
    // if there is no job to query. Never query the wrapper's enclosing job.
    thread::sleep(Duration::from_secs(grace_seconds).saturating_sub(exited.elapsed()));
    let mut observation = match &job {
        Some(job) => job.observe(exited.elapsed().as_millis() as u64),
        None => RunObservation {
            exit_code: None,
            coverage: Coverage::Unavailable,
            cpu_ms: None,
            peak_commit_bytes: None,
            observed_after_ms: None,
            remaining: None,
            warnings: vec!["job_unavailable".into()],
        },
    };
    observation.exit_code = Some(code);
    Ok((observation, elapsed_ms, Tail { job, exited }))
}

#[cfg(test)]
mod tests;
