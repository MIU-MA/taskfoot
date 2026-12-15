use std::{path::Path, sync::Arc};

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

fn sensitive(name: &str) -> Option<&'static str> {
    if name == ".git" {
        Some("git")
    } else if name.starts_with(".env") {
        Some("environment")
    } else {
        None
    }
}

impl Group {
    pub fn protected(path: &str, reason: &'static str) -> Self {
        Self::Protected(path.into(), reason)
    }

    pub fn root(path: &Path) -> Self {
        // Even when selected directly, a subtree of outputs, .git, etc.
        // retains its protection. Never look for markers outside the root.
        path.iter().fold(Self::Other, |group, part| {
            group.directory(&part.to_string_lossy().to_lowercase(), ".")
        })
    }

    pub fn directory(&self, name: &str, relative: &str) -> Self {
        if matches!(self, Self::Protected(..)) {
            return self.clone();
        }
        let reason = match name {
            "src" if !matches!(self, Self::Dependency(_)) => Some("source"),
            "outputs" => Some("outputs"),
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
        if matches!(self, Self::Protected(..)) {
            return self.clone();
        }
        if let Some(reason) = sensitive(name) {
            return Self::protected(parent, reason);
        }
        if name.ends_with(".vhdx") {
            return Self::protected(parent, "virtual_disk");
        }
        if name.ends_with(".db")
            || name.contains(".db-")
            || name.contains(".sqlite")
            || name.ends_with("-wal")
            || name.ends_with("-shm")
            || name == "pg_version"
        {
            return Self::protected(parent, "database");
        }
        if matches!(self, Self::Dependency(_)) {
            return self.clone();
        }
        if project_marker(name)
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
