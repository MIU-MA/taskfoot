use std::{
    path::{Component, Path, Prefix},
    sync::Arc,
};

#[derive(Clone, Hash, PartialEq, Eq, Default)]
pub(super) enum Group {
    #[default]
    Other,
    Protected(Arc<str>, &'static str),
    Dependency(Arc<str>),
    Archive(Arc<str>),
}

pub(super) fn join(parent: &str, name: &str) -> String {
    if parent == "." {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

pub(super) fn project_marker(name: &str) -> bool {
    matches!(
        name,
        ".git" | "src" | "package.json" | "cargo.toml" | "pyproject.toml" | "go.mod" | "pom.xml"
    )
}

// Numbered logs can be database write-ahead logs, even when the user
// selects a folder below the database's CURRENT / MANIFEST files.
pub(super) fn wal_log(name: &str) -> bool {
    name.strip_suffix(".log").is_some_and(|stem| {
        (stem.len() >= 6 && stem.bytes().all(|b| b.is_ascii_digit()))
            || stem.ends_with(".db")
            || stem.ends_with(".wal")
    })
}
pub(super) fn manifest(name: &str) -> bool {
    name.strip_prefix("manifest-")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn sensitive(name: &str) -> Option<&'static str> {
    if name == ".git" {
        Some("git")
    } else if name.starts_with(".env") {
        Some("environment")
    } else if matches!(
        name,
        ".ssh"
            | ".gnupg"
            | ".aws"
            | ".azure"
            | ".kube"
            | ".netrc"
            | "_netrc"
            | ".npmrc"
            | ".yarnrc"
            | ".yarnrc.yml"
            | "nuget.config"
            | ".docker"
            | ".pypirc"
            | ".git-credentials"
            | ".dockerconfigjson"
            | "credentials"
            | "credentials.json"
            | "credentials.toml"
            | "secrets"
            | "secrets.json"
            | "secrets.yaml"
            | "secrets.yml"
            | "auth.json"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ecdsa_sk"
            | "id_ed25519"
            | "id_ed25519_sk"
            | "known_hosts"
            | "authorized_keys"
    ) || matches!(
        name.rsplit_once('.').map(|(_, ext)| ext),
        Some(
            "pem"
                | "key"
                | "ppk"
                | "pfx"
                | "p12"
                | "jks"
                | "keystore"
                | "kdbx"
                | "gpg"
                | "asc"
                | "crt"
                | "cer"
                | "der"
        )
    ) {
        Some("credentials")
    } else if matches!(name, "backup" | "backups")
        || name.ends_with(".bak")
        || name.ends_with(".backup")
        || name.ends_with(".sql")
        || name.ends_with(".sql.gz")
        || ([".zip", ".tar", ".tgz", ".tar.gz", ".7z", ".rar"]
            .iter()
            .any(|ext| name.ends_with(ext))
            && (name.contains("backup") || name.contains("备份") || name.contains(".sql.")))
    {
        Some("backup")
    } else {
        None
    }
}

impl Group {
    pub fn protected(path: &str, reason: &'static str) -> Self {
        Self::Protected(path.into(), reason)
    }

    pub fn root(path: &Path) -> Self {
        // A drive-level src can be the workspace holding the selected project.
        // Never skip the selected directory itself, a project's own src, or
        // any segment of the relative paths used to validate cache receipts.
        let mut parts = path.components();
        let path = if let Some(Component::Prefix(p)) = parts.next()
            && matches!(p.kind(), Prefix::Disk(_))
            && parts.next() == Some(Component::RootDir)
            && let Some(Component::Normal(name)) = parts.next()
            && name.eq_ignore_ascii_case("src")
            && !parts.as_path().as_os_str().is_empty()
        {
            parts.as_path()
        } else {
            path
        };
        // Even when selected directly, a subtree of outputs, .git, etc.
        // retains its protection. Never look for markers outside the root.
        path.iter().fold(Self::Other, |group, part| {
            group.directory(&part.to_string_lossy().to_lowercase(), ".")
        })
    }

    // Source and deliverables remain protected, but must not swallow a
    // stronger nested reason which can block isolation across the whole run.
    fn final_protection(&self) -> bool {
        matches!(self, Self::Protected(_, why) if !matches!(*why, "source" | "outputs"))
    }

    pub fn directory(&self, name: &str, relative: &str) -> Self {
        if self.final_protection() {
            return self.clone();
        }
        let reason = match name {
            "src" if matches!(self, Self::Other) => Some("source"),
            "outputs" if !matches!(self, Self::Protected(..)) => Some("outputs"),
            "leveldb" | "rocksdb" | "indexeddb" | "pg_wal" => Some("database"),
            _ if name.ends_with(".leveldb") || name.ends_with(".rocksdb") => Some("database"),
            "docker" | "dockerdata" | "docker-data" | "docker-desktop" | "dockerdesktop"
            | "volumes" => Some("docker_data"),
            "node_modules" if matches!(self, Self::Other) => {
                return Self::Dependency(relative.into());
            }
            _ => sensitive(name),
        };
        reason.map_or_else(|| self.clone(), |r| Self::protected(relative, r))
    }

    pub fn file(&self, parent: &str, original: &str, name: &str, bytes: u64) -> Self {
        if self.final_protection() {
            return self.clone();
        }
        if let Some(reason) = sensitive(name) {
            return Self::protected(parent, reason);
        }
        if matches!(
            name.rsplit_once('.').map(|(_, ext)| ext),
            Some("vhdx" | "vhd" | "vmdk" | "vdi" | "avhdx" | "qcow2")
        ) {
            return Self::protected(parent, "virtual_disk");
        }
        if wal_log(name)
            || manifest(name)
            || name.ends_with(".db")
            || matches!(
                name.rsplit_once('.').map(|(_, ext)| ext),
                Some(
                    "ldb"
                        | "sst"
                        | "wal"
                        | "db3"
                        | "mdb"
                        | "accdb"
                        | "mdf"
                        | "ndf"
                        | "ldf"
                        | "duckdb"
                        | "dbf"
                        | "ibd"
                )
            )
            || name.contains(".db-")
            || name.contains(".sqlite")
            || name.ends_with("-wal")
            || name.ends_with("-shm")
            || name == "pg_version"
        {
            return Self::protected(parent, "database");
        }
        if matches!(self, Self::Dependency(_) | Self::Protected(..)) {
            return self.clone();
        }
        if project_marker(name)
            || matches!(
                name,
                "cargo.lock"
                    | "yarn.lock"
                    | "package-lock.json"
                    | "npm-shrinkwrap.json"
                    | "pnpm-lock.yaml"
                    | "bun.lock"
                    | "bun.lockb"
                    | "poetry.lock"
                    | "uv.lock"
                    | "go.sum"
                    | "requirements.txt"
            )
            || matches!(
                name.rsplit_once('.').map(|(_, ext)| ext),
                Some(
                    "rs" | "c"
                        | "cpp"
                        | "h"
                        | "hpp"
                        | "go"
                        | "py"
                        | "js"
                        | "mjs"
                        | "cjs"
                        | "mts"
                        | "cts"
                        | "ts"
                        | "tsx"
                        | "jsx"
                        | "java"
                        | "cs"
                        | "rb"
                        | "php"
                        | "ps1"
                        | "psm1"
                        | "psd1"
                        | "bat"
                        | "cmd"
                        | "sh"
                        | "vue"
                        | "svelte"
                        | "kt"
                        | "swift"
                        | "fs"
                        | "ipynb"
                )
            )
        {
            return Self::protected(parent, "source");
        }
        if bytes >= 64 * 1024 * 1024
            && [".zip", ".tar", ".tar.gz", ".tgz"]
                .iter()
                .any(|ext| name.ends_with(ext))
        {
            return Self::Archive(join(parent, original).into());
        }
        Self::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_level_src_workspace_can_contain_projects() {
        // Pure path classification. No drive root or user directory is opened.
        let project = Group::root(Path::new(r"C:\SrC\project"));
        assert!(matches!(project, Group::Other));
        assert!(matches!(
            project.directory("node_modules", "node_modules"),
            Group::Dependency(_)
        ));
        assert!(matches!(
            project.file(".", "build.zip", "build.zip", 64 << 20),
            Group::Archive(_)
        ));
        assert!(matches!(
            project.file(".", "main.rs", "main.rs", 3),
            Group::Protected(_, "source")
        ));
        assert!(matches!(
            Group::root(Path::new(r"D:\src\app\node_modules")),
            Group::Dependency(_)
        ));
    }

    #[test]
    fn only_a_non_leaf_drive_level_src_can_be_a_workspace() {
        for name in [
            r"D:\src",
            r"D:\src\app\src\pkg",
            r"D:\app\src\node_modules",
            "src/project/",
        ] {
            assert!(
                matches!(Group::root(Path::new(name)), Group::Protected(_, "source")),
                "{name}"
            );
        }
        for (parent, reason) in [
            (".git", "git"),
            (".ssh", "credentials"),
            ("credentials", "credentials"),
            ("Docker", "docker_data"),
            ("backup", "backup"),
            ("outputs", "outputs"),
        ] {
            for path in [
                format!(r"D:\{parent}\src\pkg\node_modules"),
                format!(r"D:\src\{parent}\pkg\node_modules"),
            ] {
                assert!(
                    matches!(Group::root(Path::new(&path)), Group::Protected(_, why) if why == reason),
                    "{path}"
                );
            }
        }
    }
}
