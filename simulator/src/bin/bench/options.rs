use std::{collections::BTreeMap, error::Error, fmt::Display, str::FromStr, time::Duration};

/// What the command line says, as `--name value`.
pub(crate) struct Options(BTreeMap<String, String>);

impl Options {
    pub(crate) fn read(
        mut arguments: impl Iterator<Item = String>,
    ) -> Result<Self, Box<dyn Error>> {
        let mut options = BTreeMap::new();
        while let Some(name) = arguments.next() {
            let bare = name
                .strip_prefix("--")
                .ok_or_else(|| format!("{name} is not an option"))?;
            let value = arguments
                .next()
                .ok_or_else(|| format!("{name} needs a value"))?;
            options.insert(bare.to_owned(), value);
        }
        Ok(Self(options))
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub(crate) fn or<T: FromStr<Err: Display>>(
        &mut self,
        name: &str,
        default: T,
    ) -> Result<T, Box<dyn Error>> {
        self.0
            .remove(name)
            .map_or(Ok(default), |value| parse(name, &value))
    }

    /// A time in seconds, and never zero: a run without time measures nothing.
    pub(crate) fn seconds(&mut self, name: &str, default: u64) -> Result<Duration, Box<dyn Error>> {
        match self.or(name, default)? {
            0 => Err(format!("--{name} cannot be 0").into()),
            seconds => Ok(Duration::from_secs(seconds)),
        }
    }

    pub(crate) fn needed<T: FromStr<Err: Display>>(
        &mut self,
        name: &str,
    ) -> Result<T, Box<dyn Error>> {
        let value = self
            .0
            .remove(name)
            .ok_or_else(|| format!("--{name} is missing"))?;
        parse(name, &value)
    }

    /// Values between commas.
    pub(crate) fn list<T: FromStr<Err: Display>>(
        &mut self,
        name: &str,
        default: &str,
    ) -> Result<Vec<T>, Box<dyn Error>> {
        let values = self.or(name, default.to_owned())?;
        values.split(',').map(|value| parse(name, value)).collect()
    }

    /// Refuses the options that nobody asked for.
    pub(crate) fn done(self) -> Result<(), Box<dyn Error>> {
        match self.0.keys().next() {
            Some(name) => Err(format!("this command has no option --{name}").into()),
            None => Ok(()),
        }
    }
}

fn parse<T: FromStr<Err: Display>>(name: &str, value: &str) -> Result<T, Box<dyn Error>> {
    value
        .parse()
        .map_err(|error| format!("--{name} {value}: {error}").into())
}
