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

fn observe(app: &App, handle: HANDLE) -> io::Result<()> {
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
    for i in 1..=40 {
        let mut pid = 0;
        let mut bounds = RECT::default();
        // SAFETY: check the still-live process and window we created in
        // our own non-input desktop. Only click read-only chart controls.
        unsafe {
            check(
                WaitForSingleObject(app.process, 0) == WAIT_TIMEOUT
                    && GetWindowThreadProcessId(app.hwnd, &mut pid) != 0
                    && pid == app.pid
                    && GetClientRect(app.hwnd, &mut bounds) != 0,
                "测试窗口已变化",
            )?;
            let dpi = GetDpiForWindow(app.hwnd) as i32;
            let px = |n| (n * dpi + 48) / 96;
            check(
                dpi > 0 && bounds.right >= px(728) && bounds.bottom >= px(560),
                "测试窗口过小",
            )?;
            let w = (bounds.right * 96 + dpi / 2) / dpi;
            let h = (bounds.bottom * 96 + dpi / 2) / dpi;
            let end = w - if w >= 860 { 24 } else { 16 };
            let x = px(end - 38);
            let y = px(if h >= 640 {
                168
            } else if h >= 585 {
                154
            } else {
                143
            });
            let at = (x | (y << 16)) as isize;
            check(
                PostMessageW(app.hwnd, WM_LBUTTONDOWN, 1, at) != 0
                    && PostMessageW(app.hwnd, WM_LBUTTONUP, 0, at) != 0,
                "切换指标失败",
            )?;
        }
        thread::sleep(Duration::from_millis(60));
        if i % 10 == 0 {
            app.counters(&format!("切换 {i} 次"))?;
        }
    }
    let cpu = app.counters("静置前")?;
    thread::sleep(Duration::from_secs(5));
    let after = app.counters("静置后")?;
    println!("静置 5 秒 CPU 增量 {:.2} ms", (after - cpu) as f64 / 10000.);
    app.close()
}

pub(super) fn run(gui: &Path) -> io::Result<()> {
    fixture::run(gui, |root, project, _, wrapper| {
        App::start(gui, root, project, true).and_then(|a| observe(&a, wrapper.as_raw_handle()))
    })
}
