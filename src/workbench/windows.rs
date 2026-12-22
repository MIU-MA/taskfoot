//! Windows bindings. Use the same pinned NTFS reader and task records as the CLI.
use super::{
    ResultData,
    service::{CHANGED, run_id},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};
pub use taskfoot::{desktop::run_tracked, disk::Progress};
use taskfoot::{
    desktop::{self, Denied, Manage},
    disk::{self, Inventory, selection},
};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::LocalFree,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
    UI::Shell::{
        CommandLineToArgvW, FOLDERID_Downloads, SHGetKnownFolderPath, SHOpenFolderAndSelectItems,
        SHParseDisplayName,
    },
};

pub fn safe_workspace(path: &Path) -> bool {
    disk::directory_id(path).is_ok()
}

pub fn split(line: &str) -> Result<Vec<OsString>, String> {
    const INVALID: &str = "请填写完整的程序和参数，路径有空格时请加双引号";
    if line.is_empty() || line.contains(['\n', '\r', '\0']) {
        return Err(INVALID.into());
    }
    let (mut inside, mut slash) = (false, 0);
    for ch in line.chars() {
        if ch == '"' && slash % 2 == 0 {
            inside = !inside
        }
        slash = if ch == '\\' { slash + 1 } else { 0 };
    }
    if inside {
        return Err(INVALID.into());
    }
    let input: Vec<_> = format!("_ {line}").encode_utf16().chain([0]).collect();
    let mut count = 0;
    // SAFETY: CommandLineToArgvW allocates one argument table containing
    // count NUL-terminated strings. Copy all strings before freeing the table.
    let mut args = Vec::new();
    unsafe {
        let argv = CommandLineToArgvW(input.as_ptr(), &mut count);
        if argv.is_null() {
            return Err(INVALID.into());
        }
        for i in 1..count {
            args.push(copy_wide(*argv.add(i as usize)));
        }
        LocalFree(argv.cast());
    }
    let exe = args.first().filter(|e| !e.is_empty()).ok_or(INVALID)?;
    if let Some(ext) = Path::new(exe).extension()
        && !ext.eq_ignore_ascii_case("exe")
        && !ext.eq_ignore_ascii_case("com")
    {
        return Err("脚本请明确指定解释器，例如 node.exe 或 python.exe".into());
    }
    Ok(args)
}

// SAFETY: callers provide shell-owned NUL-terminated strings.
unsafe fn copy_wide(ptr: *const u16) -> OsString {
    let mut len = 0;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1
        }
        OsString::from_wide(std::slice::from_raw_parts(ptr, len))
    }
}

/// Own both the subscription and its view. Unsubscribe while the COM
/// controller is still alive, including on F6 and the standby path.
pub struct WatchedView {
    web: wry::WebView,
    token: i64,
}

impl std::ops::Deref for WatchedView {
    type Target = wry::WebView;
    fn deref(&self) -> &Self::Target {
        &self.web
    }
}

impl Drop for WatchedView {
    fn drop(&mut self) {
        use wry::WebViewExtWindows;
        // SAFETY: same view, token and UI apartment as add_ProcessFailed.
        let _ = unsafe { self.web.webview().remove_ProcessFailed(self.token) };
    }
}

/// Queue a host event. Closing a controller inside its own callback would
/// re-enter WebView2. A GPU process exit alone does not invalidate the page.
pub fn watch_renderer(
    web: wry::WebView,
    proxy: tao::event_loop::EventLoopProxy<super::Notice>,
    session: Uuid,
) -> windows::core::Result<WatchedView> {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED as BROWSER,
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED as GPU,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED as RENDERER,
        },
        ProcessFailedEventHandler,
    };
    use wry::WebViewExtWindows;
    let report = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = Default::default();
        // SAFETY: valid out parameter, called on the controller's UI thread.
        unsafe {
            args.ProcessFailedKind(&mut kind)?;
        }
        if kind == BROWSER || kind == RENDERER {
            let _ = proxy.send_event(super::Notice::ViewFailed(session));
        } else if kind == GPU {
            let _ = proxy.send_event(super::Notice::GraphicsFailed(session));
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: the owned callback contains no borrowed state or WebView refs.
    unsafe {
        web.webview().add_ProcessFailed(&report, &mut token)?;
    }
    Ok(WatchedView { web, token })
}

pub fn idle(web: &wry::WebView, minimized: bool) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::ICoreWebView2_3, TrySuspendCompletedHandler,
    };
    use windows::core::Interface;
    use wry::WebViewExtWindows;
    // Suspend/Resume already manage the memory target. Setting a second
    // target while suspended is ignored and can leave a stale low target.
    let _ = web.set_visible(!minimized);
    if let Ok(view) = web.webview().cast::<ICoreWebView2_3>() {
        // SAFETY: the runtime owns the completion handler. No borrowed state
        // is captured. Host-side polling is gated even if suspension is denied.
        unsafe {
            if minimized {
                let _ =
                    view.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            } else {
                let _ = view.Resume();
            }
        }
    }
}

fn downloads() -> Option<PathBuf> {
    let mut path = ptr::null_mut();
    // SAFETY: on success the shell owns a single task allocator string.
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, ptr::null_mut(), &mut path);
        let result = (hr >= 0 && !path.is_null()).then(|| PathBuf::from(copy_wide(path)));
        CoTaskMemFree(path.cast());
        result
    }
}
pub fn places() -> ResultData {
    Ok(
        json!({"temp":std::env::temp_dir(),"local":std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        "downloads":downloads(),"profile":std::env::home_dir()}),
    )
}
pub fn open_bin() -> Result<(), String> {
    use windows_sys::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::w,
    };
    // SAFETY: user-initiated navigation to one constant shell namespace.
    // No arguments, file paths, commands or shell verbs come from the page.
    unsafe {
        if CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err("无法打开系统回收站".into());
        }
        let status = ShellExecuteW(
            ptr::null_mut(),
            w!("open"),
            w!("shell:RecycleBinFolder"),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
        CoUninitialize();
        if status as isize <= 32 {
            return Err("无法打开系统回收站".into());
        }
    }
    Ok(())
}
pub fn reveal(path: &Path) -> Result<(), String> {
    let text: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let fail = "资源管理器无法定位此项";
    // SAFETY: initialize this worker's apartment and pass an absolute,
    // identity-checked filesystem item to Explorer. No shell command line.
    unsafe {
        if CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(fail.into());
        }
        let mut item = ptr::null_mut();
        let hr = SHParseDisplayName(
            text.as_ptr(),
            ptr::null_mut(),
            &mut item,
            0,
            ptr::null_mut(),
        );
        let ok =
            hr >= 0 && !item.is_null() && SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) >= 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        if !ok {
            return Err(fail.into());
        }
    }
    Ok(())
}

const OPEN: &str =
    "无法扫描该位置。请选择有权限的本机 NTFS 子目录，避开盘根、主目录、系统目录和链接";
const HISTORY: &str = "账单还没有写完，或记录无法安全读取";
// Keep the final external call out of all test builds. A test can exercise
// the full confirmation path, including failure, without touching the bin.
fn send_to_bin(path: &Path) -> ResultData {
    #[cfg(any(test, feature = "workbench-check"))]
    {
        let _ = path;
        Err("测试版本已拦截系统回收请求".into())
    }
    #[cfg(not(any(test, feature = "workbench-check")))]
    {
        trash::delete(path)
            .map_err(|_| "系统未能回收此项。请检查占用和回收站设置，刷新后核对原位置")?;
        Ok(json!("recycled"))
    }
}
pub struct Browse {
    root: PathBuf,
    inventory: Inventory,
    product_keys: Vec<String>,
    keys: Vec<String>,
    large: Vec<(String, bool, usize)>,
    blocks: Vec<Option<&'static str>>,
}
impl Browse {
    pub fn compare(&self, now: &Self) -> Value {
        let d = desktop::Previous::capture(&self.inventory).compare(&now.inventory);
        let changes = d
            .rows
            .iter()
            .zip(&now.inventory.space)
            .filter(|(line, _)| line.changed)
            .map(|(line, row)| json!({"name":row.path,"summary":line.short,"detail":line.detail}))
            .collect::<Vec<_>>();
        json!({"logical":d.total,"allocated":d.allocated,"reason":d.reason,"rows":changes,"missing":d.unmatched})
    }
    pub fn restore_marks(&self, basket: &super::basket::Basket, value: &mut Value) {
        if let Some(rows) = value["rows"].as_array_mut() {
            for (row, entry) in rows.iter_mut().zip(&self.inventory.space) {
                if let Some(key) = basket.original_key(entry.identity, &self.root.join(&entry.path))
                {
                    row["selected_key"] = json!(key);
                }
            }
        }
    }
    pub fn equivalent(&self, other: &Self) -> bool {
        let a = &self.inventory;
        let b = &other.inventory;
        self.root == other.root
            && self.blocks == other.blocks
            && a.root_id == b.root_id
            && a.scan.complete
            && b.scan.complete
            && a.insights.by_size == b.insights.by_size
            && a.insights.by_allocation == b.insights.by_allocation
            && a.insights.ecosystems == b.insights.ecosystems
            && a.insights.products == b.insights.products
            && a.stats.entries_seen == b.stats.entries_seen
            && a.stats.location_count == b.stats.location_count
            && a.scan.logical_bytes == b.scan.logical_bytes
            && a.scan.protected_bytes == b.scan.protected_bytes
            && a.scan.warnings == b.scan.warnings
            && a.stats.allocated_bytes == b.stats.allocated_bytes
            && a.space.len() == b.space.len()
            && a.space.iter().zip(&b.space).all(|(x, y)| {
                x.parts == y.parts
                    && x.ecosystems == y.ecosystems
                    && x.path == y.path
                    && x.identity == y.identity
                    && x.metadata_stamp() == y.metadata_stamp()
                    && x.modified_at == y.modified_at
                    && x.allocated_bytes == y.allocated_bytes
                    && x.file_count == y.file_count
                    && x.logical_bytes() == y.logical_bytes()
                    && x.protected_by_reason == y.protected_by_reason
                    && x.protected_bytes() == y.protected_bytes()
                    && x.warnings == y.warnings
                    && x.kind == y.kind
                    && x.archive_bytes == y.archive_bytes
                    && x.dependency_bytes == y.dependency_bytes
            })
    }
    pub fn scan(path: &Path, p: &Progress) -> Result<(Self, Value), String> {
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(OPEN.into());
        }
        let root = std::path::absolute(path).map_err(|_| OPEN)?;
        let mut inventory = disk::interactive(&root, p).map_err(|_| OPEN)?;
        inventory
            .insights
            .products
            .describe(&root, inventory.root_id, p);
        let product_keys = inventory
            .insights
            .products
            .items
            .iter()
            .map(|_| Uuid::new_v4().to_string())
            .collect::<Vec<_>>();
        let mut products = json!(&inventory.insights.products);
        for (i, key) in product_keys.iter().enumerate() {
            products["items"][i]["key"] = json!(key);
        }
        let mut keys = vec![];
        let mut rows = vec![];
        let mut large = vec![];
        let mut blocks = vec![];
        let mut ranked = |files: &[disk::RankedFile], by_allocated| {
            files.iter().enumerate().map(|(index,file)|{
            let key=Uuid::new_v4().to_string();
            large.push((key.clone(),by_allocated,index));
            json!({"key":key,"name":file.path,"dir":false,"logical":file.logical_bytes,"allocated":file.allocated_bytes,"modified":file.modified_at,"category":file.kind})
        }).collect::<Vec<_>>()
        };
        let by_logical = ranked(&inventory.insights.by_size, false);
        let by_allocation = ranked(&inventory.insights.by_allocation, true);
        let location_restriction = selection::scope_block(&root);
        for (index, item) in inventory.space.iter().enumerate() {
            let mut block = selection::restriction(item).or(location_restriction);
            let mut green = false;
            if block.is_none() && item.path == "__pycache__" {
                match selection::for_recycle(&root, &inventory, index, p) {
                    Ok(_) => green = true,
                    Err(reason) => block = Some(reason),
                }
            }
            blocks.push(block);
            let grade = if green {
                "green"
            } else if block.is_some() {
                "red"
            } else {
                "amber"
            };
            let key = Uuid::new_v4().to_string();
            rows.push(json!({"key":key,"name":item.path,"dir":item.kind=="directory",
                "logical":item.logical_bytes(),"allocated":item.allocated_bytes,"count":item.file_count,"modified":item.modified_at,
                "protected":item.protected_bytes(),"reasons":item.protected_by_reason,"block":block,"grade":grade,"ecosystems":item.ecosystems,"slices":{"allocated":item.parts,"logical":[item.dependency_bytes,item.archive_bytes,item.protected_bytes(),item.other_bytes()]},
                "dependency":item.dependency_bytes,"archive":item.archive_bytes,"warnings":item.warnings}));
            keys.push(key);
        }
        let view = json!({"root":root,"is_git":desktop::is_git_root(&root),"rows":rows,"ecosystems":inventory.insights.ecosystems,"large":{"logical":by_logical,"allocated":by_allocation},"logical":inventory.scan.logical_bytes,"allocated":inventory.stats.allocated_bytes,
            "complete":inventory.scan.complete,"skipped":inventory.scan.skipped_entries,"entries":inventory.stats.entries_seen,
            "warnings":inventory.scan.warnings,"reasons":inventory.stats.skipped_by_reason,"count":inventory.stats.location_count,
            "elapsed":inventory.stats.elapsed_ms,"protected":inventory.scan.protected_bytes,
            "products":products});
        // A basket may hold a few previous projections, never the full finding list.
        inventory.scan.findings = vec![];
        inventory.scan.protections = vec![];
        inventory.review_groups = vec![];
        inventory.other_files = vec![];
        Ok((
            Self {
                root,
                inventory,
                product_keys,
                keys,
                large,
                blocks,
            },
            view,
        ))
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn index(&self, key: &str) -> Result<usize, String> {
        self.keys
            .iter()
            .position(|k| k == key)
            .ok_or_else(|| CHANGED.to_owned())
    }
    pub fn cart_item(
        &self,
        key: &str,
    ) -> Result<(PathBuf, taskfoot::contracts::DirectoryId, u64), String> {
        let i = self.index(key)?;
        let r = &self.inventory.space[i];
        if let Some(why) = self.blocks[i]
            .or_else(|| selection::restriction(r))
            .or_else(|| selection::scope_block(&self.root))
        {
            return Err(why.into());
        }
        let checked = selection::selected(&self.root, &self.inventory, i)?;
        Ok((checked.path().to_owned(), r.identity, r.logical_bytes()))
    }
    pub fn probe(&self, key: &str, p: &Progress) -> ResultData {
        let report = disk::lockers::inspect(&self.root, &self.inventory, self.index(key)?, p)?;
        Ok(json!(report))
    }
    fn product(&self, key: &str) -> Result<&disk::review::Product, String> {
        self.product_keys
            .iter()
            .position(|k| k == key)
            .and_then(|i| self.inventory.insights.products.items.get(i))
            .ok_or_else(|| CHANGED.to_owned())
    }
    pub fn assess(&self, key: &str, p: &Progress, commit: bool) -> ResultData {
        let report = self
            .product(key)?
            .assess(&self.root, self.inventory.root_id, p, commit)?;
        Ok(json!(report))
    }
    pub fn registered(id: Uuid, dir: &str, p: &Progress) -> Result<(Self, Value), String> {
        if !matches!(dir, "temp" | "work") {
            return Err(CHANGED.into());
        }
        let (path, expected) = desktop::task_location(id, dir == "work").map_err(|_| CHANGED)?;
        let checked = selection::directory(&path, expected)?;
        Self::scan(checked.path(), p)
    }
    pub fn drill(&self, key: &str, p: &Progress) -> Result<(Self, Value), String> {
        let index = self.index(key)?;
        let row = &self.inventory.space[index];
        if row.kind != "directory" {
            return Err("只能进入文件夹".into());
        }
        let parent = selection::selected(&self.root, &self.inventory, index)?;
        let checked = selection::directory(parent.path(), row.identity)?;
        Self::scan(checked.path(), p)
    }
    pub fn reveal(&self, key: &str) -> Result<(), String> {
        let checked = if let Ok(product) = self.product(key) {
            product.locate(&self.root, self.inventory.root_id)?
        } else if let Some((_, physical, i)) = self.large.iter().find(|(k, _, _)| k == key) {
            let lists = &self.inventory.insights;
            let file = if *physical {
                &lists.by_allocation[*i]
            } else {
                &lists.by_size[*i]
            };
            selection::ranked(&self.root, &self.inventory, file)?
        } else {
            selection::selected(&self.root, &self.inventory, self.index(key)?)?
        };
        reveal(checked.path())
    }
    pub fn recycle(&self, key: &str, p: &Progress, commit: bool) -> ResultData {
        let index = self.index(key)?;
        let row = &self.inventory.space[index];
        let item = selection::for_recycle(&self.root, &self.inventory, index, p)?;
        if commit {
            return send_to_bin(item.path());
        }
        Ok(
            json!({"name":row.path,"path":item.path(),"bytes":row.logical_bytes(),"count":row.file_count,"archive":row.archive_bytes>0}),
        )
    }
}

pub fn reveal_dir(path: &Path) -> Result<(), String> {
    disk::directory_id(path).map_err(|_| CHANGED)?;
    reveal(path)
}

pub fn worktrees(root: &Path, p: &Progress) -> Result<(Value, HashMap<String, PathBuf>), String> {
    let report = desktop::worktrees(root, Some(p)).map_err(|e| match e.kind() {
        io::ErrorKind::Interrupted => "已停止体检".to_owned(),
        io::ErrorKind::NotFound => "当前目录及直接子目录中未发现本地 Git 仓库".to_owned(),
        io::ErrorKind::PermissionDenied => {
            "仓库包含自定义 Git 配置或权限受限，出于只读安全策略已跳过检查".to_owned()
        }
        _ => "无法完成 Git 工作树体检，请确认目录可读且本机已安装 Git".to_owned(),
    })?;
    let mut value = serde_json::to_value(&report).map_err(|_| CHANGED.to_owned())?;
    let mut paths = HashMap::new();
    if let Some(items) = value["worktrees"].as_array_mut() {
        for (item, wt) in items.iter_mut().zip(&report.worktrees) {
            if wt.verified && !wt.missing {
                let key = Uuid::new_v4().to_string();
                item["key"] = json!(key);
                paths.insert(key, PathBuf::from(&wt.path));
            }
        }
    }
    Ok((value, paths))
}

fn decisions(
    id: Uuid,
    what: &Manage,
    cwd: Option<&Path>,
) -> Result<Vec<desktop::Decision>, String> {
    desktop::decide(id, what, cwd).map_err(|err| match err {
        Denied::History => HISTORY.to_owned(),
        Denied::Check(code) => desktop::explain(code).to_string(),
        Denied::Holds(holds) => holds
            .iter()
            .map(|s| desktop::explain(s))
            .collect::<Vec<_>>()
            .join(" · "),
    })
}
pub fn manage(op: &str, id: Uuid, token: &str, cwd: Option<&Path>, commit: bool) -> ResultData {
    let before = if op == "hold" { "eligible" } else { "isolated" };
    let item = decisions(id, &Manage::Plan, cwd)?
        .into_iter()
        .find(|e| e.state == before && e.confirmation.as_deref() == Some(token))
        .ok_or(CHANGED)?;
    if !commit {
        let (tmp, expected) = desktop::task_location(id, false).map_err(|_| CHANGED)?;
        let checked = selection::directory(&tmp, expected)?;
        let original = checked.path().join(&item.path);
        let path = if op == "hold" {
            original.clone()
        } else {
            tmp.with_file_name(format!("held-{token}"))
        };
        return Ok(
            json!({"name":item.path,"path":path,"origin":original,"bytes":item.bytes,"run":id}),
        );
    }
    if op == "discard" {
        let (path, proof) = desktop::isolated(id, token).map_err(|_| CHANGED)?;
        let held = selection::isolated(&path, &proof)?;
        return send_to_bin(held.path());
    }
    let (apply, expected) = match op {
        "hold" => (Manage::Hold(token.into()), "isolated"),
        "restore" => (Manage::Restore(token.into()), "restored"),
        _ => return Err(CHANGED.into()),
    };
    let out = decisions(id, &apply, cwd)?;
    if let [entry] = out.as_slice() {
        if entry.state == expected {
            return Ok(json!(entry.state));
        }
        return Err(desktop::explain(entry.state).to_owned());
    }
    Err(CHANGED.into())
}

pub fn manage_held(id: Uuid, restore: bool, p: &Progress, approved: Option<&str>) -> ResultData {
    let item = disk::review::manage_held(id, restore, approved, p)?;
    if let Some(checked) = &item.recycle {
        return send_to_bin(checked.path());
    }
    if approved.is_some() {
        return Ok(Value::Null);
    }
    Ok(json!(item))
}

pub fn history(op: &str, data: &Value, p: &Progress, cwd: Option<&Path>) -> ResultData {
    if op == "history" {
        if data["activity"] == true {
            return desktop::activity(128).map_err(|_| HISTORY.into());
        }
        return Ok(json!(desktop::recent(128).map_err(|_| HISTORY)?));
    }
    if op == "vault" {
        let vault = desktop::vault_records().map_err(|_| HISTORY)?;
        let mut entries:Vec<_>=vault.entries.into_iter().filter_map(|(id,seal)|{
            let proof=seal?;
            Some(json!({"run":id,"path":proof.path,"bytes":proof.bytes,"token":proof.token(id),"kind":proof.kind}))
        }).collect();
        let (products, uncertain) = disk::review::held_items();
        entries.extend(products.into_iter().map(|item| {
            json!({
                "recovery":item.id,"path":item.origin.as_ref().unwrap_or(&item.path),
                "original_missing":item.origin.is_none(),"bytes":item.bytes,"kind":"Node 依赖"
            })
        }));
        return Ok(json!({"entries":entries,"uncertain":vault.uncertain+uncertain}));
    }
    let id = run_id(data)?;
    match op {
        "trace" => {
            let (row, resources) =
                desktop::tracking(id, data["now"] == true, p).map_err(|_| HISTORY)?;
            if p.cancelled() {
                return Err("已停止复测".into());
            }
            let details = row
                .holds
                .iter()
                .map(|s| desktop::explain(s))
                .collect::<Vec<_>>();
            let notes = resources.as_ref().map(|r| {
                r.warnings
                    .iter()
                    .map(|s| desktop::resource_warning(s))
                    .collect::<Vec<_>>()
            });
            let history = desktop::historical(id).ok();
            Ok(
                json!({"row":row,"resources":resources,"holds":details,"notes":notes,
                "processes":history.as_ref().map(|h|&h.processes),"further":history.as_ref().map(|h|h.further_processes),
                "recordedAfter":history.as_ref().and_then(|h|h.recorded_after_ms),
                "prevention":history.as_ref().and_then(|h|h.prevention.as_ref()),
                "closeout":history.as_ref().and_then(|h|h.closeout.as_ref())}),
            )
        }
        "verify" => Ok(json!(desktop::verify(id).map_err(|_| HISTORY)?)),
        "plan" => {
            let mut rows = vec![];
            for d in decisions(id, &Manage::Plan, cwd)? {
                rows.push(json!({"path":d.path,"kind":d.kind,"bytes":d.bytes,"token":d.confirmation,"state":d.state,"note":desktop::explain(d.state)}))
            }
            Ok(json!(rows))
        }
        _ => Err("不支持的操作".into()),
    }
}

#[test]
fn win32_arguments_do_not_invoke_a_command_shell() {
    assert_eq!(
        split(r#""D:\Program Files\工具.exe" "中文 空格" "" "a|b" &&"#).unwrap(),
        [r"D:\Program Files\工具.exe", "中文 空格", "", "a|b", "&&"].map(OsString::from)
    );
    for bad in [
        "",
        r#"exe "incomplete"#,
        "x.cmd hello",
        "script.ps1",
        "x\ny",
        "a\0b",
    ] {
        assert!(split(bad).is_err())
    }
}
