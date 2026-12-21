//! Run only with trusted matching TaskFoot binaries. A new, non-input Windows
//! desktop allows ordinary WM_PAINT delivery without interacting with the
//! user's windows. Measure only processes created here.
#[path = "support/bench_grid.rs"]
mod bench_grid;
#[path = "support/browser_data.rs"]
mod browser_data;
#[path = "support/handles.rs"]
mod handles;
#[path = "support/readings.rs"]
mod readings;
#[path = "support/soak.rs"]
mod soak;
#[path = "support/test_desktop.rs"]
mod test_desktop;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use taskfoot::disk::directory_id;
use test_desktop::wide;
use uuid::Uuid;
#[path = "support/trace_bench.rs"]
mod trace_bench;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow},
    System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        StationsAndDesktops::*,
        Threading::*,
    },
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{VK_F5, VK_F6},
        WindowsAndMessaging::*,
    },
};

fn check(value: bool, why: &str) -> io::Result<()> {
    if value {
        Ok(())
    } else {
        Err(io::Error::other(why.to_owned()))
    }
}
fn environment(root: &Path, native: bool) -> Vec<u16> {
    let mut vars: Vec<_> = env::vars_os()
        .filter(|(k, _)| {
            !matches!(
                k.to_string_lossy().to_ascii_uppercase().as_str(),
                "TMP" | "TEMP" | "LOCALAPPDATA" | "WEBVIEW2_USER_DATA_FOLDER"
            )
        })
        .collect();
    let tmp = if native {
        root.join("sample")
    } else {
        browser_data::temporary(root)
    };
    for (name, p) in [
        ("TEMP", tmp.as_path()),
        ("TMP", &tmp),
        ("LOCALAPPDATA", root),
    ] {
        vars.push((OsString::from(name), p.as_os_str().to_owned()));
    }
    vars.push((
        "WEBVIEW2_USER_DATA_FOLDER".into(),
        root.join("TaskFoot/WebView").into_os_string(),
    ));
    vars.sort_by_cached_key(|(key, _)| key.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (name, value) in vars {
        block.extend(name.encode_wide());
        block.push(61);
        block.extend(wide(value));
    }
    block.push(0);
    block
}

#[derive(Clone, Copy)]
enum Page {
    Disk,
    Folder,
    History,
    Timeline,
    Live,
    Full,
    Switch(usize),
    Soak(u64, soak::View),
    Standby { rounds: usize, close: bool },
    Minimize(usize),
}
fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

struct Group {
    members: Vec<u32>,
    threads: u32,
    children: Vec<OwnedHandle>,
}
impl Group {
    // The process snapshot is only used for the original host's thread
    // count. Use the private job itself to find and verify its members.
    fn observe(app: &App, born: u64) -> io::Result<Self> {
        let root = app.pid;
        use windows_sys::Win32::System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            SystemInformation::GetSystemTimeAsFileTime,
        };
        let mut before = FILETIME::default();
        let mut threads = None;
        // SAFETY: valid local outputs, and the snapshot handle is owned for
        // exactly the duration of the process enumeration.
        unsafe {
            GetSystemTimeAsFileTime(&mut before);
            let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let snapshot = OwnedHandle::from_raw_handle(handle);
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot.as_raw_handle(), &mut entry) == 0 {
                return Err(io::Error::last_os_error());
            }
            loop {
                if entry.th32ProcessID == root {
                    threads = Some(entry.cntThreads);
                    break;
                }
                if Process32NextW(snapshot.as_raw_handle(), &mut entry) == 0 {
                    if GetLastError() != ERROR_NO_MORE_FILES {
                        return Err(io::Error::last_os_error());
                    }
                    break;
                }
            }
        }

        let threads = threads.ok_or_else(|| io::Error::other("基准窗口已退出"))?;
        let members = readings::members(&app.child)?;
        check(
            members.binary_search(&root).is_ok(),
            "测试作业不含原窗口进程",
        )?;
        let mut children = Vec::with_capacity(members.len() - 1);
        for &pid in &members {
            if pid == root {
                continue;
            }
            // SAFETY: query and wait rights only. The PID is not trusted:
            // validate membership and lifetime on the same owned object.
            let child = unsafe {
                let p = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                );
                if p.is_null() {
                    continue;
                }
                OwnedHandle::from_raw_handle(p)
            };
            let mut member = 0;
            let [mut creation, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
            // SAFETY: original test job and valid owned child, with local outputs.
            let verified = unsafe {
                windows_sys::Win32::System::JobObjects::IsProcessInJob(
                    child.as_raw_handle(),
                    app.child.job.as_raw_handle(),
                    &mut member,
                ) != 0
                    && member != 0
                    && GetProcessTimes(
                        child.as_raw_handle(),
                        &mut creation,
                        &mut end,
                        &mut kernel,
                        &mut user,
                    ) != 0
            };
            if verified && (born..=ticks(before)).contains(&ticks(creation)) && ticks(end) == 0 {
                children.push(child);
            }
        }
        Ok(Self {
            members,
            threads,
            children,
        })
    }
    fn print(&self, host: &readings::Reading, child: &test_desktop::Child) -> io::Result<bool> {
        let (sum, samples) = self.measure(host);
        let active = child.accounting()?.ActiveProcesses;
        if !self.complete(samples, active, child) {
            println!(
                "整组共读到 {samples}/{} 个进程    作业内 {active} 个，样本不完整，合计未知",
                self.count()
            );
            return Ok(false);
        }
        println!(
            "整组共读到 {samples}/{} 个进程    工作集相加 {:.2} MiB（共享页可重复）   私有提交相加 {:.2} MiB    私有工作集相加 {}    存活进程 CPU 累计 {:.2} ms（{samples} 个）",
            self.count(),
            sum.working_set as f64 / 1048576.,
            sum.private as f64 / 1048576.,
            sum.resident(),
            sum.cpu as f64 / 10000.
        );
        Ok(true)
    }
    fn wait(&self, started: Instant) -> io::Result<()> {
        check(
            self.children.len() + 1 == self.count() && !self.children.is_empty(),
            "未能保留全部已观测子进程的只读句柄",
        )?;
        for h in &self.children {
            let timeout = Duration::from_secs(30)
                .saturating_sub(started.elapsed())
                .as_millis() as u32;
            // SAFETY: wait on original, owned process objects. A reused PID
            // or an intermediate parent exiting cannot mask a live renderer.
            check(
                unsafe { WaitForSingleObject(h.as_raw_handle(), timeout) } == WAIT_OBJECT_0,
                "本轮观测的子进程在 30 秒内未全部自行退出",
            )?;
        }
        println!(
            "已观测的 {} 个子进程全部退出，返回后经过 {} ms",
            self.children.len(),
            started.elapsed().as_millis()
        );
        Ok(())
    }
}
struct App {
    child: test_desktop::Child,
    pid: u32,
    hwnd: HWND,
}
impl Drop for App {
    fn drop(&mut self) {
        // Never use a PID after the original process has signalled. A
        // timeout preserves the synthetic directory for inspection.
        if self.post_close().is_ok() {
            // SAFETY: the original process handle is still owned by this App.
            unsafe { WaitForSingleObject(self.child.process, 4000) };
        }
    }
}
unsafe extern "system" fn find(hwnd: HWND, l: LPARAM) -> i32 {
    // SAFETY: synchronous enumeration of the new desktop only.
    unsafe {
        let app = &mut *(l as *mut App);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == app.pid {
            let mut label = [0; 90];
            let n = GetWindowTextW(hwnd, label.as_mut_ptr(), label.len() as i32);
            if n > 0 && String::from_utf16_lossy(&label[..n as usize]).starts_with("TaskFoot") {
                app.hwnd = hwnd;
                return 0;
            }
        }
        1
    }
}
impl App {
    fn start(exe: &Path, root: &Path, data: &Path, page: Page) -> io::Result<Self> {
        let mut block = environment(
            root,
            matches!(
                page,
                Page::Live | Page::Soak(_, soak::View::Lite) | Page::Folder
            ),
        );
        let mut command = OsString::from("\"");
        command.push(exe);
        match page {
            Page::History => command.push("\" --history"),
            Page::Timeline => command.push("\" --timeline"),
            Page::Live | Page::Soak(_, soak::View::Lite) | Page::Switch(_) | Page::Minimize(_) => {
                command.push("\" --lite")
            }
            Page::Full | Page::Soak(_, soak::View::Live) | Page::Standby { .. } => {
                command.push("\"")
            }
            // No root argument. Load the real disk landing page without scanning.
            Page::Soak(_, soak::View::Idle) => command.push("\" --scan"),
            Page::Folder | Page::Disk => {
                if matches!(page, Page::Folder) {
                    command.push("\" --lite \"");
                } else {
                    command.push("\" \"");
                }
                command.push(data);
                command.push("\"");
            }
        }
        let (child, pid) = test_desktop::launch(exe, &command, root, Some(&mut block), true)?;
        let mut app = Self {
            child,
            pid,
            hwnd: null_mut(),
        };
        // SAFETY: only this application's window on the new desktop.
        unsafe {
            let start = Instant::now();
            let expected = match page {
                Page::History => "追踪中",
                Page::Timeline => "任务时间轴",
                Page::Disk => "扫描结果",
                Page::Folder => "轻量盘点",
                Page::Live | Page::Switch(_) | Page::Minimize(_) => "轻量首页",
                Page::Full | Page::Standby { .. } => "实时总览",
                Page::Soak(_, view) => view.title(),
            };
            while app.hwnd.is_null() || !app.title().ends_with(expected) {
                check(
                    WaitForSingleObject(app.child.process, 0) == WAIT_TIMEOUT
                        && start.elapsed() < Duration::from_secs(18),
                    "桌面窗口未成功启动",
                )?;
                EnumDesktopWindows(app.child.desktop, Some(find), &mut app as *mut _ as isize);
                thread::sleep(Duration::from_millis(10));
            }
            check(
                SetWindowPos(
                    app.hwnd,
                    null_mut(),
                    10,
                    10,
                    0,
                    0,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                ) != 0,
                "测试窗口无法显示",
            )?;
            app.render()?;
            Ok(app)
        }
    }
    fn title(&self) -> String {
        if self.hwnd.is_null() {
            return String::new();
        }
        let mut text = [0; 80];
        let n = unsafe { GetWindowTextW(self.hwnd, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..n as usize])
    }
    fn render(&self) -> io::Result<()> {
        check(
            unsafe {
                RedrawWindow(
                    self.hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                )
            } != 0,
            "窗口无法重绘",
        )
    }
    fn scan(&self) -> io::Result<u128> {
        let start = Instant::now();
        self.refresh()?;
        let mut began = false;
        loop {
            let title = self.title();
            if title.ends_with("正在扫描目录") || title.ends_with("正在只读盘点") {
                began = true;
            }
            if began && (title.ends_with("扫描结果") || title.ends_with("轻量盘点")) {
                break;
            }
            check(
                start.elapsed() < Duration::from_secs(20),
                "未观测到完整的扫描状态变换",
            )?;
            thread::sleep(Duration::from_millis(2));
        }
        self.render()?;
        Ok(start.elapsed().as_millis())
    }
    fn refresh(&self) -> io::Result<()> {
        self.key(VK_F5, 0x003f0001)
    }
    fn key(&self, key: u16, code: isize) -> io::Result<()> {
        let mut pid = 0;
        // SAFETY: send a function key to our own matching live window on a non-input desktop.
        unsafe {
            check(
                WaitForSingleObject(self.child.process, 0) == WAIT_TIMEOUT
                    && GetWindowThreadProcessId(self.hwnd, &mut pid) != 0
                    && pid == self.pid
                    && PostMessageW(self.hwnd, WM_KEYDOWN, key as usize, code) != 0
                    && PostMessageW(
                        self.hwnd,
                        WM_KEYUP,
                        key as usize,
                        code | 0xc0000000u32 as isize,
                    ) != 0,
                "无法向测试窗口发送按键",
            )
        }
    }
    fn switch(&self, to: &str) -> io::Result<()> {
        self.key(VK_F6, 0x00400001)?;
        let start = Instant::now();
        while !self.title().ends_with(to) {
            if unsafe { WaitForSingleObject(self.child.process, 0) } != WAIT_TIMEOUT
                || start.elapsed() >= Duration::from_secs(18)
            {
                let mut code = 0;
                // SAFETY: both handles belong to the benchmark window.
                let minimized = unsafe {
                    GetExitCodeProcess(self.child.process, &mut code);
                    IsIconic(self.hwnd) != 0
                };
                let title = self.title();
                let status = title.strip_prefix("TaskFoot · ").unwrap_or("未命名");
                return Err(io::Error::other(format!(
                    "切换到 {to} 失败，末次页面 {status}，经过 {} ms，进程状态 {code}，最小化 {minimized}",
                    start.elapsed().as_millis()
                )));
            }
            thread::sleep(Duration::from_millis(20));
        }
        println!("切换到 {to} 用时 {} ms", start.elapsed().as_millis());
        self.render()
    }
    fn counters(&self, stage: &str) -> io::Result<u64> {
        Ok(self.snapshot(stage)?.0)
    }
    // A helper can exit between Toolhelp enumeration and OpenProcess.
    // Keep a record of short reads. Don't start a transition until the
    // observation matches the job and every original handle is retained.
    fn before_transition(&self, stage: &str) -> io::Result<Group> {
        for attempt in 0..=4 {
            if attempt > 0 {
                println!("切换前采样不完整，重新核对第 {attempt} 次");
                thread::sleep(Duration::from_millis(250));
            }
            let (_, group) = self.snapshot(stage)?;
            if group.count() > 1
                && group.children.len() + 1 == group.count()
                && group.count() == self.child.accounting()?.ActiveProcesses as usize
            {
                return Ok(group);
            }
        }
        Err(io::Error::other("连续五次未能完整核对切换前的进程组"))
    }
    fn snapshot(&self, stage: &str) -> io::Result<(u64, Group)> {
        let m = readings::read(self.child.process)?;
        let mut handles = 0;
        // SAFETY: the test retains the original GUI process handle.
        unsafe {
            check(
                GetProcessHandleCount(self.child.process, &mut handles) != 0,
                "无法核对 GUI 计数器",
            )?;
            let mib = |n: u64| n as f64 / 1048576.;
            let mut group = Group::observe(self, m.born)?;
            let cpu = m.usage.cpu;
            println!(
                "{stage}    工作集 {:.2} MiB    峰值 {:.2} MiB    私有提交 {:.2} MiB    句柄 {handles}    线程 {}    GDI {}    USER {}    累计 CPU {:.2} ms    私有工作集 {}",
                mib(m.usage.working_set),
                mib(m.peak),
                mib(m.usage.private),
                group.threads,
                GetGuiResources(self.child.process, GR_GDIOBJECTS),
                GetGuiResources(self.child.process, GR_USEROBJECTS),
                cpu as f64 / 10000.,
                m.usage.resident()
            );
            if !group.print(&m, &self.child)? {
                // Do not allow a partial measurement to authorize a switch.
                group.children.clear();
            }
            Ok((cpu, group))
        }
    }
    fn after_refreshes(&self, repeat: usize, keep_page: Option<&str>) -> io::Result<()> {
        let start = self.counters("静置前")?;
        let waiting = Instant::now();
        thread::sleep(Duration::from_secs(5));
        let end = self.counters("静置后")?;
        println!("静置 5 秒 CPU 增量 {:.2} ms", (end - start) as f64 / 10000.);
        if repeat > 70 {
            for seconds in [30, 60, 120, 180] {
                thread::sleep(Duration::from_secs(seconds).saturating_sub(waiting.elapsed()));
                self.counters(&format!("静置 {seconds} 秒后"))?;
            }
            if let Some(title) = keep_page {
                soak::keep_view(self, title)?;
            }
        }
        Ok(())
    }
    fn measure(&self, repeat: usize, folders: bool) -> io::Result<()> {
        let mut bounds = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut bounds);
            println!(
                "GUI 进程 {}    客户区 {} × {}    DPI {}",
                self.pid,
                bounds.right,
                bounds.bottom,
                GetDpiForWindow(self.hwnd)
            );
        }
        thread::sleep(Duration::from_millis(300));
        self.counters("打开并完成初次扫描")?;
        let mut times = vec![];
        for i in 1..=repeat {
            times.push(self.scan()?);
            thread::sleep(Duration::from_millis(75));
            if i == 1 {
                self.counters("刷新 1")?;
            } else if i == repeat || i % 10 == 0 {
                self.counters(&format!("扫描 {i}"))?;
            }
        }
        self.after_refreshes(repeat, (!folders).then_some("扫描结果"))?;
        // SAFETY: minimize only this test window on the dedicated desktop.
        unsafe {
            ShowWindow(self.hwnd, SW_MINIMIZE);
        }
        thread::sleep(Duration::from_secs(6));
        self.counters("最小化 6 秒后")?;
        let first = times[0];
        let median = mid(&mut times);
        println!("刷新首轮 {first} ms    {repeat} 次中位数 {median:.1} ms");
        self.close()
    }
    fn exit_status(&self) -> String {
        let mut code = 0;
        // SAFETY: this is the process the benchmark started, never a PID lookup.
        unsafe {
            if WaitForSingleObject(self.child.process, 0) == WAIT_TIMEOUT {
                return "仍在运行".into();
            }
            if GetExitCodeProcess(self.child.process, &mut code) == 0 {
                return "退出码未知".into();
            }
        }
        format!("退出码 {code} (0x{code:08X})")
    }
    fn post_close(&self) -> io::Result<()> {
        let mut pid = 0;
        // SAFETY: require both the original live process and its window.
        // Do not send to a recycled HWND, even in a failed experiment.
        unsafe {
            if self.hwnd.is_null()
                || GetWindowThreadProcessId(self.hwnd, &mut pid) == 0
                || pid != self.pid
                || WaitForSingleObject(self.child.process, 0) != WAIT_TIMEOUT
            {
                return Err(io::Error::other(format!(
                    "测试窗口已消失或身份不符，{}",
                    self.exit_status()
                )));
            }
            if PostMessageW(self.hwnd, WM_CLOSE, 0, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    fn close(&self) -> io::Result<()> {
        self.post_close()?;
        // SAFETY: only wait on, and read the status of, our own process.
        unsafe {
            let state = WaitForSingleObject(self.child.process, 5000);
            if state == WAIT_TIMEOUT {
                // Keep the five-second failure even if teardown later finishes.
                // Observe the delayed exit without terminating any process.
                let _ = WaitForSingleObject(self.child.process, 25000);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "测试窗口关闭超过 5 秒，追加观察最多 25 秒后{}",
                        self.exit_status()
                    ),
                ));
            }
            if state != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 1;
            if GetExitCodeProcess(self.child.process, &mut code) == 0 || code != 0 {
                return Err(io::Error::other(format!(
                    "测试窗口异常退出，{}",
                    self.exit_status()
                )));
            }
        }
        self.child.wait_empty()?;
        println!("GUI 和本轮辅助进程已全部退出。");
        Ok(())
    }
}

fn binary() -> io::Result<PathBuf> {
    let here = env::current_exe()?;
    let parent = here.parent().ok_or(io::ErrorKind::NotFound)?;
    let mut dir = parent;
    if dir.ends_with("examples") && !dir.join("taskfoot-gui.exe").exists() {
        dir = dir.parent().ok_or(io::ErrorKind::NotFound)?;
    }
    directory_id(dir)?;
    let exe = dir.join("taskfoot-gui.exe");
    plain_binary(&exe)?;
    Ok(exe)
}
fn plain_binary(exe: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(exe)?;
    use std::os::windows::fs::MetadataExt;
    check(
        meta.is_file() && meta.file_attributes() & 0x400 == 0,
        "请先构建同版本桌面和终端程序",
    )
}

fn mid(values: &mut [u128]) -> f64 {
    values.sort_unstable();
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) as f64 / 2.
}

fn compare_cli(exe: &Path, root: &Path, data: &Path, repeat: usize) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut times = Vec::new();
    let mut working = Vec::new();
    let mut commit = Vec::new();
    // Launch the same binary afresh for each measurement. Measure the child
    // handle only. This is an observation of OS peaks sampled before exit.
    for _ in 0..repeat {
        let start = Instant::now();
        let mut child = Command::new(exe)
            .current_dir(root)
            .env("LOCALAPPDATA", root)
            .env("TEMP", data)
            .env("TMP", data)
            .args(["scan", "--brief", "--by-allocated", "--deep", "--root"])
            .arg(data)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let process = child.as_raw_handle();
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut peak = 0;
        let mut pagefile = 0;
        let size = size_of_val(&m) as u32;
        loop {
            // SAFETY: Child retains the process handle through this loop.
            if unsafe {
                GetProcessMemoryInfo(
                    process,
                    (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    size,
                )
            } != 0
            {
                peak = peak.max(m.PeakWorkingSetSize);
                pagefile = pagefile.max(m.PeakPagefileUsage);
            }
            if unsafe { WaitForSingleObject(process, 1) } != WAIT_TIMEOUT {
                break;
            }
        }
        check(child.wait()?.success(), "短命令未能完整盘点合成目录")?;
        times.push(start.elapsed().as_millis());
        if peak > 0 && pagefile > 0 {
            working.push(peak as u128);
            commit.push(pagefile as u128);
        }
    }
    let first = times[0];
    println!(
        "CLI 新进程  scan --brief --deep --by-allocated    首轮 {first} ms    {repeat} 次中位数 {:.1} ms",
        mid(&mut times)
    );
    check(!working.is_empty(), "未取得短命令内存样本")?;
    let mib = 1048576.;
    let median = mid(&mut working) / mib;
    println!(
        "退出前采样 {}/{repeat} 次    峰值工作集中位数 {median:.2} MiB    范围 {:.2}–{:.2} MiB    峰值提交中位数 {:.2} MiB",
        working.len(),
        working[0] as f64 / mib,
        working[working.len() - 1] as f64 / mib,
        mid(&mut commit) / mib
    );
    Ok(())
}

fn options(args: impl IntoIterator<Item = OsString>) -> io::Result<(usize, bool)> {
    // Long series reuse one fixture and one window. Do not multiply the
    // number of CLI launches or accept a path in this mode.
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|s| s == "--repeat") {
        args.next();
        let repeat = args
            .next()
            .as_deref()
            .and_then(OsStr::to_str)
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| (1..=1000).contains(n) && args.next().is_none())
            .ok_or_else(|| io::Error::other("用法为 --repeat <1–1000 次>，单独使用"))?;
        return Ok((repeat, false));
    }
    let (mut repeat, mut compare) = (8, false);
    for flag in args {
        match flag.to_str() {
            Some("--stress") if repeat == 8 => repeat = 70,
            Some("--compare") if !compare => compare = true,
            _ => {
                return Err(io::Error::other(
                    "只接受 --stress 和 --compare 各一次，或单独使用 --repeat <次数>",
                ));
            }
        }
    }
    Ok((repeat, compare))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_report_fails_the_benchmark_even_if_the_host_recovered() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let base_id = directory_id(&base).unwrap();
        let root = base.join(format!("browser-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let id = directory_id(&root).unwrap();
        let state = root.join("TaskFoot");
        fs::create_dir(&state).unwrap();
        let profile = browser_data::Profile::new(&root).unwrap();
        let crash = state.join("WebView/EBWebView/Crashpad");
        let reports = crash.join("reports");
        fs::create_dir(&crash).unwrap();
        fs::create_dir(&reports).unwrap();
        let verified = directory_id(&reports).unwrap();
        profile.check_reports().unwrap();
        let file = reports.join("synthetic.DMP");
        // Hold an exclusive, empty file. The check uses names only.
        let locked = fs::OpenOptions::new()
            .write(true)
            .share_mode(0)
            .create_new(true)
            .open(&file)
            .unwrap();
        let err = profile.check_reports().unwrap_err();
        assert!(err.to_string().contains("1 份 WebView2"));
        drop(locked);
        assert_eq!(directory_id(&reports).unwrap(), verified);
        fs::remove_file(file).unwrap();
        profile.finish().unwrap();
        assert_eq!(directory_id(&base).unwrap(), base_id);
        assert_eq!(directory_id(&root).unwrap(), id);
        fs::remove_dir(state).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn isolated_browser_temp_never_mutates_the_measurement_or_accepts_unknown_data() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let parent_id = directory_id(&parent).unwrap();
        let root = parent.join(format!("browser-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let id = directory_id(&root).unwrap();
        let state = root.join("TaskFoot");
        fs::create_dir(&state).unwrap();
        let sample = root.join("sample");
        fs::create_dir(&sample).unwrap();
        for (accepted, bytes) in [(true, 1922), (true, 0), (false, 1922), (false, 0)] {
            let profile = browser_data::Profile::new(&root).unwrap();
            let scratch = browser_data::temporary(&root);
            let variables = environment(&root, false);
            for key in ["TEMP", "TMP"] {
                let expected: Vec<_> = format!("{key}={}", scratch.display())
                    .encode_utf16()
                    .collect();
                assert!(variables.split(|w| *w == 0).any(|v| v == expected));
            }
            let transfers = scratch.join("msedgeedge_BITS_1024_333");
            fs::create_dir(&transfers).unwrap();
            let file = transfers.join(if accepted { "BITFE1.tmp" } else { "notes.txt" });
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .attributes(FILE_ATTRIBUTE_HIDDEN)
                .open(&file)
                .unwrap()
                .set_len(bytes)
                .unwrap();
            assert_eq!(profile.finish().is_ok(), accepted);
            assert_eq!(file.try_exists().unwrap(), !accepted);
            assert!(fs::read_dir(&sample).unwrap().next().is_none());
            if !accepted {
                assert_eq!(fs::metadata(&file).unwrap().len(), bytes);
                fs::remove_file(file).unwrap();
                fs::remove_dir(transfers).unwrap();
                fs::remove_dir(scratch).unwrap();
                fs::remove_dir(state.join("WebView/EBWebView")).unwrap();
                fs::remove_dir(state.join("WebView")).unwrap();
                fs::remove_dir(state.join("space")).unwrap();
            }
        }
        assert_eq!(directory_id(&root).unwrap(), id);
        assert_eq!(directory_id(&parent).unwrap(), parent_id);
        for empty in [sample, state, root] {
            fs::remove_dir(empty).unwrap();
        }
    }

    #[test]
    fn benchmark_refuses_an_unexpected_drive_journal() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let base_id = directory_id(&parent).unwrap();
        let root = parent.join(format!("browser-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = root.join("TaskFoot");
        fs::create_dir(&state).unwrap();
        let profile = browser_data::Profile::new(&root).unwrap();
        let space = state.join("space");
        let reserved = directory_id(&space).unwrap();
        let sentinel = space.join(taskfoot::space::JOURNAL_FILE);
        fs::write(&sentinel, b"unrelated").unwrap();
        assert!(profile.finish().is_err());
        assert_eq!(directory_id(&parent).unwrap(), base_id);
        assert_eq!(directory_id(&space).unwrap(), reserved);
        assert_eq!(fs::read(&sentinel).unwrap(), b"unrelated");
        fs::remove_file(sentinel).unwrap();
        for dir in [space, state, root] {
            fs::remove_dir(dir).unwrap();
        }
    }
    #[test]
    fn a_replaced_browser_folder_is_never_ours_to_clean() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let parent_id = directory_id(&parent).unwrap();
        let root = parent.join(format!("browser-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = root.join("TaskFoot");
        fs::create_dir(&state).unwrap();
        let profile = browser_data::Profile::new(&root).unwrap();
        let home = state.join("WebView");
        let browser = home.join("EBWebView");
        let keep = root.join("original");
        fs::rename(&browser, &keep).unwrap();
        fs::create_dir(&browser).unwrap();
        let sentinel = browser.join("new.txt");
        fs::write(&sentinel, b"test").unwrap();
        assert!(profile.finish().is_err());
        assert_eq!(fs::metadata(&sentinel).unwrap().len(), 4);
        assert_eq!(directory_id(&parent).unwrap(), parent_id);
        fs::remove_file(sentinel).unwrap();
        for dir in [
            keep,
            browser,
            browser_data::temporary(&root),
            home,
            state.join("space"),
            state,
            root,
        ] {
            fs::remove_dir(dir).unwrap();
        }
    }
    #[test]
    fn comparison_is_explicit_and_never_accepts_user_paths() {
        let parse = |a: &[&str]| options(a.iter().map(OsString::from));
        assert_eq!(parse(&[]).unwrap(), (8, false));
        assert_eq!(parse(&["--stress"]).unwrap(), (70, false));
        assert_eq!(parse(&["--compare"]).unwrap(), (8, true));
        assert_eq!(parse(&["--compare", "--stress"]).unwrap(), (70, true));
        assert!(parse(&["--compare", "--compare"]).is_err());
        assert!(parse(&["--stress", "--stress"]).is_err());
        assert!(parse(&["--compare", "--root", "my-path"]).is_err());
        assert_eq!(parse(&["--repeat", "1000"]).unwrap(), (1000, false));
        for count in ["0", "-1", "+100", "1001", "root", "1.5"] {
            assert!(parse(&["--repeat", count]).is_err());
        }
        assert!(parse(&["--repeat"]).is_err());
        assert!(parse(&["--repeat", "12", "--compare"]).is_err());
        assert!(parse(&["--stress", "--repeat", "3"]).is_err());
        assert!(parse(&["--repeat", "7", "--root", "sample"]).is_err());
        assert_eq!(mid(&mut [120, 132, 122, 129]), 125.5);
    }
}

fn live_test(stress: bool, page: Page) -> io::Result<()> {
    let exe = binary()?;
    let cwd = env::current_dir()?;
    let parent = directory_id(&cwd)?;
    let root = cwd.join(format!("taskfoot-live-bench-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let id = directory_id(&root)?;
    let data = root.join("sample");
    fs::create_dir(&data)?;
    let sample = directory_id(&data)?;
    let state = root.join("TaskFoot");
    fs::create_dir(&state)?;
    let initial = directory_id(&state)?;
    let native = matches!(page, Page::Live | Page::Soak(_, soak::View::Lite));
    let profile = (!native)
        .then(|| browser_data::Profile::new(&root))
        .transpose()?;
    println!(
        "独立桌面仅打印工作台进程组的计数器。本轮样本目录 {}",
        root.display()
    );
    let open = Instant::now();
    let app = App::start(&exe, &root, &data, page)?;
    let title = match page {
        Page::Soak(_, view) => view.title(),
        Page::Full | Page::Standby { .. } => "实时总览",
        _ => "轻量首页",
    };
    println!(
        "找到 {title} 窗口并请求重绘用时 {} ms",
        open.elapsed().as_millis()
    );
    let observation = match page {
        Page::Soak(minutes, view) => soak::run(&app, minutes, view),
        Page::Standby { rounds, close } => soak::standby(&app, rounds, close, profile.as_ref()),
        Page::Minimize(rounds) => soak::minimize(&app, rounds),
        _ => exercise(&app, stress, page, title, profile.as_ref()),
    };
    // A counter or threshold failure is still a normal close. Stop cleanup
    // if we cannot confirm the GUI and its private job have exited.
    if let Err(err) = &observation {
        eprintln!("桌面观测失败，{err}");
    }
    let closed = app.close();
    drop(app);
    if let Err(close) = closed {
        if let Some(profile) = &profile
            && let Err(e) = profile.check_reports()
        {
            eprintln!("{e}");
        }
        return Err(match observation {
            Err(observed) => {
                io::Error::new(close.kind(), format!("{observed}。关闭检查也失败，{close}"))
            }
            Ok(()) => close,
        });
    }
    if let Some(profile) = profile {
        profile.finish()?;
    } else {
        check(
            !state.join("WebView").try_exists()?,
            "轻量模式意外创建了浏览器配置",
        )?;
    }
    check(
        directory_id(&cwd)? == parent
            && directory_id(&root)? == id
            && directory_id(&data)? == sample
            && directory_id(&state)? == initial,
        "测试目录身份变化，保留本轮样本",
    )?;
    fs::remove_dir(state)?;
    fs::remove_dir(data)?;
    fs::remove_dir(root)?;
    observation
}

fn exercise(
    app: &App,
    stress: bool,
    page: Page,
    title: &str,
    profile: Option<&browser_data::Profile>,
) -> io::Result<()> {
    if let Page::Switch(total) = page {
        // The same host survives every batch. Compare it after identical
        // warmups, idle intervals and surface releases, not at burst peaks.
        for start in (0..total).step_by(100) {
            if start != 0 {
                // SAFETY: the same test-owned window was minimized below.
                unsafe { ShowWindow(app.hwnd, SW_RESTORE) };
                thread::sleep(Duration::from_secs(1));
                check(unsafe { IsIconic(app.hwnd) } == 0, "首页没有恢复")?;
                app.render()?;
            }
            let batch = Page::Switch((total - start).min(100));
            exercise_batch(app, stress, batch, title, start, profile)?;
        }
        return Ok(());
    }
    exercise_batch(app, stress, page, title, 0, profile)
}

fn exercise_batch(
    app: &App,
    stress: bool,
    page: Page,
    title: &str,
    start: usize,
    profile: Option<&browser_data::Profile>,
) -> io::Result<()> {
    let started = Instant::now();
    for second in [4, 12, 30, 60, 90, 120] {
        if second > 12 && !stress {
            break;
        }
        thread::sleep(Duration::from_secs(second).saturating_sub(started.elapsed()));
        check(app.title().ends_with(title), "未停留在总览")?;
        let (_, group) = app.snapshot(&format!("总览 {second} 秒"))?;
        if !matches!(page, Page::Full) {
            check(group.count() == 1, "轻量模式出现额外子进程")?;
        }
    }
    if let Page::Switch(rounds) = page {
        handles::record(app, "initial", start);
        for i in (start + 1)..=(start + rounds) {
            app.switch("实时总览")?;
            thread::sleep(Duration::from_secs(4));
            let group = app.before_transition(&format!("第 {i} 次打开完整工作台"))?;
            app.switch("轻量首页")?;
            let start = Instant::now();
            group.wait(start)?;
            thread::sleep(Duration::from_secs(5).saturating_sub(start.elapsed()));
            let (_, after) = app.snapshot(&format!("第 {i} 次返回首页"))?;
            handles::record(app, "returned", i);
            check(
                after.count() == 1 && app.child.accounting()?.ActiveProcesses == 1,
                "返回后仍有新的工作台子进程",
            )?;
            // Do not keep recreating a failing runtime and accumulating
            // crash files. The original helpers have all exited by now.
            if let Some(profile) = profile {
                profile.check_reports()?;
            }
        }
        if stress {
            let waiting = Instant::now();
            for second in [30, 60, 90, 120, 180, 300, 600] {
                // Large bursts can outlive the two-minute post-switch window.
                if second > 120 && rounds < 30 {
                    break;
                }
                thread::sleep(Duration::from_secs(second).saturating_sub(waiting.elapsed()));
                let (_, after) = app.snapshot(&format!("切换后 {second} 秒"))?;
                handles::record(app, "settled", second as usize);
                check(
                    after.count() == 1 && app.child.accounting()?.ActiveProcesses == 1,
                    "等待时出现额外子进程",
                )?;
            }
        }
    }
    // SAFETY: this is the benchmark's own window on its own desktop.
    unsafe {
        ShowWindow(app.hwnd, SW_MINIMIZE);
    }
    thread::sleep(Duration::from_secs(2));
    app.counters("最小化 2 秒后")?;
    thread::sleep(Duration::from_secs(8));
    app.counters("最小化 10 秒后")?;
    if let Page::Switch(rounds) = page {
        handles::record(app, "minimized", start + rounds);
        check(
            app.child.accounting()?.ActiveProcesses == 1,
            "最小化后仍有其他进程",
        )?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if env::args_os().nth(1).as_deref() == Some(OsStr::new("--timeline")) {
        let stress = env::args_os().skip(2).eq([OsString::from("--stress")]);
        check(
            stress || env::args_os().count() == 2,
            "用法为 --timeline [--stress]",
        )?;
        return trace_bench::timeline(&binary()?, stress);
    }
    if let Some(page) = soak::options(env::args_os().skip(1))? {
        return live_test(true, page);
    }
    let page = match env::args_os()
        .nth(1)
        .and_then(|s| s.into_string().ok())
        .as_deref()
    {
        Some("--overview") => Some(Page::Live),
        Some("--full") => Some(Page::Full),
        Some("--switch") => Some(Page::Switch(if env::args_os().len() == 3 { 10 } else { 3 })),
        _ => None,
    };
    if let Some(page) = page {
        let stress = env::args_os().skip(2).eq([OsString::from("--stress")]);
        check(
            stress || env::args_os().count() == 2,
            "用法为 --overview、--full 或 --switch，后可加 --stress",
        )?;
        return live_test(stress, page);
    }
    if env::args_os().nth(1).as_deref() == Some(OsStr::new("--resources")) {
        let (repeat, compare) = options(env::args_os().skip(2))?;
        check(!compare, "用法为 --resources [--stress | --repeat 次数]")?;
        return trace_bench::run(&binary()?, repeat);
    }
    let folders = env::args_os().nth(1).as_deref() == Some(OsStr::new("--folders"));
    let (repeat, compare) = options(env::args_os().skip(if folders { 2 } else { 1 }))?;
    let exe = binary()?;
    let cli = exe.with_file_name("taskfoot.exe");
    if compare {
        plain_binary(&cli)?;
    }
    let cwd = env::current_dir()?;
    let parent = directory_id(&cwd)?;
    let root = cwd.join(format!("taskfoot-gui-bench-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let id = directory_id(&root)?;
    let data = root.join("sample");
    fs::create_dir(&data)?;
    let sample = directory_id(&data)?;
    println!(
        "本轮在 {} 造 10,000 个 128 B 文件，只有成功核对后才移除。",
        root.display()
    );
    let grid = bench_grid::Grid::create(&data, sample)?;
    let state = root.join("TaskFoot");
    fs::create_dir(&state)?;
    let state_id = directory_id(&state)?;
    let profile = (!folders)
        .then(|| browser_data::Profile::new(&root))
        .transpose()?;
    let page = if folders { Page::Folder } else { Page::Disk };
    let start = Instant::now();
    let app = App::start(&exe, &root, &data, page)?;
    println!("启动至首轮扫描完成 {} ms", start.elapsed().as_millis());
    app.measure(repeat, folders)?;
    drop(app);
    if let Some(profile) = profile {
        profile.finish()?;
    } else {
        check(
            !state.join("WebView").try_exists()?,
            "轻量盘点意外启动了工作台",
        )?;
    }
    check(directory_id(&state)? == state_id, "测试状态目录已变化")?;
    fs::remove_dir(&state)?;
    if compare {
        check(
            directory_id(&data)? == sample
                && directory_id(&root)? == id
                && directory_id(&cwd)? == parent,
            "合成目录已变化",
        )?;
        compare_cli(&cli, &root, &data, repeat)?;
    }
    let totals = taskfoot::disk::inventory(&root, taskfoot::contracts::Budget::DEEP)?;
    check(
        totals.scan.complete
            && totals.scan.logical_bytes == 1_280_000
            && totals.stats.entries_seen == 10401
            && totals.root_id == id
            && directory_id(&data)? == sample
            && directory_id(&root)? == id
            && directory_id(&cwd)? == parent,
        "测试目录身份或内容不符，保留本轮夹具",
    )?;
    grid.finish(&data, sample)?;
    fs::remove_dir(&data)?;
    fs::remove_dir(&root)?;
    println!("本轮合成目录已移除。");
    Ok(())
}
