use std::fmt;

use crate::{Kind, Layer};

/// A rule of `docs/rules.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleNumber(pub u8);

impl RuleNumber {
    /// The rule that a forbidden edge breaks, when one speaks about it.
    pub(crate) fn for_edge(from: Layer, to: Layer, to_dir: &str) -> Option<Self> {
        use Layer::{FastRules, IoPart, Kernel, Mapping, ModuleProgram, SlowModule, TickPart};
        let number = match (from, to) {
            (SlowModule, SlowModule) => 15,
            (SlowModule, _) => 10,
            // It is part of the universe already, so rule 1 would not say what is wrong.
            (ModuleProgram, FastRules) => return None,
            (FastRules, FastRules | SlowModule) => 2,
            (_, FastRules | SlowModule) => 1,
            (Layer::EdgeProgram, Mapping) => 13,
            (Kernel | TickPart | FastRules, IoPart) if to_dir == "snapshots" => 20,
            (Kernel | TickPart | FastRules, IoPart) => 9,
            (Kernel | TickPart | IoPart, TickPart | IoPart) => 4,
            _ => return None,
        };
        Some(Self(number))
    }

    fn fix(self, dependency: &str) -> String {
        match self.0 {
            1 => format!(
                "anything with a real-world name stays in the universe. Give the core an ability, a tag or an event instead of `{dependency}`"
            ),
            2 => "a universe plugs in alone. Move what both universes need into the core, without its real-world name".to_owned(),
            4 => "keep each part behind a trait in the core, and let the program choose the implementation".to_owned(),
            9 => "the tick never waits for the bus. Return values from the tick and let the zone server send them".to_owned(),
            10 => "a slow module only sees events and intentions. Listen to an event, or send an intention, through `worldsim-world-messages`".to_owned(),
            13 => "only zone servers and clients load the mapping. Send the action ID and let them look it up".to_owned(),
            15 => format!("publish an event instead of calling module `{dependency}`"),
            20 => "the tick never waits for the store. Hand the values to the zone server, which saves them in the background".to_owned(),
            _ => format!("remove `{dependency}`"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    UnplacedCrate {
        krate: String,
        dir: String,
    },
    LintsNotInherited {
        krate: String,
    },
    PathOutsideWorkspace {
        krate: String,
        dependency: String,
        path: String,
    },
    ForbiddenEdge {
        krate: String,
        layer: Layer,
        dependency: String,
        dependency_layer: Layer,
        kind: Kind,
        rule: Option<RuleNumber>,
    },
    ForbiddenExternal {
        krate: String,
        layer: Layer,
        dependency: String,
        kind: Kind,
    },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnplacedCrate { krate, dir } => write!(
                f,
                "`{krate}` is in `{dir}`, which is no layer. Move it to a directory of the tree in docs/architecture.md. If it is a new part of the architecture, stop and ask."
            ),
            Self::LintsNotInherited { krate } => write!(
                f,
                "`{krate}` does not inherit the workspace lints. Add `[lints]` with `workspace = true` to its Cargo.toml."
            ),
            Self::PathOutsideWorkspace {
                krate,
                dependency,
                path,
            } => write!(
                f,
                "`{krate}` depends on `{dependency}` in `{path}`, which is not a workspace member, so nothing checks it. Make it a member in a directory of the tree."
            ),
            Self::ForbiddenEdge {
                krate,
                layer,
                dependency,
                dependency_layer,
                kind,
                rule,
            } => {
                write!(
                    f,
                    "`{krate}` ({layer:?}) has a {kind:?} dependency on `{dependency}` ({dependency_layer:?}). "
                )?;
                match rule {
                    Some(rule) => write!(f, "Rule {}: {}.", rule.0, rule.fix(dependency)),
                    None => write!(
                        f,
                        "The architecture does not allow this edge. Remove it, and move what you need to a crate both can use. If there is none, stop and ask."
                    ),
                }
            }
            Self::ForbiddenExternal {
                krate,
                layer,
                dependency,
                kind,
            } => write!(
                f,
                "`{krate}` ({layer:?}) has a {kind:?} dependency on the external crate `{dependency}`. Rules 9 and 20: this code runs inside the tick, which waits for nothing. Keep the code that needs `{dependency}` outside the tick and pass plain values in."
            ),
        }
    }
}
