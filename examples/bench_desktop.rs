//! Run only with trusted matching TaskFoot binaries. A new, non-input Windows
//! desktop allows ordinary WM_PAINT delivery without interacting with the
//! user's windows. Measure only processes created here.
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use taskfoot::disk::directory_id;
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
    UI::{HiDpi::*, Input::KeyboardAndMouse::VK_F5, WindowsAndMessaging::*},
};

fn check(value: bool, why: &str) -> io::Result<()> {
    if value {
        Ok(())
    } else {
        Err(io::Error::other(why.to_owned()))
    }
}
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn environment(root: &Path, data: &Path) -> Vec<u16> {
    let mut vars: Vec<_> = env::vars_os()
        .filter(|(k, _)| {
            !matches!(
                k.to_string_lossy().to_ascii_uppercase().as_str(),
                "TMP" | "TEMP" | "LOCALAPPDATA"
            )
        })
        .collect();
    for (name, p) in [("TEMP", data), ("TMP", data), ("LOCALAPPDATA", root)] {
        vars.push((OsString::from(name), p.as_os_str().to_owned()));
    }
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

struct App {
    desktop: HDESK,
    process: HANDLE,
    pid: u32,
    hwnd: HWND,
}
impl Drop for App {
    fn drop(&mut self) {
        // Never use a PID after the original process has signalled. A
        // timeout preserves the synthetic directory for inspection.
        unsafe {
            if !self.process.is_null() {
                if !self.hwnd.is_null() && WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                    WaitForSingleObject(self.process, 4000);
                }
                CloseHandle(self.process);
            }
            CloseDesktop(self.desktop);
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
            let mut class = [0; 64];
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if String::from_utf16_lossy(&class[..n as usize]) == "TaskFootDesktop" {
                app.hwnd = hwnd;
                return 0;
            }
        }
        1
    }
}
impl App {
    fn start(exe: &Path, root: &Path, data: &Path, tracking: bool) -> io::Result<Self> {
        let mut name = wide(format!("TaskFoot-{}", Uuid::new_v4()));
        let mut block = environment(root, data);
        let mut command = OsString::from("\"");
        command.push(exe);
        command.push(if tracking {
            "\" --history"
        } else {
            "\" --scan"
        });
        let mut command = wide(command);
        // SAFETY: all input strings, the environment and the startup
        // structure live through CreateProcessW. No handles are inherited.
        unsafe {
            let desktop = CreateDesktopW(
                name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS
                    | DESKTOP_CREATEWINDOW
                    | DESKTOP_CREATEMENU
                    | DESKTOP_ENUMERATE,
                null(),
            );
            check(!desktop.is_null(), "当前会话不能新建测试桌面")?;
            let mut app = Self {
                desktop,
                process: null_mut(),
                pid: 0,
                hwnd: null_mut(),
            };
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: name.as_mut_ptr(),
                dwFlags: STARTF_USESHOWWINDOW,
                wShowWindow: SW_HIDE as u16,
                ..Default::default()
            };
            let mut child = PROCESS_INFORMATION::default();
            if CreateProcessW(
                wide(exe).as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                block.as_mut_ptr().cast(),
                wide(root).as_ptr(),
                &startup,
                &mut child,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            CloseHandle(child.hThread);
            app.process = child.hProcess;
            app.pid = child.dwProcessId;
            let start = Instant::now();
            let expected = if tracking {
                "追踪中"
            } else {
                "空间盘点"
            };
            while app.hwnd.is_null() || !app.title().ends_with(expected) {
                check(
                    WaitForSingleObject(app.process, 0) == WAIT_TIMEOUT
                        && start.elapsed() < Duration::from_secs(8),
                    "桌面窗口未成功启动",
                )?;
                EnumDesktopWindows(desktop, Some(find), &mut app as *mut _ as isize);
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
    fn scan(&self, click: bool) -> io::Result<u128> {
        let start = Instant::now();
        // The first click exercises ordinary mouse focus and input services.
        // All messages are sent to our newly created window on a private
        // desktop. No foreground switching or global input injection.
        if click {
            let mut area = RECT::default();
            let mut pid = 0;
            unsafe {
                check(
                    GetWindowThreadProcessId(self.hwnd, &mut pid) != 0
                        && pid == self.pid
                        && WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT
                        && GetClientRect(self.hwnd, &mut area) != 0,
                    "无法核实本轮窗口",
                )?;
                let dpi = GetDpiForWindow(self.hwnd) as i32;
                let px = |n: i32| (n * dpi + 48) / 96;
                let x = area.right - px(76);
                let y = px(if area.bottom >= px(640) { 91 } else { 77 });
                check(
                    dpi > 0 && x > px(180) && y < area.bottom,
                    "窗口过小，无法点击扫描",
                )?;
                let at = (x | (y << 16)) as isize;
                check(
                    PostMessageW(self.hwnd, WM_LBUTTONDOWN, 1, at) != 0
                        && PostMessageW(self.hwnd, WM_LBUTTONUP, 0, at) != 0,
                    "未接收扫描点击",
                )?;
            }
        } else {
            unsafe {
                check(
                    PostMessageW(self.hwnd, WM_KEYDOWN, VK_F5 as usize, 0) != 0,
                    "测试窗口未接收 F5",
                )?;
                PostMessageW(self.hwnd, WM_KEYUP, VK_F5 as usize, 0);
            }
        }
        let mut began = false;
        loop {
            let title = self.title();
            if title.ends_with("正在扫描目录") {
                began = true;
            }
            if began && title.ends_with("扫描结果") {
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
    fn counters(&self, stage: &str) -> io::Result<u64> {
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        let mut handles = 0;
        unsafe {
            let size = size_of_val(&m) as u32;
            check(
                GetProcessMemoryInfo(
                    self.process,
                    (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    size,
                ) != 0
                    && GetProcessHandleCount(self.process, &mut handles) != 0
                    && GetProcessTimes(
                        self.process,
                        &mut created,
                        &mut exit,
                        &mut kernel,
                        &mut user,
                    ) != 0,
                "无法核对 GUI 计数器",
            )?;
            let mib = |n: usize| n as f64 / 1048576.;
            let ticks =
                |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
            let cpu = ticks(kernel) + ticks(user);
            println!(
                "{stage}    工作集 {:.2} MiB    峰值 {:.2} MiB    私有提交 {:.2} MiB    句柄 {handles}    GDI {}    USER {}    累计 CPU {:.2} ms",
                mib(m.WorkingSetSize),
                mib(m.PeakWorkingSetSize),
                mib(m.PrivateUsage),
                GetGuiResources(self.process, GR_GDIOBJECTS),
                GetGuiResources(self.process, GR_USEROBJECTS),
                cpu as f64 / 10000.
            );
            Ok(cpu)
        }
    }
    fn measure(&self, repeat: usize) -> io::Result<()> {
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
        self.counters("打开，未激活")?;
        let mut times = vec![];
        for i in 1..=repeat {
            times.push(self.scan(i == 1)?);
            thread::sleep(Duration::from_millis(75));
            if i == 1 {
                self.counters("鼠标点击后，扫描 1")?;
            } else if i == repeat || i % 10 == 0 {
                self.counters(&format!("扫描 {i}"))?;
            }
        }
        let start = self.counters("静置前")?;
        thread::sleep(Duration::from_secs(5));
        let end = self.counters("静置后")?;
        let first = times[0];
        let median = mid(&mut times);
        println!(
            "鼠标首轮 {first} ms    {repeat} 次中位数 {median:.1} ms    静置 5 秒 CPU 增量 {:.2} ms",
            (end - start) as f64 / 10000.
        );
        self.close()
    }
    fn close(&self) -> io::Result<()> {
        unsafe {
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            let mut code = 1;
            check(
                WaitForSingleObject(self.process, 5000) == WAIT_OBJECT_0
                    && GetExitCodeProcess(self.process, &mut code) != 0
                    && code == 0,
                "窗口未正常退出",
            )?;
        }
        println!("GUI 已正常退出。");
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
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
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
    let (mut repeat, mut compare) = (8, false);
    for flag in args {
        match flag.to_str() {
            Some("--stress") if repeat == 8 => repeat = 70,
            Some("--compare") if !compare => compare = true,
            _ => {
                return Err(io::Error::other(
                    "只接受 --stress 和 --compare 各一次，不读取用户目录参数",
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
    fn comparison_is_explicit_and_never_accepts_user_paths() {
        let parse = |a: &[&str]| options(a.iter().map(OsString::from));
        assert_eq!(parse(&[]).unwrap(), (8, false));
        assert_eq!(parse(&["--stress"]).unwrap(), (70, false));
        assert_eq!(parse(&["--compare"]).unwrap(), (8, true));
        assert_eq!(parse(&["--compare", "--stress"]).unwrap(), (70, true));
        assert!(parse(&["--compare", "--compare"]).is_err());
        assert!(parse(&["--stress", "--stress"]).is_err());
        assert!(parse(&["--compare", "--root", "my-path"]).is_err());
        assert_eq!(mid(&mut [120, 132, 122, 129]), 125.5);
    }
}

fn main() -> io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if env::args_os().nth(1).as_deref() == Some(OsStr::new("--resources")) {
        let stress = env::args_os().skip(2).eq([OsString::from("--stress")]);
        check(
            stress || env::args_os().count() == 2,
            "用法为 --resources [--stress]",
        )?;
        return trace_bench::run(&binary()?, stress);
    }
    let (repeat, compare) = options(env::args_os().skip(1))?;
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
    for i in 0..100 {
        let dir = data.join(format!("case-{i}/node_modules/dep/src"));
        fs::create_dir_all(&dir)?;
        directory_id(&dir)?;
        for j in 0..100 {
            File::create_new(dir.join(format!("chunk-{j}.js")))?.write_all(&[0; 128])?;
        }
    }
    App::start(&exe, &root, &data, false)?.measure(repeat)?;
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
    fs::remove_dir_all(&root)?;
    println!("本轮合成目录已移除。");
    Ok(())
}
