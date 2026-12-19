//! Repeatable long runs on the benchmark's private desktop. The report
//! contains counters only. No paths, process names, PIDs or command lines.
use super::{App, Group, Page, check, readings};
use serde::Serialize;
use std::{
    ffi::OsString,
    io,
    os::windows::io::AsRawHandle,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources, GetProcessHandleCount,
            WaitForSingleObject,
        },
        WindowsProgramming::QueryUnbiasedInterruptTime,
    },
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy)]
pub(super) enum View {
    Live,
    Lite,
    Idle,
}

impl View {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Live => "实时总览",
            Self::Lite => "轻量首页",
            Self::Idle => "空间盘点",
        }
    }
}

pub(super) fn options(mut args: impl Iterator<Item = OsString>) -> io::Result<Option<Page>> {
    let mode = args.next();
    let mode = mode.as_deref().and_then(|s| s.to_str());
    let max = match mode {
        Some("--soak") => 720,
        Some("--cycles") => 300,
        Some("--minimize") => 100,
        Some("--standby") => 30,
        _ => return Ok(None),
    };
    let count = args
        .next()
        .as_deref()
        .and_then(|s| s.to_str())
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| (1..=max).contains(&n))
        .ok_or_else(|| {
            io::Error::other(
                "用法为 --soak <1–720 分钟> [--lite | --idle]、--cycles <1–300 轮>、--minimize <1–100 轮> 或 --standby <1–30 轮> [--close]",
            )
        })?;
    let close = match args.next() {
        None => false,
        Some(flag) if mode == Some("--soak") && args.next().is_none() => {
            let view = match flag.to_str() {
                Some("--lite") => View::Lite,
                Some("--idle") => View::Idle,
                _ => return Err(io::Error::other("--soak 仅可加 --lite 或 --idle")),
            };
            return Ok(Some(Page::Soak(count, view)));
        }
        Some(flag) if mode == Some("--standby") && flag == "--close" && args.next().is_none() => {
            true
        }
        _ => {
            return Err(io::Error::other(
                "仅 --standby 可加 --close，--soak 可加 --lite 或 --idle",
            ));
        }
    };
    Ok(Some(match mode {
        Some("--soak") => Page::Soak(count, View::Live),
        Some("--standby") => Page::Standby {
            rounds: count as usize,
            close,
        },
        Some("--minimize") => Page::Minimize(count as usize),
        _ => Page::Switch(count as usize),
    }))
}

const STEP: u64 = 15;

fn awake_ms() -> io::Result<u64> {
    let mut now = 0;
    // SAFETY: one writable 100 ns counter, excluding sleep and hibernation.
    if unsafe { QueryUnbiasedInterruptTime(&mut now) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(now / 10_000)
}

#[derive(Clone, Copy)]
struct Stamp {
    wall: u64,
    awake: u64,
    segment: u32,
}

fn consecutive(wall: u64, awake: u64) -> bool {
    wall.abs_diff(STEP * 1000) <= 2000 && wall.abs_diff(awake) <= 1000
}

struct Clock {
    start: Instant,
    started_awake: u64,
    next: Instant,
    last: Stamp,
}

impl Clock {
    fn start() -> io::Result<Self> {
        let start = Instant::now();
        Ok(Self {
            start,
            started_awake: awake_ms()?,
            next: start + Duration::from_secs(STEP),
            last: Stamp {
                wall: 0,
                awake: 0,
                segment: 0,
            },
        })
    }

    fn next(&mut self) -> io::Result<Stamp> {
        // A wake-up, debugger pause or scheduler stall cannot stand in for
        // repeated observations. Start a fresh interval with no backfill.
        loop {
            thread::sleep(self.next.saturating_duration_since(Instant::now()));
            let now = Instant::now();
            let stamp = Stamp {
                wall: now.duration_since(self.start).as_millis() as u64,
                awake: awake_ms()?.saturating_sub(self.started_awake),
                segment: self.last.segment,
            };
            let wall = stamp.wall.saturating_sub(self.last.wall);
            let awake = stamp.awake.saturating_sub(self.last.awake);
            self.last = stamp;
            if consecutive(wall, awake) {
                self.next += Duration::from_secs(STEP);
                return Ok(stamp);
            }
            self.last.segment += 1;
            println!(
                "gap {}",
                serde_json::json!({"wall_ms":wall, "awake_ms":awake, "segment":self.last.segment})
            );
            check(self.last.segment <= 120, "采样中断次数过多")?;
            self.next = now + Duration::from_secs(STEP);
        }
    }
}

#[derive(Serialize, Default)]
struct Row {
    phase: &'static str,
    elapsed_ms: u64,
    awake_ms: u64,
    segment: u32,
    host_private: u64,
    host_working_set: u64,
    host_private_working_set: Option<u64>,
    host_handles: u32,
    host_threads: u32,
    gdi: u32,
    user: u32,
    host_cpu_ms: u64,
    job_cpu_ms: u64,
    job_started: u32,
    job_active: u32,
    observed: usize,
    sampled: usize,
    group_private: Option<u64>,
    group_working_set: Option<u64>,
    group_private_working_set: Option<u64>,
}

fn check_owner(thread_id: u32, owner: u32, expected: u32) -> io::Result<()> {
    check(thread_id != 0, "找不到原来的测试窗口")?;
    check(owner == expected, "测试窗口已不属于原进程")
}

fn check_phase(phase: &str, minimized: bool) -> io::Result<()> {
    match phase {
        "live" => check(!minimized, "采样时测试窗口意外最小化"),
        "minimized" => check(minimized, "测试窗口没有保持最小化"),
        "restored" => check(!minimized, "测试窗口恢复后仍然最小化"),
        _ => Err(io::Error::other("未知采样阶段")),
    }
}

fn host_handles(app: &App, phase: &str) -> io::Result<u32> {
    let host = app.child.process;
    let mut handles = 0;
    // SAFETY: a liveness check on our matching window only. The timeout
    // cannot end the process or send input to the active desktop.
    unsafe {
        match WaitForSingleObject(host, 0) {
            WAIT_TIMEOUT => {}
            WAIT_OBJECT_0 => return Err(io::Error::other("测试主进程已提前退出")),
            _ => return Err(io::Error::other("无法查询测试主进程状态")),
        }
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(app.hwnd, &mut pid);
        check_owner(tid, pid, app.pid)?;
        // A zero return is not necessarily a timeout. A generic failure
        // can leave the previous thread-local error code unchanged.
        let start = Instant::now();
        SetLastError(0);
        if SendMessageTimeoutW(
            app.hwnd,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            3000,
            std::ptr::null_mut(),
        ) == 0
        {
            let code = GetLastError();
            let ms = start.elapsed().as_millis();
            return Err(io::Error::other(format!(
                "窗口探测未成功，已等待 {ms} ms，系统错误码 {code}（0 表示原因未知）"
            )));
        }
        check_phase(phase, IsIconic(app.hwnd) != 0)?;
        check(
            GetProcessHandleCount(host, &mut handles) != 0,
            "无法读取测试主进程的句柄数",
        )?;
    }
    Ok(handles)
}

fn sample(app: &App, stamp: Stamp, phase: &'static str, view: View) -> io::Result<Row> {
    let host = app.child.process;
    let handles = host_handles(app, phase).map_err(|error| {
        io::Error::other(format!(
            "{}，第 {} 段，清醒 {} ms，{error}",
            view.title(),
            stamp.segment + 1,
            stamp.awake
        ))
    })?;
    let lite = matches!(view, View::Lite);
    let title = format!("TaskFoot · {}", view.title());
    check(app.title() == title, "窗口没有保持在所测页面")?;
    let m = readings::read(host)?;
    let group = Group::observe(app, m.born)?;
    let (sum, sampled) = group.measure(&m);
    let job = app.child.accounting()?;
    if lite {
        check(
            job.TotalProcesses == 1 && group.count() == 1,
            "轻量首页意外启动了其他进程",
        )?;
    }
    let complete =
        (lite || sampled > 1) && group.complete(sampled, job.ActiveProcesses, &app.child);
    let row = Row {
        phase,
        elapsed_ms: stamp.wall,
        awake_ms: stamp.awake,
        segment: stamp.segment,
        host_private: m.usage.private,
        host_working_set: m.usage.working_set,
        host_private_working_set: m.usage.private_working_set,
        host_handles: handles,
        host_threads: group.threads,
        // SAFETY: the benchmark owns the live window process.
        gdi: unsafe { GetGuiResources(host, GR_GDIOBJECTS) },
        user: unsafe { GetGuiResources(host, GR_USEROBJECTS) },
        host_cpu_ms: m.usage.cpu / 10_000,
        job_cpu_ms: (job.TotalKernelTime + job.TotalUserTime) as u64 / 10_000,
        job_started: job.TotalProcesses,
        job_active: job.ActiveProcesses,
        observed: group.count(),
        sampled,
        group_private: complete.then_some(sum.private),
        group_working_set: complete.then_some(sum.working_set),
        group_private_working_set: sum.private_working_set.filter(|_| complete),
    };
    println!("sample {}", serde_json::to_string(&row)?);
    Ok(row)
}

fn median(mut values: Vec<u64>) -> Option<f64> {
    values.sort_unstable();
    let n = values.len();
    (n > 0).then(|| (values[(n - 1) / 2] as f64 + values[n / 2] as f64) * 0.5)
}

#[derive(Serialize)]
struct Window {
    start_ms: u64,
    end_ms: u64,
    samples: usize,
    complete: usize,
    group_private_median: Option<f64>,
    resident_complete: usize,
    group_private_working_set_median: Option<f64>,
    host_private_median: Option<f64>,
    host_handles_median: Option<f64>,
}

impl Window {
    fn new(rows: &[Row]) -> Self {
        let private: Vec<_> = rows.iter().filter_map(|r| r.group_private).collect();
        let resident: Vec<_> = rows
            .iter()
            .filter_map(|r| r.group_private_working_set)
            .collect();
        let robust = |values: Vec<u64>| {
            if values.len() * 5 >= rows.len() * 4 {
                median(values)
            } else {
                None
            }
        };
        Self {
            start_ms: rows[0].elapsed_ms,
            end_ms: rows[rows.len() - 1].elapsed_ms,
            samples: rows.len(),
            complete: private.len(),
            group_private_median: robust(private),
            resident_complete: resident.len(),
            group_private_working_set_median: robust(resident),
            host_private_median: median(rows.iter().map(|r| r.host_private).collect()),
            host_handles_median: median(rows.iter().map(|r| u64::from(r.host_handles)).collect()),
        }
    }
}

#[derive(Serialize)]
struct Comparison {
    early: Window,
    late: Window,
}

fn compare(rows: &[Row], width: usize) -> Option<Comparison> {
    let segment = rows.first()?.segment;
    if width == 0 || width > rows.len() / 2 || rows.iter().any(|r| r.segment != segment) {
        return None;
    }
    Some(Comparison {
        early: Window::new(&rows[..width]),
        late: Window::new(&rows[rows.len() - width..]),
    })
}

// No comparisons across a sleep or a scheduling gap. Choose the longest
// usable span before looking at values. For equal lengths prefer the latest.
fn stable_span(rows: &[Row]) -> Option<(&[Row], Comparison)> {
    let span = rows
        .chunk_by(|a, b| a.segment == b.segment)
        .filter(|part| {
            part.len() >= 900 / STEP as usize
                && part.iter().filter(|r| r.group_private.is_some()).count() * 5 >= part.len() * 4
        })
        .max_by_key(|part| part.len())?;
    let width = (span.len() / 5).min(600 / STEP as usize);
    let result = compare(&span[300 / STEP as usize..], width)?;
    Some((span, result))
}

impl Comparison {
    fn summary(&self) -> String {
        let (a, b) = (&self.early, &self.late);
        let change = |before: Option<f64>, after: Option<f64>, bytes: bool| match (before, after) {
            (Some(x), Some(y)) if bytes => format!(
                "{:.2} → {:.2} MiB（{:+.2}）",
                x / 1048576.,
                y / 1048576.,
                (y - x) / 1048576.
            ),
            (Some(x), Some(y)) => format!("{x} → {y} 个（{:+}）", y - x),
            _ => "无法比较，至少一个时段的有效读数不足八成".to_owned(),
        };
        format!(
            "跳过前 5 分钟，比较首尾各 {} 个采样点的中位数\n整组私有工作集    {}\n整组私有提交      {}\n宿主私有提交      {}\n宿主句柄数        {}\n增长也可能来自缓存，请在相同负载下复测。",
            a.samples,
            change(
                a.group_private_working_set_median,
                b.group_private_working_set_median,
                true
            ),
            change(a.group_private_median, b.group_private_median, true),
            change(a.host_private_median, b.host_private_median, true),
            change(a.host_handles_median, b.host_handles_median, false)
        )
    }
}

pub(super) fn run(app: &App, minutes: u64, view: View) -> io::Result<()> {
    let name = view.title();
    println!(
        "{name}长测 {minutes} 分钟，每 {STEP} 秒读一次。sample 行以字节和毫秒记录，组内数量不符时合计为空。"
    );
    let mut clock = Clock::start()?;
    let mut rows = Vec::new();
    for _ in 0..(minutes * 60 / STEP) {
        rows.push(sample(app, clock.next()?, "live", view)?);
    }
    let complete = rows.iter().filter(|r| r.group_private.is_some()).count();
    println!(
        "{name}采样 {complete}/{}，仅比较稳定时段，不据此认定泄漏。",
        rows.len()
    );
    let complete_enough = complete * 5 >= rows.len() * 4;
    let summary = if !complete_enough {
        "本轮完整样本不足八成，无法比较。".to_owned()
    } else if minutes < 15 {
        "本轮不足 15 分钟。要查看首尾对比，请延长测试时间。".to_owned()
    } else if let Some((span, result)) = stable_span(&rows) {
        if clock.last.segment == 0 {
            println!("windows {}", serde_json::to_string(&result)?);
            result.summary()
        } else {
            let segment = span[0].segment;
            let samples = span.len();
            println!(
                "segment_windows {}",
                serde_json::json!({"segment":segment, "samples":samples, "windows":&result})
            );
            format!(
                "本轮采样中断过，仅比较最长合格连续段（第 {} 段，{} 个采样点），不跨 gap 比较。\n{}",
                segment + 1,
                samples,
                result.summary()
            )
        }
    } else {
        "本轮采样中断过，缺少至少 15 分钟且完整率达到八成的连续段，无法比较。".to_owned()
    };
    // SAFETY: change only our own isolated GUI, then verify its state.
    unsafe {
        ShowWindow(app.hwnd, SW_MINIMIZE);
    }
    for _ in 0..2 {
        sample(app, clock.next()?, "minimized", view)?;
    }
    // SAFETY: the same live private window as above.
    unsafe {
        ShowWindow(app.hwnd, SW_RESTORE);
    }
    for _ in 0..2 {
        sample(app, clock.next()?, "restored", view)?;
    }
    println!("{summary}");
    check(complete_enough, "完整样本不足八成")
}

fn wait_title(app: &App, title: &str, timeout: u64) -> io::Result<Duration> {
    let started = Instant::now();
    while app.title() != title {
        // SAFETY: wait on the original host, not a lookup by PID.
        check(
            unsafe { WaitForSingleObject(app.child.process, 0) } == WAIT_TIMEOUT
                && started.elapsed() < Duration::from_secs(timeout),
            "未及时进入预期的总览状态",
        )?;
        thread::sleep(Duration::from_millis(50));
    }
    Ok(started.elapsed())
}

// Control for the full switch test. Recreate only the home surface, then
// suspend and resume a single WebView repeatedly without recreating it.
pub(super) fn minimize(app: &App, rounds: usize) -> io::Result<()> {
    for (phase, title) in [("home", "轻量首页"), ("full", "实时总览")] {
        if phase == "full" {
            app.switch(title)?;
        }
        thread::sleep(Duration::from_secs(6));
        let (_, original) = app.snapshot(&format!("总览 {title} 短时最小化前"))?;
        super::handles::record(app, phase, 0);
        for i in 1..=rounds {
            // SAFETY: change only the window on our private desktop.
            unsafe {
                ShowWindow(app.hwnd, SW_MINIMIZE);
            }
            thread::sleep(Duration::from_millis(700));
            check(unsafe { IsIconic(app.hwnd) } != 0, "窗口没有最小化")?;
            unsafe {
                ShowWindow(app.hwnd, SW_RESTORE);
            }
            thread::sleep(Duration::from_millis(1400));
            check(
                unsafe { IsIconic(app.hwnd) } == 0 && app.title() == format!("TaskFoot · {title}"),
                "短时最小化未恢复原窗口",
            )?;
            app.render()?;
            if i == 1 || i % 5 == 0 || i == rounds {
                let (_, now) = app.snapshot(&format!("第 {i} 次短时最小化后 {title}"))?;
                super::handles::record(app, phase, i);
                check(
                    (now.count() > 1) == (phase == "full"),
                    "短时最小化进程数量异常",
                )?;
            }
        }
        if phase == "full" {
            check(
                original
                    .children
                    .iter()
                    .any(|h| unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } == WAIT_TIMEOUT),
                "短时最小化期间原始渲染组全被替换",
            )?;
        }
    }
    Ok(())
}

// The long disk and history checks are negative controls for standby.
// Confirm a retained process identity as well as the page title, not
// just a process count that could equally describe a replacement view.
pub(super) fn keep_view(app: &App, title: &str) -> io::Result<()> {
    check(app.title().ends_with(title), "未停留在指定页面")?;
    let original = app.before_transition("保留页面最小化前")?;
    // SAFETY: this test owns the same live window on a private desktop.
    unsafe { ShowWindow(app.hwnd, SW_MINIMIZE) };
    thread::sleep(Duration::from_secs(75));
    let (_, retained) = app.snapshot("最小化 75 秒后")?;
    check(
        unsafe { IsIconic(app.hwnd) } != 0 && retained.count() > 1 && app.title().ends_with(title),
        "不应卸载保留页面",
    )?;
    // SAFETY: restore the window minimized above.
    unsafe { ShowWindow(app.hwnd, SW_RESTORE) };
    thread::sleep(Duration::from_secs(3));
    app.render()?;
    app.counters("保留页面恢复后")?;
    check(
        unsafe { IsIconic(app.hwnd) } == 0
            && app.title().ends_with(title)
            && original
                .children
                .iter()
                .any(|h| unsafe { WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_TIMEOUT }),
        "原进程组或页面没有保留",
    )
}

pub(super) fn standby(
    app: &App,
    rounds: usize,
    close: bool,
    profile: Option<&super::browser_data::Profile>,
) -> io::Result<()> {
    let live = "TaskFoot · 实时总览";
    let parked = "TaskFoot · 已暂停实时总览";
    for i in 1..=rounds {
        thread::sleep(Duration::from_secs(8));
        check(app.title() == live, "完整总览没有保持打开")?;
        let original = app.before_transition(&format!("第 {i} 次最小化前"))?;
        let started = Instant::now();
        // SAFETY: these changes affect only our own private desktop window.
        unsafe {
            ShowWindow(app.hwnd, SW_MINIMIZE);
        }
        thread::sleep(Duration::from_secs(5));
        let (_, brief) = app.snapshot(&format!("第 {i} 次最小化 5 秒后"))?;
        check(
            brief.count() > 1 && app.title() == live,
            "短时最小化意外卸载视图",
        )?;
        wait_title(app, parked, 75)?;
        check(
            started.elapsed() >= Duration::from_secs(60),
            "提前释放了工作台",
        )?;
        println!("第 {i} 次暂停视图用时 {} ms", started.elapsed().as_millis());
        original.wait(Instant::now())?;
        thread::sleep(Duration::from_secs(3));
        let (before, _) = app.snapshot(&format!("第 {i} 次暂停后"))?;
        thread::sleep(Duration::from_secs(5));
        let (after, idle) = app.snapshot(&format!("第 {i} 次暂停再等 5 秒"))?;
        check(
            after >= before
                && idle.count() == 1
                && app.child.accounting()?.ActiveProcesses == 1
                && app.title() == parked
                && unsafe { IsIconic(app.hwnd) != 0 },
            "暂停后仍有活动视图或额外进程",
        )?;
        if let Some(profile) = profile {
            profile.check_reports()?;
        }
        if close && i == rounds {
            // Exercise WM_CLOSE while parked. The caller checks process
            // exit, the private job and the fixture before cleanup.
            println!("第 {i} 次保持暂停并关闭窗口");
            return Ok(());
        }
        // SAFETY: the same window and host are still alive.
        unsafe {
            ShowWindow(app.hwnd, SW_RESTORE);
        }
        let elapsed = wait_title(app, live, 18)?;
        println!("第 {i} 次重新载入总览用时 {} ms", elapsed.as_millis());
        app.render()?;
        thread::sleep(Duration::from_secs(4));
        let (_, restored) = app.snapshot(&format!("第 {i} 次恢复后"))?;
        check(
            restored.count() > 1
                && app.child.accounting()?.ActiveProcesses as usize == restored.count()
                && app.title() == live
                && unsafe { IsIconic(app.hwnd) == 0 },
            "总览未恢复",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_window_replacement_and_minimize_failure() {
        assert!(check_owner(4, 2, 2).is_ok());
        let missing = check_owner(0, 2, 2).unwrap_err().to_string();
        let changed = check_owner(4, 3, 2).unwrap_err().to_string();
        assert_ne!(missing, changed);
        for (phase, minimized) in [("live", false), ("minimized", true), ("restored", false)] {
            assert!(check_phase(phase, minimized).is_ok());
            let error = check_phase(phase, !minimized).unwrap_err().to_string();
            assert_ne!(error, missing);
            assert_ne!(error, changed);
        }
        assert!(check_phase("unknown", false).is_err());
    }

    #[test]
    fn skip_both_sleep_and_overslept_intervals() {
        assert!(consecutive(15_008, 14_996));
        assert!(!consecutive(15_000, 1_000));
        assert!(!consecutive(800_000, 15_000));
        assert!(!consecutive(800_000, 799_999));
        assert!(!consecutive(1, 1));
    }
    #[test]
    fn bounded_minutes_and_rounds_only() {
        let parse = |s: &str| options(s.split_whitespace().map(OsString::from));
        assert!(matches!(
            parse("--soak 120"),
            Ok(Some(Page::Soak(120, View::Live)))
        ));
        assert!(matches!(
            parse("--soak 30 --lite"),
            Ok(Some(Page::Soak(30, View::Lite)))
        ));
        assert!(matches!(
            parse("--soak 60 --idle"),
            Ok(Some(Page::Soak(60, View::Idle)))
        ));
        assert!(matches!(parse("--cycles 100"), Ok(Some(Page::Switch(100)))));
        assert!(matches!(parse("--cycles 300"), Ok(Some(Page::Switch(300)))));
        assert!(matches!(
            parse("--standby 2"),
            Ok(Some(Page::Standby {
                rounds: 2,
                close: false
            }))
        ));
        assert!(matches!(
            parse("--standby 1 --close"),
            Ok(Some(Page::Standby {
                rounds: 1,
                close: true
            }))
        ));
        assert!(matches!(
            parse("--minimize 20"),
            Ok(Some(Page::Minimize(20)))
        ));
        assert!(matches!(parse("--switch --stress"), Ok(None)));
        for args in [
            "--soak",
            "--soak 0",
            "--soak 721",
            "--soak 5 .",
            "--cycles 301",
            "--cycles -3",
            "--standby 0",
            "--standby 31",
            "--standby 1 synthetic",
            "--standby 1 --close .",
            "--soak 10 --close",
            "--soak 10 --lite other",
            "--soak 10 --idle .",
            "--soak 10 --lite --idle",
            "--soak 10 --idle --lite",
            "--cycles 5 --lite",
            "--cycles 5 --idle",
            "--standby 1 --lite",
            "--minimize 101",
        ] {
            assert!(parse(args).is_err());
        }
    }
    #[test]
    fn interrupted_run_uses_one_span_and_warms_up_again() {
        let mut rows: Vec<_> = (0..180)
            .map(|n| Row {
                elapsed_ms: n * 15_000,
                segment: (n / 60) as u32,
                group_private: Some(n),
                ..Default::default()
            })
            .collect();
        let (span, result) = stable_span(&rows).unwrap();
        assert_eq!((span[0].segment, span.len()), (2, 60));
        assert_eq!(result.early.start_ms, 140 * 15_000);
        assert_eq!(result.early.samples, 12);
        assert_eq!(result.late.end_ms, 179 * 15_000);
        assert!(stable_span(&rows[1..119]).is_none());
        for row in &mut rows[120..133] {
            row.group_private = None;
        }
        assert_eq!(stable_span(&rows).unwrap().0[0].segment, 1);
        rows[120].group_private = Some(1);
        assert_eq!(stable_span(&rows).unwrap().0[0].segment, 2);
        rows[179].segment = 0;
        assert!(compare(&rows, 40).is_none());
    }

    #[test]
    fn missing_children_cannot_be_mistaken_for_a_drop() {
        let mut rows: Vec<_> = (1..=12)
            .map(|n| Row {
                elapsed_ms: n,
                group_private: Some(n * 2),
                ..Default::default()
            })
            .collect();
        rows[0].group_private = None;
        rows[8].group_private = None;
        rows[9].group_private = None;
        let comparison = compare(&rows, 5).unwrap();
        assert_eq!(comparison.summary().matches("无法比较").count(), 2);
        let result = serde_json::to_value(comparison).unwrap();
        assert_eq!(result["early"]["group_private_median"], 7.);
        assert_eq!(result["early"]["complete"], 4);
        assert_eq!(result["early"]["resident_complete"], 0);
        assert!(result["early"]["group_private_working_set_median"].is_null());
        assert_eq!(result["late"]["complete"], 3);
        assert!(result["late"]["group_private_median"].is_null());
        assert!(compare(&rows, 7).is_none());
        assert!(compare(&rows, 0).is_none());
        rows[11].segment = 1;
        assert!(compare(&rows, 5).is_none());
    }

    #[test]
    fn explain_resident_drop_without_hiding_higher_commit() {
        let rows: Vec<_> = (0..10)
            .map(|i| {
                let late = i >= 5;
                Row {
                    group_private: Some(if late { 22 << 20 } else { 20 << 20 }),
                    group_private_working_set: Some(if late { 6 << 20 } else { 9 << 20 }),
                    host_handles: 45,
                    ..Default::default()
                }
            })
            .collect();
        let summary = compare(&rows, 5).unwrap().summary();
        assert!(summary.contains("9.00 → 6.00 MiB（-3.00）"));
        assert!(summary.contains("20.00 → 22.00 MiB（+2.00）"));
        assert!(summary.contains("45 → 45 个"));
        assert!(!summary.contains("无法比较"));
    }
}
