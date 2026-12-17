//! Prepare one reviewable worker for this installation. The only path compiled
//! into the generated worker is the chosen local executable. Project grants
//! are separate, tied to both a path and NTFS identity, and default to off.
use super::Project;
use crate::{
    contracts::{DirectoryId, safe_display},
    failure,
    ledger::invalid,
    store::StateDir,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MANIFEST: &str = include_str!("../../integrations/orca/orca-plugin.json");
const WORKER: &str = include_str!("../../integrations/orca/worker.mjs");
const MARKER: &str = "const prepared = null";
const LIMIT: usize = 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grant {
    schema_version: u32,
    workspace: DirectoryId,
    installation: Uuid,
    registration: Uuid,
    enabled: bool,
}
fn key(path: &Path) -> io::Result<String> {
    let normal = path
        .to_str()
        .ok_or_else(invalid)?
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    Ok(format!("orca-{:x}.json", Sha256::digest(normal.as_bytes())))
}
fn grant(name: &str) -> io::Result<Option<Grant>> {
    let r = StateDir::connections(false).and_then(|area| area.read_limited::<Grant>(name, 4096));
    match r {
        Ok(g) if g.schema_version == 1 => Ok(Some(g)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        _ => Err(invalid()),
    }
}

struct Package {
    id: Uuid,
    manifest: Vec<u8>,
    worker: Vec<u8>,
}
impl Package {
    fn current() -> io::Result<Self> {
        let file = std::env::current_exe()?;
        let binary = file
            .to_str()
            .filter(|s| {
                safe_display(s)
                    && file.is_absolute()
                    && file
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("taskfoot.exe"))
            })
            .ok_or_else(invalid)?;
        let bytes = fs::metadata(&file)?.len();
        if bytes == 0 || bytes > 32 * 1024 * 1024 {
            return Err(invalid());
        }
        let mut hash = Sha256::new();
        if io::copy(&mut fs::File::open(&file)?, &mut hash)? != bytes {
            return Err(invalid());
        }
        let integrity = format!("{:x}", hash.finalize());
        let profile = json!({"binary":binary,"sha256":integrity, "bytes":bytes});
        let mut manifest: Value = serde_json::from_str(MANIFEST).map_err(|_| invalid())?;
        manifest["contributes"]
            .as_object_mut()
            .ok_or_else(invalid)?
            .remove("settings");
        manifest["capabilities"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .retain(|cap| cap["kind"] != "settings:own");
        let manifest = serde_json::to_vec_pretty(&manifest)?;
        if WORKER.matches(MARKER).count() != 1 {
            return Err(invalid());
        }
        let worker = WORKER
            .replacen(
                MARKER,
                &format!("const prepared = Object.freeze({profile})"),
                1,
            )
            .into_bytes();
        let digest = Sha256::new()
            .chain_update(&manifest)
            .chain_update(&worker)
            .finalize();
        let id = Uuid::new_v8(digest[..16].try_into().map_err(|_| invalid())?);
        Ok(Self {
            id,
            manifest,
            worker,
        })
    }
    fn verify(&self) -> io::Result<PathBuf> {
        let dir = StateDir::plugin(self.id, false)?;
        if dir.read_bytes("orca-plugin.json", LIMIT)? != self.manifest
            || dir.read_bytes("worker.mjs", LIMIT)? != self.worker
            || fs::read_dir(&dir.path)?.count() != 2
        {
            return Err(invalid());
        }
        Ok(dir.path)
    }
    fn create(&self) -> io::Result<PathBuf> {
        match StateDir::plugin(self.id, true) {
            Ok(dir) => {
                dir.publish_bytes("worker.mjs", &self.worker, false)?;
                dir.publish_bytes("orca-plugin.json", &self.manifest, false)?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        self.verify()
    }
}

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Missing,
    Prepared,
    Disabled,
    Stale,
    Unsafe,
}
pub(super) fn state(project: &Project) -> State {
    (|| -> io::Result<State> {
        let Some(entry) = grant(&key(project.path())?)? else {
            return Ok(State::Missing);
        };
        if entry.workspace != project.id() {
            return Ok(State::Stale);
        }
        if !entry.enabled {
            return Ok(State::Disabled);
        }
        let p = Package::current()?;
        if p.id != entry.installation {
            return Ok(State::Stale);
        }
        p.verify()?;
        Ok(State::Prepared)
    })()
    .unwrap_or(State::Unsafe)
}

/// Filter unrelated workspace events before opening any project directory.
/// A matching path alone (including one now occupied by a new object) is
/// insufficient. Never use a workspace-provided executable or configuration.
fn active(path: &Path) -> io::Result<Option<(Project, Grant)>> {
    let name = key(path)?;
    let Some(entry) = grant(&name)? else {
        return Ok(None);
    };
    if !entry.enabled {
        return Ok(None);
    }
    let project = Project::open(path)?;
    if project.id() != entry.workspace || key(project.path())? != name {
        return Err(invalid());
    }
    Ok(Some((project, entry)))
}

/// A Codex handler can reside in a second installation. It cannot launch the
/// bridge. For suppression it must prove the *existing* live registration.
pub(crate) fn current_registration(path: &Path) -> Option<Uuid> {
    Some(active(path).ok()??.1.registration)
}
pub(crate) fn authorized(path: &Path) -> io::Result<Option<(Project, Uuid)>> {
    let Some((project, entry)) = active(path)? else {
        return Ok(None);
    };
    let package = Package::current()?;
    if package.id != entry.installation {
        return Err(invalid());
    }
    package.verify()?;
    Ok(Some((project, entry.registration)))
}

pub(super) fn preflight() -> io::Result<()> {
    Package::current()?.create()?;
    Ok(())
}
fn set(project: &Project, enabled: bool) -> io::Result<Option<PathBuf>> {
    let name = key(project.path())?;
    let existing = grant(&name)?;
    let (entry, dir) = if enabled {
        let package = Package::current()?;
        let path = package.create()?;
        (
            Grant {
                schema_version: 1,
                workspace: project.id(),
                installation: package.id,
                registration: existing
                    .as_ref()
                    .filter(|g| {
                        g.enabled && g.workspace == project.id() && g.installation == package.id
                    })
                    .map_or_else(Uuid::new_v4, |g| g.registration),
                enabled,
            },
            Some(path),
        )
    } else {
        let Some(g) = existing.as_ref() else {
            return Ok(None);
        };
        if g.workspace != project.id() {
            return Err(invalid());
        }
        (
            Grant {
                enabled: false,
                ..*g
            },
            None,
        )
    };
    if existing.as_ref() != Some(&entry) {
        StateDir::connections(true)?.publish_bytes(
            &name,
            &serde_json::to_vec(&entry)?,
            existing.is_some(),
        )?;
        if grant(&name)?.as_ref() != Some(&entry) {
            return Err(invalid());
        }
    }
    Ok(dir)
}
pub(super) fn configure(project: &Project, enabled: bool) -> i32 {
    match set(project, enabled) {
        Ok(Some(dir)) => {
            let path = dir.display().to_string().replace('\'', "''");
            println!("已登记当前项目。若尚未安装这份接入包，请先核对权限，再在 Orca 内批准安装。");
            println!("orca plugin inspect '{path}' --json");
            println!("orca plugin install '{path}' --json");
            println!(
                "同一份程序可登记多个项目。授权后请新开本地终端 Agent，完成一轮后用 taskfoot connect status 检查。"
            );
            0
        }
        Ok(None) => {
            println!("当前项目已停用本地接入包。保留历史和插件，其他工作区不变。");
            0
        }
        Err(_) => failure(
            false,
            3,
            "orca_unavailable",
            "无法核验本机程序、工作区登记或插件文件。请使用固定的 taskfoot.exe，检查本机权限与包内容，未自动安装或授权。",
        ),
    }
}
