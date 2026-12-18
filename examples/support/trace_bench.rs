//! Native task view smoke and memory test. All inputs are our own probe,
//! run directory and matching application. No foreground input or user data.
use super::*;
use std::os::windows::io::AsRawHandle;
#[path = "trace_fixture.rs"]
mod fixture;

fn memory(process: HANDLE) -> io::Result<(usize, usize)> {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let n = size_of_val(&m) as u32;
    // SAFETY: borrowed original child handle, full sized native destination.
    check(
        unsafe { GetProcessMemoryInfo(process, (&raw mut m).cast(), n) } != 0,
        "无法读取包装器内存",
    )?;
    Ok((m.PeakWorkingSetSize, m.PeakPagefileUsage))
}

fn observe(app: &App, handle: HANDLE, stress: bool) -> io::Result<()> {
    let begin = Instant::now();
    app.counters("读取运行中采样")?;
    let mut peaks = (0, 0);
    while !app.title().ends_with("任务追踪") {
        check(
            begin.elapsed() < Duration::from_secs(22),
            "任务结束后界面未切换至历史",
        )?;
        if unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT
            && let Ok((ws, commit)) = memory(handle)
        {
            peaks.0 = peaks.0.max(ws);
            peaks.1 = peaks.1.max(commit);
        }
        thread::sleep(Duration::from_millis(50));
    }
    check(peaks.0 != 0 && peaks.1 != 0, "未采集到活动包装器")?;
    let mib = |n: usize| n as f64 / 1048576.;
    println!(
        "包装器退出前读到的峰值工作集 {:.2} MiB    峰值提交 {:.2} MiB",
        mib(peaks.0),
        mib(peaks.1)
    );
    app.counters("自动切换至历史")?;
    let end = if stress { 70 } else { 8 };
    for i in 1..=end {
        app.refresh()?;
        thread::sleep(Duration::from_millis(220));
        if i == 1 || i % 10 == 0 || i == end {
            app.counters(&format!("历史刷新请求 {i} 次"))?;
        }
    }
    let cpu = app.counters("静置前")?;
    thread::sleep(Duration::from_secs(5));
    let after = app.counters("静置后")?;
    println!("静置 5 秒 CPU 增量 {:.2} ms", (after - cpu) as f64 / 10000.);
    app.close()
}

pub(super) fn run(gui: &Path, stress: bool) -> io::Result<()> {
    fixture::run(gui, |root, project, _, wrapper| {
        App::start(gui, root, project, Page::History)
            .and_then(|a| observe(&a, wrapper.as_raw_handle(), stress))
    })
}

pub(super) fn timeline(gui: &Path, stress: bool) -> io::Result<()> {
    fixture::timeline(gui, stress, |root, project| {
        let app = App::start(gui, root, project, Page::Timeline)?;
        app.render()?;
        app.counters("时间轴就绪")?;
        app.close()
    })
}
