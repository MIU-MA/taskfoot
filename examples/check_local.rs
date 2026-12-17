//! One offline pass for this crate only. No user-supplied path is accepted.
//! Unlike a normal Cargo test, this does not accumulate debug intermediates
//! across package versions. The outer release build is intentionally retained.
#[path = "support/offline.rs"]
mod offline;
use offline::Toolchain;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk,
};
use uuid::Uuid;

struct Scratch {
    root: PathBuf,
    id: DirectoryId,
    target: DirectoryId,
    build: DirectoryId,
    tmp: DirectoryId,
}

fn unchanged(path: &Path, expected: DirectoryId) -> io::Result<()> {
    if disk::directory_id(path)? != expected {
        return Err(io::Error::other("验证目录身份已变化"));
    }
    Ok(())
}

impl Scratch {
    fn new(target: &Path) -> io::Result<Self> {
        let parent = disk::directory_id(target)?;
        let root = target.join(format!("local-check-{}", Uuid::new_v4()));
        fs::create_dir(&root)?;
        let id = disk::directory_id(&root)?;
        let build = root.join("out");
        let tmp = root.join("tmp");
        fs::create_dir(&build)?;
        fs::create_dir(&tmp)?;
        let state = Self {
            id,
            target: parent,
            root,
            build: disk::directory_id(&build)?,
            tmp: disk::directory_id(&tmp)?,
        };
        state.verify()?;
        Ok(state)
    }

    fn verify(&self) -> io::Result<()> {
        unchanged(self.root.parent().expect("child of target"), self.target)?;
        unchanged(&self.root, self.id)?;
        unchanged(&self.root.join("out"), self.build)?;
        unchanged(&self.root.join("tmp"), self.tmp)?;
        for item in fs::read_dir(&self.root)? {
            let name = item?.file_name();
            if name != "out" && name != "tmp" {
                return Err(io::Error::other("验证目录内发现意外对象"));
            }
        }
        Ok(())
    }

    fn check(&self, project: &Path, tools: &Toolchain) -> io::Result<()> {
        for action in ["fmt", "check", "clippy", "test"] {
            self.verify()?;
            let binary = match action {
                "fmt" => "cargo-fmt.exe",
                "clippy" => "cargo-clippy.exe",
                _ => "cargo.exe",
            };
            let mut cmd = Command::new(Path::new(env!("CARGO")).with_file_name(binary));
            tools.configure(&mut cmd, &self.root.join("tmp"))?;
            cmd.current_dir(project)
                .env_remove("CARGO_BUILD_BUILD_DIR")
                .env("CARGO_TARGET_DIR", self.root.join("out"))
                .env("CARGO_INCREMENTAL", "0")
                .env("CARGO_PROFILE_DEV_DEBUG", "0")
                .env("CARGO_PROFILE_TEST_DEBUG", "0")
                .env("TEMP", self.root.join("tmp"))
                .env("TMP", self.root.join("tmp"))
                .arg(action);
            if action == "fmt" {
                cmd.args(["--all", "--", "--check"]);
            } else {
                cmd.args(["--locked", "--offline", "--all-targets", "--target-dir"])
                    .arg(self.root.join("out"));
                if action == "clippy" {
                    cmd.args(["--", "-D", "warnings"]);
                }
            }
            if !cmd.status()?.success() {
                return Err(io::Error::other(format!("cargo {action} 失败")));
            }
        }
        Ok(())
    }

    fn finish(self) -> io::Result<()> {
        self.verify()?;
        let data = disk::inventory(&self.root, Budget::DEEP)?;
        if data.root_id != self.id || !data.scan.complete {
            return Err(io::Error::other("无法完整核对验证目录"));
        }
        println!(
            "本轮验证产物    {} 项 · {} B 文件内容 · 不含外层编译产物",
            data.stats.entries_seen, data.scan.logical_bytes
        );
        self.verify()?;
        // Only this newly created target/<uuid> after its three identities
        // and parent have been checked. No cleanup of an existing target.
        fs::remove_dir_all(&self.root)?;
        println!("本轮一次性目录已移除。保留原有构建目录。");
        Ok(())
    }
}

fn main() -> io::Result<()> {
    if env::args_os().len() != 1 {
        return Err(io::Error::other("仅支持从本仓库根运行，不接受参数"));
    }
    let tools = Toolchain::current(true)?;
    let project = env::current_dir()?;
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    unchanged(&project, disk::directory_id(manifest)?)?;
    let target = project.join("target");
    if !target.try_exists()? {
        fs::create_dir(&target)?;
    }
    let scratch = Scratch::new(&target)?;
    let owned = scratch.root.clone();
    scratch
        .check(&project, &tools)
        .and_then(|()| scratch.finish())
        .inspect_err(|_| {
            eprintln!("未完成本轮验证，请核对 {}", owned.display());
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_linter_and_proxy_directories_are_refused() -> io::Result<()> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let scratch = Scratch::new(&target)?;
        let mock = scratch.root.join("out");
        let bin = mock.join("bin");
        let cargo = bin.join("cargo.exe");
        fs::create_dir(&bin)?;
        fs::create_dir_all(mock.join("lib/rustlib/x86_64-pc-windows-msvc/lib"))?;
        for name in ["cargo.exe", "rustdoc.exe", "rustc.exe"] {
            fs::File::create_new(bin.join(name))?.set_len(1)?;
        }
        assert!(Toolchain::from_cargo(&cargo, false).is_ok());
        assert!(Toolchain::from_cargo(&cargo, true).is_err());
        fs::File::create_new(bin.join("rustup.exe"))?;
        assert!(Toolchain::from_cargo(&cargo, false).is_err());
        scratch.finish()
    }

    #[test]
    fn nested_tools_use_only_a_scratch_rustup_home() -> io::Result<()> {
        let tools = Toolchain::current(true)?;
        let mut cmd = Command::new(env!("CARGO"));
        let temp = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        tools.configure(&mut cmd, &temp)?;
        let child = |name: &str| {
            cmd.get_envs()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .and_then(|(_, value)| value)
                .unwrap()
        };
        assert_eq!(child("RUSTUP_HOME"), temp.join("rustup"));
        assert_eq!(child("RUSTUP_AUTO_INSTALL"), "0");
        assert_eq!(child("CARGO_NET_OFFLINE"), "true");
        let dir = Path::new(env!("CARGO")).parent().unwrap();
        assert_eq!(env::split_paths(child("PATH")).next().as_deref(), Some(dir));
        assert_eq!(child("RUSTC"), dir.join("rustc.exe"));
        Ok(())
    }

    #[test]
    fn replaced_output_is_never_removed() -> io::Result<()> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let scratch = Scratch::new(&target)?;
        let root = scratch.root.clone();
        let id = scratch.id;
        let original = root.join("out");
        let kept = root.join("original");
        fs::rename(&original, &kept)?;
        fs::create_dir(&original)?;
        let marker = original.join("marker");
        fs::File::create_new(&marker)?.set_len(41)?;
        assert!(scratch.finish().is_err());
        assert!(kept.is_dir());
        assert_eq!(marker.metadata()?.len(), 41);
        unchanged(&root, id)?;
        fs::remove_dir_all(root)
    }
}
