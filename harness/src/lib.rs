//! Checks that the workspace follows the rules in `docs/rules.md` that its crate graph can show.
//!
//! A crate's layer comes from its directory, so a crate cannot choose its own.
//! [`check`] is pure. [`load`] reads the real workspace.

mod load;
mod violation;

pub use load::{LoadError, load};
pub use violation::{RuleNumber, Violation};

/// Where a crate sits in the architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Contract,
    Kernel,
    TickPart,
    /// What zone servers and the coordinator tell each other.
    ZoneContract,
    IoPart,
    Mapping,
    FastRules,
    SlowModule,
    /// The small program that connects one slow module to the bus.
    ModuleProgram,
    ZoneProgram,
    EdgeProgram,
    Bench,
    Harness,
}

impl Layer {
    /// The layer of the crate in `dir`, relative to the workspace root, with `/` separators.
    pub fn of(dir: &str) -> Option<Self> {
        let parts: Vec<&str> = dir.split('/').collect();
        match parts.as_slice() {
            ["world-messages"] => Some(Self::Contract),
            ["core"] => Some(Self::Kernel),
            ["zones" | "navigation"] => Some(Self::TickPart),
            ["zone-messages"] => Some(Self::ZoneContract),
            ["bus" | "network" | "snapshots"] => Some(Self::IoPart),
            ["mapping"] => Some(Self::Mapping),
            ["universes", _, "rules"] => Some(Self::FastRules),
            ["universes", _, "modules", _] => Some(Self::SlowModule),
            ["universes", _, "programs", _] => Some(Self::ModuleProgram),
            ["zone-server"] => Some(Self::ZoneProgram),
            ["gateway" | "coordinator"] => Some(Self::EdgeProgram),
            ["simulator"] => Some(Self::Bench),
            ["harness"] => Some(Self::Harness),
            _ => None,
        }
    }

    /// The layers whose crates this layer may depend on, for every kind of dependency.
    fn may_depend_on(self) -> &'static [Self] {
        use Layer::{
            Bench, Contract, EdgeProgram, FastRules, IoPart, Kernel, Mapping, ModuleProgram,
            SlowModule, TickPart, ZoneContract, ZoneProgram,
        };
        match self {
            Self::Contract | Self::Kernel | Self::Harness => &[],
            Self::TickPart | Self::Mapping | Self::FastRules => &[Kernel],
            Self::ZoneContract => &[Kernel, TickPart],
            Self::IoPart => &[Kernel, Contract],
            Self::SlowModule => &[Contract],
            Self::ModuleProgram => &[Contract, IoPart, SlowModule],
            Self::ZoneProgram => &[
                Kernel,
                Contract,
                TickPart,
                ZoneContract,
                IoPart,
                Mapping,
                FastRules,
            ],
            Self::EdgeProgram => &[Kernel, Contract, TickPart, ZoneContract, IoPart],
            Self::Bench => &[
                Contract,
                Kernel,
                TickPart,
                ZoneContract,
                IoPart,
                Mapping,
                FastRules,
                SlowModule,
                ModuleProgram,
                ZoneProgram,
                EdgeProgram,
                Bench,
            ],
        }
    }

    /// The only external crates this layer may use outside tests. `None` means any.
    ///
    /// Restricted for the code that runs inside the tick.
    fn allowed_externals(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Kernel | Self::FastRules => Some(&[]),
            Self::TickPart => Some(&["rapier3d", "rerecast"]),
            Self::Contract
            | Self::ZoneContract
            | Self::IoPart
            | Self::Mapping
            | Self::SlowModule
            | Self::ModuleProgram
            | Self::ZoneProgram
            | Self::EdgeProgram
            | Self::Bench
            | Self::Harness => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Normal,
    Dev,
    Build,
}

#[derive(Clone, Debug)]
pub struct Dependency {
    /// Package name, not the name it is renamed to.
    pub package: String,
    /// Directory relative to the workspace root, for a path dependency.
    pub path: Option<String>,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    /// Directory relative to the workspace root.
    pub dir: String,
    /// Its `Cargo.toml` has `[lints] workspace = true`.
    pub inherits_lints: bool,
    pub dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub members: Vec<Member>,
}

/// Every way `workspace` breaks the rules.
pub fn check(workspace: &Workspace) -> Vec<Violation> {
    let mut violations = Vec::new();
    for member in &workspace.members {
        if !member.inherits_lints {
            violations.push(Violation::LintsNotInherited {
                krate: member.name.clone(),
            });
        }
        let Some(layer) = Layer::of(&member.dir) else {
            violations.push(Violation::UnplacedCrate {
                krate: member.name.clone(),
                dir: member.dir.clone(),
            });
            continue;
        };
        violations.extend(
            member
                .dependencies
                .iter()
                .filter_map(|dependency| check_dependency(workspace, member, layer, dependency)),
        );
    }
    violations
}

fn check_dependency(
    workspace: &Workspace,
    member: &Member,
    layer: Layer,
    dependency: &Dependency,
) -> Option<Violation> {
    let Some(path) = &dependency.path else {
        let allowed = layer.allowed_externals()?;
        let exempt = dependency.kind == Kind::Dev || allowed.contains(&dependency.package.as_str());
        return (!exempt).then(|| Violation::ForbiddenExternal {
            krate: member.name.clone(),
            layer,
            dependency: dependency.package.clone(),
            kind: dependency.kind,
        });
    };
    let Some(target) = workspace.members.iter().find(|other| other.dir == *path) else {
        return Some(Violation::PathOutsideWorkspace {
            krate: member.name.clone(),
            dependency: dependency.package.clone(),
            path: path.clone(),
        });
    };
    // A target without a layer is reported once, as `UnplacedCrate`.
    let target_layer = Layer::of(&target.dir)?;
    (!layer.may_depend_on().contains(&target_layer)).then(|| Violation::ForbiddenEdge {
        krate: member.name.clone(),
        layer,
        dependency: target.name.clone(),
        dependency_layer: target_layer,
        kind: dependency.kind,
        rule: RuleNumber::for_edge(layer, target_layer, &target.dir),
    })
}
