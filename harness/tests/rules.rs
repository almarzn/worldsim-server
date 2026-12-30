//! Each rule refuses a workspace that breaks it.

use worldsim_harness::{Dependency, Kind, Layer, Member, RuleNumber, Violation, Workspace, check};

const DIRS: &[&str] = &[
    "world-messages",
    "core",
    "zones",
    "zone-messages",
    "navigation",
    "bus",
    "network",
    "snapshots",
    "mapping",
    "universes/urban/rules",
    "universes/medieval/rules",
    "universes/urban/modules/gangs",
    "universes/urban/modules/economy",
    "universes/urban/programs/gangs",
    "universes/urban/programs/economy",
    "zone-server",
    "gateway",
    "coordinator",
    "simulator",
    "harness",
];

fn member(dir: &str, dependencies: Vec<Dependency>) -> Member {
    Member {
        name: dir.to_owned(),
        dir: dir.to_owned(),
        inherits_lints: true,
        dependencies,
    }
}

fn on(dir: &str, kind: Kind) -> Dependency {
    Dependency {
        package: dir.to_owned(),
        path: Some(dir.to_owned()),
        kind,
    }
}

fn external(package: &str, kind: Kind) -> Dependency {
    Dependency {
        package: package.to_owned(),
        path: None,
        kind,
    }
}

/// Every crate of the tree, with `dependencies` given to the crate in `from`.
fn violations(from: &str, dependencies: &[Dependency]) -> Vec<Violation> {
    let members = DIRS
        .iter()
        .map(|&dir| {
            let own = if dir == from {
                dependencies.to_vec()
            } else {
                Vec::new()
            };
            member(dir, own)
        })
        .collect();
    check(&Workspace { members })
}

#[test]
fn forbidden_edges_name_their_rule() {
    let cases = [
        ("core", "universes/urban/rules", Some(1)),
        ("gateway", "universes/urban/modules/gangs", Some(1)),
        ("universes/medieval/rules", "universes/urban/rules", Some(2)),
        ("core", "zones", Some(4)),
        ("zones", "navigation", Some(4)),
        ("zones", "bus", Some(9)),
        ("universes/urban/rules", "network", Some(9)),
        ("universes/urban/modules/gangs", "core", Some(10)),
        ("universes/urban/modules/gangs", "zones", Some(10)),
        ("gateway", "mapping", Some(13)),
        (
            "universes/urban/modules/gangs",
            "universes/urban/modules/economy",
            Some(15),
        ),
        ("core", "snapshots", Some(20)),
        ("navigation", "snapshots", Some(20)),
        ("world-messages", "core", None),
        ("simulator", "harness", None),
        ("universes/urban/programs/gangs", "core", None),
        ("universes/urban/programs/gangs", "zones", None),
        ("universes/urban/programs/gangs", "mapping", None),
        (
            "universes/urban/programs/gangs",
            "universes/urban/rules",
            None,
        ),
        ("universes/urban/programs/gangs", "zone-server", None),
        ("universes/urban/programs/gangs", "gateway", None),
        (
            "universes/urban/programs/gangs",
            "universes/urban/programs/economy",
            None,
        ),
        ("universes/urban/modules/gangs", "bus", Some(10)),
        (
            "universes/urban/modules/gangs",
            "universes/urban/programs/gangs",
            Some(10),
        ),
        ("universes/urban/modules/gangs", "zone-messages", Some(10)),
        ("universes/urban/programs/gangs", "zone-messages", None),
        ("zones", "zone-messages", None),
        ("bus", "zone-messages", None),
        ("bus", "universes/urban/programs/gangs", None),
        ("zone-server", "universes/urban/programs/gangs", None),
        ("gateway", "universes/urban/programs/gangs", None),
        ("coordinator", "universes/urban/programs/gangs", None),
        ("core", "universes/urban/programs/gangs", None),
    ];
    for (from, to, rule) in cases {
        for kind in [Kind::Normal, Kind::Dev, Kind::Build] {
            let found = violations(from, &[on(to, kind)]);
            assert!(
                matches!(
                    found.as_slice(),
                    [Violation::ForbiddenEdge { krate, dependency, kind: found_kind, rule: found_rule, .. }]
                        if krate == from
                            && dependency == to
                            && *found_kind == kind
                            && *found_rule == rule.map(RuleNumber)
                ),
                "{from} -> {to} ({kind:?}): {found:?}"
            );
        }
    }
}

#[test]
fn legal_edges_pass() {
    let cases: &[(&str, &[&str])] = &[
        ("zones", &["core"]),
        ("navigation", &["core"]),
        ("zone-messages", &["core", "zones"]),
        ("bus", &["core", "world-messages"]),
        ("mapping", &["core"]),
        ("universes/urban/rules", &["core"]),
        ("universes/urban/modules/gangs", &["world-messages"]),
        (
            "universes/urban/programs/gangs",
            &["world-messages", "bus", "universes/urban/modules/gangs"],
        ),
        (
            "zone-server",
            &[
                "core",
                "world-messages",
                "zones",
                "zone-messages",
                "bus",
                "mapping",
                "universes/urban/rules",
            ],
        ),
        ("gateway", &["core", "world-messages", "zones", "network"]),
        (
            "coordinator",
            &[
                "core",
                "world-messages",
                "zones",
                "zone-messages",
                "snapshots",
            ],
        ),
        (
            "simulator",
            &[
                "core",
                "mapping",
                "universes/urban/modules/gangs",
                "universes/urban/programs/gangs",
                "zone-server",
                "gateway",
            ],
        ),
    ];
    for &(from, to) in cases {
        let dependencies: Vec<Dependency> = to.iter().map(|dir| on(dir, Kind::Normal)).collect();
        assert_eq!(violations(from, &dependencies), [], "{from}");
    }
}

#[test]
fn tick_code_takes_only_listed_external_crates() {
    for (from, package) in [
        ("core", "tokio"),
        ("core", "rapier3d"),
        ("zones", "async-nats"),
        ("universes/urban/rules", "sqlx"),
    ] {
        for kind in [Kind::Normal, Kind::Build] {
            let found = violations(from, &[external(package, kind)]);
            assert!(
                matches!(
                    found.as_slice(),
                    [Violation::ForbiddenExternal { krate, dependency, .. }]
                        if krate == from && dependency == package
                ),
                "{from} -> {package} ({kind:?}): {found:?}"
            );
        }
    }
}

#[test]
fn listed_externals_dev_dependencies_and_other_layers_pass() {
    assert_eq!(
        violations("navigation", &[external("rerecast", Kind::Normal)]),
        []
    );
    assert_eq!(violations("core", &[external("proptest", Kind::Dev)]), []);
    assert_eq!(
        violations("bus", &[external("async-nats", Kind::Normal)]),
        []
    );
}

#[test]
fn a_crate_outside_the_tree_is_refused() {
    let found = check(&Workspace {
        members: vec![member("utils", Vec::new())],
    });
    assert!(matches!(found.as_slice(), [Violation::UnplacedCrate { dir, .. }] if dir == "utils"));
}

#[test]
fn a_path_dependency_outside_the_workspace_is_refused() {
    let found = violations("core", &[on("vendor/shortcut", Kind::Normal)]);
    assert!(matches!(
        found.as_slice(),
        [Violation::PathOutsideWorkspace { path, .. }] if path == "vendor/shortcut"
    ));
}

#[test]
fn a_crate_must_inherit_the_lints() {
    let mut core = member("core", Vec::new());
    core.inherits_lints = false;
    let found = check(&Workspace {
        members: vec![core],
    });
    assert_eq!(
        found,
        [Violation::LintsNotInherited {
            krate: "core".to_owned()
        }]
    );
}

#[test]
fn a_layer_comes_from_the_directory_alone() {
    assert_eq!(Layer::of("universes/space/rules"), Some(Layer::FastRules));
    assert_eq!(
        Layer::of("universes/urban/modules/taxi"),
        Some(Layer::SlowModule)
    );
    assert_eq!(
        Layer::of("universes/urban/programs/taxi"),
        Some(Layer::ModuleProgram)
    );
    assert_eq!(Layer::of("universes/urban"), None);
    assert_eq!(Layer::of("core/extra"), None);
}
