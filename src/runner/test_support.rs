use super::directory_id;
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

fn check_dir(path: &Path) {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT, 0);
}

fn fresh(id: Uuid) -> PathBuf {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = project.join("target");
    check_dir(&target);
    assert_eq!(
        target.canonicalize().unwrap().parent(),
        Some(project.canonicalize().unwrap().as_path())
    );
    let root = target.join(id.to_string());
    fs::create_dir(&root).unwrap();
    check_dir(&root);
    root
}

// The fixture owns only the UUID directory it created. Verify its identity
// again at teardown and leave a changed or inaccessible tree untouched.
#[derive(Debug, PartialEq)]
pub struct Fixture {
    path: PathBuf,
    original: super::DirectoryId,
}

impl Fixture {
    fn new(id: Uuid, name: &str) -> Self {
        let root = fresh(id);
        Self {
            path: root.join(name),
            original: directory_id(&root).unwrap(),
        }
    }
}

impl std::ops::Deref for Fixture {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}
impl AsRef<std::ffi::OsStr> for Fixture {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = self.path.parent().unwrap();
        if directory_id(root).is_ok_and(|id| id == self.original)
            && fs::remove_dir_all(root).is_ok()
        {
            return;
        }
        eprintln!("本次进程测试夹具未清理，请复核 target 下的合成目录");
    }
}

pub fn temp(id: Uuid) -> Fixture {
    let tmp = Fixture::new(id, "tmp");
    fs::create_dir(&*tmp).unwrap();
    check_dir(&tmp);
    tmp
}

// Cargo doesn't expose CARGO_BIN_EXE for examples. Keep builds isolated
// per test thread and let the thread-local guard reclaim the EXE and PDB.
pub fn probe() -> PathBuf {
    thread_local! {static EXE:Fixture={
        static BUILD:Mutex<()>=Mutex::new(());
        let _guard=BUILD.lock().unwrap();
        let exe=Fixture::new(Uuid::new_v4(),"合成 probe.exe");
        let build=exe.parent().unwrap();
        let rustc = Path::new(env!("CARGO")).with_file_name("rustc.exe");
        assert!(rustc.is_absolute() && rustc.is_file() && !rustc.with_file_name("rustup.exe").exists());
        let status = Command::new(rustc)
            .env("RUSTUP_HOME", build.join("rustup"))
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("TEMP", build)
            .env("TMP", build)
            .args(["--edition", "2024", "-C", "codegen-units=1"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/taskfoot_probe.rs"))
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap();
        assert!(status.success());
        exe
    };}
    EXE.with(|exe| exe.path.clone())
}
