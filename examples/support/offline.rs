//! Only for developer examples and integration tests. Do not look up an
//! unqualified compiler or Cargo subcommand through the rustup proxies.
use std::{
    env,
    ffi::OsStr,
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub struct Toolchain {
    bin: PathBuf,
    root: PathBuf,
}

impl Toolchain {
    pub fn current(with_lints: bool) -> io::Result<Self> {
        let cargo = Path::new(env!("CARGO"));
        if env::var_os("CARGO").as_deref() != Some(cargo.as_os_str())
            || env::var_os("CARGO_MANIFEST_DIR").as_deref()
                != Some(OsStr::new(env!("CARGO_MANIFEST_DIR")))
        {
            return Err(io::Error::other(
                "请通过仓库的 build-local.ps1 或已准备好的 Cargo 运行开发样例。禁止直接启动。",
            ));
        }
        Self::from_cargo(cargo, with_lints)
    }

    pub fn from_cargo(cargo: &Path, with_lints: bool) -> io::Result<Self> {
        let invalid = || io::Error::other("未找到完整的本地 Windows MSVC 工具链，不自动安装或更新");
        let bin = cargo.parent().ok_or_else(invalid)?;
        let root = bin.parent().ok_or_else(invalid)?;
        if !root.is_absolute()
            || cargo.file_name() != Some(OsStr::new("cargo.exe"))
            || bin.file_name() != Some(OsStr::new("bin"))
            || !root.join("lib/rustlib/x86_64-pc-windows-msvc/lib").is_dir()
            || bin.join("rustup.exe").try_exists()?
        {
            return Err(invalid());
        }
        for name in ["cargo.exe", "rustc.exe", "rustdoc.exe"].into_iter().chain(
            [
                "cargo-fmt.exe",
                "rustfmt.exe",
                "cargo-clippy.exe",
                "clippy-driver.exe",
            ]
            .into_iter()
            .filter(|_| with_lints),
        ) {
            let info = fs::symlink_metadata(bin.join(name)).map_err(|_| invalid())?;
            if !info.is_file()
                || info.len() == 0
                || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return Err(invalid());
            }
        }
        Ok(Self {
            bin: bin.into(),
            root: root.into(),
        })
    }

    pub fn configure(&self, cmd: &mut Command, scratch: &Path) -> io::Result<()> {
        let inherited = env::var_os("PATH").unwrap_or_default();
        let proxies = env::var_os("CARGO_HOME").map(|home| PathBuf::from(home).join("bin"));
        let path = env::join_paths(std::iter::once(self.bin.clone()).chain(
            env::split_paths(&inherited).filter(|dir| {
                dir.is_absolute()
                    && dir != &self.bin
                    && !dir.ends_with(".cargo/bin")
                    && Some(dir) != proxies.as_ref()
            }),
        ))
        .map_err(io::Error::other)?;
        cmd.env("PATH", path)
            .env("CARGO", self.bin.join("cargo.exe"))
            .env("RUSTC", self.bin.join("rustc.exe"))
            .env("RUSTDOC", self.bin.join("rustdoc.exe"))
            .env("RUSTFMT", self.bin.join("rustfmt.exe"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("RUSTUP_TOOLCHAIN", &self.root)
            .env("RUSTUP_HOME", scratch.join("rustup"))
            .env("RUSTUP_DIST_SERVER", "file:///taskfoot-no-distribution")
            .env("RUSTUP_UPDATE_ROOT", "file:///taskfoot-no-update")
            .env("RUSTC_WRAPPER", "")
            .env("RUSTC_WORKSPACE_WRAPPER", "");
        Ok(())
    }
}
