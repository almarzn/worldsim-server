//! What a program keeps of a value for later or for another server, as plain fields. The tick makes and reads these; the
//! bytes they become are the business of whoever sends or stores them (rules 9 and 20).

use std::collections::BTreeMap;

use crate::ai::{
    Place, Position, Saved, SavedCondition, SavedErrand, SavedState, Score, Status, Trace,
};
use crate::{
    Description, EntityId, Errand, ErrandId, ErrandKind, KindId, LookId, Sight, StanceId, Tick,
    Vec3,
};

/// Fields by number. A later version can add one, never change what one means: two versions of a program run side by side
/// during an update. The added field is an `Option`, since what an earlier version wrote does not have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record(pub BTreeMap<u32, Value>);

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(u64),
    Real(f32),
    Text(String),
    List(Vec<Self>),
    Record(Record),
}

impl Record {
    #[must_use]
    pub fn with(mut self, field: u32, value: &impl Keep) -> Self {
        if let Some(value) = value.keep() {
            self.0.insert(field, value);
        }
        self
    }

    /// `None` if the field makes no sense as a `T`.
    pub fn get<T: Keep>(&self, field: u32) -> Option<T> {
        T::found(self.0.get(&field))
    }
}

/// A value that a [`Record`] can hold. [`kept!`](crate::kept) writes it for a struct.
pub trait Keep: Sized {
    /// `None` to leave the field out.
    fn keep(&self) -> Option<Value>;

    /// The value that [`keep`](Self::keep) gave. `None` for one that makes no sense.
    fn found(value: Option<&Value>) -> Option<Self>;
}

/// Writes [`Keep`] for a struct, with the number of each field. It must name them all.
#[macro_export]
macro_rules! kept {
    ($type:ident { $($number:literal: $field:ident),+ $(,)? }) => {
        impl $crate::Keep for $type {
            fn keep(&self) -> Option<$crate::Value> {
                let Self { $($field),+ } = self;
                let record = $crate::Record::default()$(.with($number, $field))+;
                Some($crate::Value::Record(record))
            }

            fn found(value: Option<&$crate::Value>) -> Option<Self> {
                let record: $crate::Record = $crate::Keep::found(value)?;
                Some(Self { $($field: record.get($number)?),+ })
            }
        }
    };
}

impl Keep for Record {
    fn keep(&self) -> Option<Value> {
        Some(Value::Record(self.clone()))
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        if let Value::Record(record) = value? {
            Some(record.clone())
        } else {
            None
        }
    }
}

impl Keep for u64 {
    fn keep(&self) -> Option<Value> {
        Some(Value::Number(*self))
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        if let Value::Number(number) = value? {
            Some(*number)
        } else {
            None
        }
    }
}

macro_rules! numbers {
    ($($type:ty),+) => {
        $(impl Keep for $type {
            fn keep(&self) -> Option<Value> {
                u64::try_from(*self).ok()?.keep()
            }

            fn found(value: Option<&Value>) -> Option<Self> {
                u64::found(value)?.try_into().ok()
            }
        })+
    };
}

numbers!(u16, usize);

/// Writes [`Keep`] for a wrapper, as what it wraps.
#[macro_export]
macro_rules! kept_as_inside {
    ($($type:ident),+ $(,)?) => {
        $(impl $crate::Keep for $type {
            fn keep(&self) -> Option<$crate::Value> {
                self.0.keep()
            }

            fn found(value: Option<&$crate::Value>) -> Option<Self> {
                $crate::Keep::found(value).map(Self)
            }
        })+
    };
}

kept_as_inside!(Tick, EntityId, KindId, StanceId, LookId, ErrandKind);

impl Keep for bool {
    fn keep(&self) -> Option<Value> {
        u64::from(*self).keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        match u64::found(value)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Keep for f32 {
    fn keep(&self) -> Option<Value> {
        Some(Value::Real(*self))
    }

    /// Only a finite one makes sense.
    fn found(value: Option<&Value>) -> Option<Self> {
        if let Value::Real(real) = value? {
            Some(*real).filter(|real| real.is_finite())
        } else {
            None
        }
    }
}

impl Keep for Score {
    fn keep(&self) -> Option<Value> {
        Score::get(*self).keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        f32::found(value).map(Self::new)
    }
}

impl Keep for String {
    fn keep(&self) -> Option<Value> {
        Some(Value::Text(self.clone()))
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        if let Value::Text(text) = value? {
            Some(text.clone())
        } else {
            None
        }
    }
}

impl<T: Keep> Keep for Option<T> {
    fn keep(&self) -> Option<Value> {
        self.as_ref()?.keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        match value {
            Some(value) => T::found(Some(value)).map(Some),
            None => Some(None),
        }
    }
}

impl<T: Keep> Keep for Vec<T> {
    fn keep(&self) -> Option<Value> {
        Some(Value::List(self.iter().filter_map(T::keep).collect()))
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        if let Value::List(list) = value? {
            list.iter().map(|one| T::found(Some(one))).collect()
        } else {
            None
        }
    }
}

impl<K: Keep + Ord, V: Keep> Keep for BTreeMap<K, V> {
    fn keep(&self) -> Option<Value> {
        let pair = |(key, value): (&K, &V)| {
            let record = Record::default().with(1, key).with(2, value);
            Value::Record(record)
        };
        Some(Value::List(self.iter().map(pair).collect()))
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        let pairs: Vec<(K, V)> = Keep::found(value)?;
        Some(pairs.into_iter().collect())
    }
}

impl<A: Keep, B: Keep> Keep for (A, B) {
    fn keep(&self) -> Option<Value> {
        Record::default().with(1, &self.0).with(2, &self.1).keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        let record = Record::found(value)?;
        Some((record.get(1)?, record.get(2)?))
    }
}

impl<K: Keep, V: Keep> Keep for Trace<K, V> {
    fn keep(&self) -> Option<Value> {
        let record = Record::default()
            .with(1, &self.subject)
            .with(2, &self.known);
        record.with(3, &self.at).with(4, &self.certainty).keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        let record = Record::found(value)?;
        Some(Self {
            subject: record.get(1)?,
            known: record.get(2)?,
            at: record.get(3)?,
            certainty: record.get(4)?,
        })
    }
}

impl Keep for ErrandId {
    fn keep(&self) -> Option<Value> {
        let half = |shift| u64::try_from(self.0 >> shift & u128::from(u64::MAX)).ok();
        (half(64)?, half(0)?).keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        let (high, low): (u64, u64) = Keep::found(value)?;
        Some(Self(u128::from(high) << 64 | u128::from(low)))
    }
}

impl Keep for Status {
    fn keep(&self) -> Option<Value> {
        let number: u64 = match self {
            Self::Running => 0,
            Self::Done => 1,
            Self::Failed => 2,
        };
        number.keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        match u64::found(value)? {
            0 => Some(Self::Running),
            1 => Some(Self::Done),
            2 => Some(Self::Failed),
            _ => None,
        }
    }
}

impl Keep for Place {
    fn keep(&self) -> Option<Value> {
        let record = Record::default();
        match self {
            Self::States(states) => record.with(1, states),
            Self::Position(position) => record.with(2, position),
        }
        .keep()
    }

    fn found(value: Option<&Value>) -> Option<Self> {
        let record = Record::found(value)?;
        // Without either, it is a script that has not started.
        match record.get(1)? {
            Some(states) => Some(Self::States(states)),
            None => Some(Self::Position(record.get(2)?)),
        }
    }
}

kept!(Vec3 { 1: x, 2: y, 3: z });
kept!(Description { 1: kind, 2: look });
kept!(Sight {
    1: kind,
    2: stance,
    3: look,
    4: place,
    5: heading,
    6: at
});
kept!(Errand {
    1: id,
    2: kind,
    3: sight,
    4: radius,
    5: until
});
kept!(Saved {
    1: place,
    2: since,
    3: finished,
    4: errands,
    5: conditions,
    6: aside
});
kept!(SavedCondition {
    1: state,
    2: target,
    3: nth,
    4: spent,
    5: held
});
kept!(SavedErrand {
    1: why,
    2: owner,
    3: entered,
    4: stage,
    5: been
});
kept!(SavedState { 1: name, 2: tasks });
kept!(Position { 1: index, 2: task });
