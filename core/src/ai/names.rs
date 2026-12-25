use std::marker::PhantomData;

use super::FactId;

pub(crate) mod sealed {
    pub trait Sealed: Copy {
        fn from_raw(raw: u16) -> Self;
        fn raw(self) -> u16;
    }
}

/// An opaque identifier that only a [`Table`] creates.
pub trait Id: sealed::Sealed {}

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),+) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u16);

        impl $crate::ai::names::sealed::Sealed for $name {
            fn from_raw(raw: u16) -> Self {
                Self(raw)
            }
            fn raw(self) -> u16 {
                self.0
            }
        }

        impl $crate::ai::Id for $name {}
    )+};
}
pub(crate) use ids;
pub(crate) use sealed::Sealed;

/// Names declared at start-up, each with its own ID.
#[derive(Clone, Debug)]
pub struct Table<I> {
    names: Vec<String>,
    id: PhantomData<I>,
}

pub type FactTable = Table<FactId>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameError {
    Duplicate(String),
    /// No ID is left for this name.
    Full(String),
}

impl<I> Default for Table<I> {
    fn default() -> Self {
        Self {
            names: Vec::new(),
            id: PhantomData,
        }
    }
}

impl<I: Id> Table<I> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn declare(&mut self, name: impl Into<String>) -> Result<I, NameError> {
        let name = name.into();
        if self.get(&name).is_some() {
            return Err(NameError::Duplicate(name));
        }
        let Ok(raw) = u16::try_from(self.names.len()) else {
            return Err(NameError::Full(name));
        };
        self.names.push(name);
        Ok(I::from_raw(raw))
    }

    pub fn get(&self, name: &str) -> Option<I> {
        let index = self.names.iter().position(|n| n == name)?;
        u16::try_from(index).ok().map(I::from_raw)
    }

    pub fn name(&self, id: I) -> Option<&str> {
        self.names.get(usize::from(id.raw())).map(String::as_str)
    }
}
