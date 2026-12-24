use std::{fs, io, path::Path};

use cargo_metadata::{DependencyKind, MetadataCommand, camino::Utf8Path};

use crate::{Dependency, Kind, Member, Workspace};

#[derive(Debug)]
pub enum LoadError {
    Metadata(cargo_metadata::Error),
    Read(io::Error),
    Manifest(toml::de::Error),
}

/// Reads the workspace whose root is `root`.
pub fn load(root: &Path) -> Result<Workspace, LoadError> {
    let metadata = MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .no_deps()
        .exec()
        .map_err(LoadError::Metadata)?;
    let relative = |path: &Utf8Path| {
        path.strip_prefix(&metadata.workspace_root)
            .unwrap_or(path)
            .to_string()
    };
    let members = metadata
        .packages
        .iter()
        .map(|package| {
            let manifest = fs::read_to_string(&package.manifest_path)
                .map_err(LoadError::Read)?
                .parse::<toml::Table>()
                .map_err(LoadError::Manifest)?;
            let inherits_lints = manifest
                .get("lints")
                .and_then(|lints| lints.get("workspace"))
                .and_then(toml::Value::as_bool)
                == Some(true);
            let dependencies = package
                .dependencies
                .iter()
                .map(|dependency| Dependency {
                    package: dependency.name.clone(),
                    path: dependency.path.as_deref().map(relative),
                    kind: kind_of(dependency.kind),
                })
                .collect();
            Ok(Member {
                name: package.name.to_string(),
                dir: package.manifest_path.parent().map_or_default(relative),
                inherits_lints,
                dependencies,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Workspace { members })
}

fn kind_of(kind: DependencyKind) -> Kind {
    if kind == DependencyKind::Development {
        Kind::Dev
    } else if kind == DependencyKind::Build {
        Kind::Build
    } else {
        // A kind that cargo adds later gets the strictest treatment.
        Kind::Normal
    }
}
