use std::{
    collections::BTreeMap,
    error::Error,
    fmt, fs,
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};

use toml::{Table, Value};

use crate::{Action, ActionId, ActionSheet, Interaction, Offset, Phase};

/// Everything that is wrong with one file. It prints one mistake per line.
#[derive(Debug)]
pub struct LoadError {
    file: PathBuf,
    mistakes: Vec<String>,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, mistake) in self.mistakes.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "{}: {mistake}", self.file.display())?;
        }
        Ok(())
    }
}

impl Error for LoadError {}

impl ActionSheet {
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        let text = fs::read_to_string(path).map_err(|error| LoadError {
            file: path.to_owned(),
            mistakes: vec![format!("cannot read the file: {error}")],
        })?;
        Self::parse(path, &text)
    }

    /// Reads a sheet from `text`. `file` only names it in errors.
    pub fn parse(file: &Path, text: &str) -> Result<Self, LoadError> {
        let failed = |mistakes| LoadError {
            file: file.to_owned(),
            mistakes,
        };
        let root = text
            .parse::<Table>()
            .map_err(|error| failed(vec![format!("not valid TOML: {error}")]))?;
        let mut reader = Reader::default();
        match reader.sheet(root) {
            Some(sheet) if reader.mistakes.is_empty() => Ok(sheet),
            _ => Err(failed(reader.mistakes)),
        }
    }
}

/// Walks a sheet and keeps going after a mistake, so that one load reports them all.
/// What it builds is only valid if `mistakes` stays empty.
#[derive(Default)]
struct Reader {
    mistakes: Vec<String>,
}

impl Reader {
    fn report(&mut self, entry: &str, mistake: impl fmt::Display) {
        self.mistakes.push(format!("{entry}: {mistake}"));
    }

    fn sheet(&mut self, mut root: Table) -> Option<ActionSheet> {
        let version = self
            .required(
                "top level",
                &mut root,
                "version",
                "add `version = 1` above the first table",
            )
            .and_then(|value| self.version(&value));
        let actions = self.section(&mut root, "action");
        let interactions = self.section(&mut root, "interaction");
        self.unknown("top level", &root, "`version`, `action` and `interaction`");

        let ids: BTreeMap<String, ActionId> = actions
            .keys()
            .enumerate()
            .map(|(index, name)| (name.clone(), ActionId(index)))
            .collect();
        let actions = actions
            .into_iter()
            .filter_map(|(name, value)| self.action(&format!("action.{name}"), value))
            .collect();
        let interactions = interactions
            .into_iter()
            .filter_map(|(name, value)| {
                let interaction = self.interaction(&format!("interaction.{name}"), value, &ids)?;
                Some((name, interaction))
            })
            .collect();
        Some(ActionSheet {
            version: version?,
            ids,
            actions,
            interactions,
        })
    }

    fn version(&mut self, value: &Value) -> Option<NonZeroU32> {
        let version = value
            .as_integer()
            .and_then(|number| u32::try_from(number).ok())
            .and_then(NonZeroU32::new);
        if version.is_none() {
            self.report(
                "top level",
                format_args!("`version` is {value}: write a whole number, 1 or more"),
            );
        }
        version
    }

    /// The entries of a top-level table, sorted by name.
    fn section(&mut self, root: &mut Table, key: &str) -> BTreeMap<String, Value> {
        root.remove(key)
            .and_then(|value| self.table(key, value))
            .map_or_default(|table| table.into_iter().collect())
    }

    fn table(&mut self, entry: &str, value: Value) -> Option<Table> {
        if let Value::Table(table) = value {
            Some(table)
        } else {
            self.report(
                entry,
                format_args!("is not a table: write it as `[{entry}…]`"),
            );
            None
        }
    }

    fn required(&mut self, entry: &str, fields: &mut Table, key: &str, fix: &str) -> Option<Value> {
        let value = fields.remove(key);
        if value.is_none() {
            self.report(entry, format_args!("`{key}` is missing: {fix}"));
        }
        value
    }

    /// Reports what is left once every known field has been taken out.
    fn unknown(&mut self, entry: &str, rest: &Table, known: &str) {
        for key in rest.keys() {
            self.report(
                entry,
                format_args!("unknown field `{key}`: remove it, the fields here are {known}"),
            );
        }
    }

    fn number(&mut self, entry: &str, key: &str, value: &Value) -> Option<f64> {
        let number = match value {
            Value::Float(number) => Some(*number),
            Value::Integer(number) => i32::try_from(*number).ok().map(f64::from),
            Value::String(_)
            | Value::Boolean(_)
            | Value::Datetime(_)
            | Value::Array(_)
            | Value::Table(_) => None,
        };
        if number.is_none() {
            self.report(entry, format_args!("`{key}` is {value}: write a number"));
        }
        number
    }

    /// A length of time that must pass: finite and more than zero.
    fn length(&mut self, entry: &str, key: &str, value: &Value) -> Option<Duration> {
        let seconds = self.number(entry, key, value)?;
        let length = Duration::try_from_secs_f64(seconds)
            .ok()
            .filter(|length| !length.is_zero());
        if length.is_none() {
            self.report(
                entry,
                format_args!("`{key}` is {value}: write a number of seconds above zero"),
            );
        }
        length
    }

    fn action(&mut self, entry: &str, value: Value) -> Option<Action> {
        let mut fields = self.table(entry, value)?;
        let duration = self
            .required(entry, &mut fields, "duration", "add `duration = <seconds>`")
            .and_then(|value| self.length(entry, "duration", &value));
        let ends_at = self
            .required(
                entry,
                &mut fields,
                "ends_at",
                "add `ends_at = [x, y]` in meters, `[0.0, 0.0]` if it ends where it starts",
            )
            .and_then(|value| self.offset(entry, &value));
        let moments = fields
            .remove("moments")
            .map_or_default(|value| self.moments(entry, value, duration));
        self.unknown(entry, &fields, "`duration`, `ends_at` and `moments`");
        Some(Action {
            duration: duration?,
            ends_at: ends_at?,
            moments,
        })
    }

    fn offset(&mut self, entry: &str, value: &Value) -> Option<Offset> {
        if let Some([x, y]) = value.as_array().map(Vec::as_slice) {
            let x = self.number(entry, "ends_at", x);
            let y = self.number(entry, "ends_at", y);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a value too large becomes infinite, which is refused below"
            )]
            let offset = Offset {
                x: x? as f32,
                y: y? as f32,
            };
            if offset.x.is_finite() && offset.y.is_finite() {
                return Some(offset);
            }
        }
        self.report(
            entry,
            format_args!("`ends_at` is {value}: write two finite numbers of meters, `[x, y]`"),
        );
        None
    }

    fn moments(
        &mut self,
        entry: &str,
        value: Value,
        duration: Option<Duration>,
    ) -> BTreeMap<String, Duration> {
        let Value::Table(table) = value else {
            self.report(
                entry,
                "`moments` is not a table: write `{ name = seconds }`",
            );
            return BTreeMap::new();
        };
        table
            .into_iter()
            .filter_map(|(name, value)| {
                let key = format!("moments.{name}");
                let seconds = self.number(entry, &key, &value)?;
                // An invalid duration is already reported, and bounds nothing.
                let end = duration.unwrap_or(Duration::MAX);
                let time = Duration::try_from_secs_f64(seconds)
                    .ok()
                    .filter(|time| *time <= end);
                if time.is_none() {
                    let end = duration
                        .map_or_else(|| "its end".to_owned(), |end| end.as_secs_f64().to_string());
                    self.report(
                        entry,
                        format_args!(
                            "`{key}` is {value}, outside the action: write a time from 0 to {end}"
                        ),
                    );
                }
                Some((name, time?))
            })
            .collect()
    }

    fn interaction(
        &mut self,
        entry: &str,
        value: Value,
        ids: &BTreeMap<String, ActionId>,
    ) -> Option<Interaction> {
        let mut fields = self.table(entry, value)?;
        let phases = fields.remove("phase");
        self.unknown(entry, &fields, "`phase`");
        let phases = match phases {
            Some(Value::Array(phases)) if !phases.is_empty() => phases,
            _ => {
                self.report(
                    entry,
                    format_args!("has no phase: add at least one `[[{entry}.phase]]`"),
                );
                return None;
            }
        };
        let phases = phases
            .into_iter()
            .zip(1..)
            .filter_map(|(value, number)| {
                self.phase(&format!("{entry}.phase {number}"), value, ids)
            })
            .collect();
        Some(Interaction { phases })
    }

    fn phase(
        &mut self,
        entry: &str,
        value: Value,
        ids: &BTreeMap<String, ActionId>,
    ) -> Option<Phase> {
        let mut fields = self.table(entry, value)?;
        match (fields.remove("movement"), fields.remove("action")) {
            (Some(to), None) => {
                let to = self.name(entry, "movement", to);
                let give_up_after = self
                    .required(
                        entry,
                        &mut fields,
                        "give_up_after",
                        "add `give_up_after = <seconds>`",
                    )
                    .and_then(|value| self.length(entry, "give_up_after", &value));
                self.unknown(entry, &fields, "`movement` and `give_up_after`");
                Some(Phase::Movement {
                    to: to?,
                    give_up_after: give_up_after?,
                })
            }
            (None, Some(action)) => {
                let action = self.name(entry, "action", action);
                self.unknown(entry, &fields, "`action`");
                let action = action?;
                let id = ids.get(&action).copied();
                if id.is_none() {
                    self.report(
                        entry,
                        format_args!(
                            "unknown action `{action}`: add `[action.{action}]` or name one that exists"
                        ),
                    );
                }
                id.map(Phase::Action)
            }
            (Some(_), Some(_)) => {
                self.report(
                    entry,
                    "has both `movement` and `action`: split it into two phases",
                );
                None
            }
            (None, None) => {
                self.report(
                    entry,
                    "has neither `movement` nor `action`: give it one of them",
                );
                None
            }
        }
    }

    fn name(&mut self, entry: &str, key: &str, value: Value) -> Option<String> {
        if let Value::String(name) = value {
            Some(name)
        } else {
            self.report(
                entry,
                format_args!("`{key}` is {value}: write a name between quotes"),
            );
            None
        }
    }
}
