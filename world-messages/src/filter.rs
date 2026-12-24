use crate::{
    EventType, Name,
    message::{INTENT, OUTCOME},
};

/// What a reader listens to on the `world` branch.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Filter {
    message_type: Option<String>,
    about: Option<Name>,
}

impl Filter {
    /// `world.<type>.*`
    pub fn events(event_type: &EventType) -> Self {
        Self::of(event_type.name().as_str())
    }

    /// `world.intent.*`
    pub fn intentions() -> Self {
        Self::of(INTENT)
    }

    /// `world.outcome.*`
    pub fn outcomes() -> Self {
        Self::of(OUTCOME)
    }

    fn of(message_type: &str) -> Self {
        Self {
            message_type: Some(message_type.to_owned()),
            about: None,
        }
    }

    /// Only what is about `about`. On [`Filter::default`], its whole story: `world.*.<about>`.
    #[must_use]
    pub fn about(self, about: Name) -> Self {
        Self {
            about: Some(about),
            ..self
        }
    }

    /// The subject to subscribe to, with `*` for anything.
    pub fn subject(&self) -> String {
        let message_type = self.message_type.as_deref().unwrap_or("*");
        let about = self.about.as_ref().map_or("*", Name::as_str);
        format!("world.{message_type}.{about}")
    }

    pub fn matches(&self, subject: &str) -> bool {
        let parts: Vec<&str> = subject.split('.').collect();
        let &["world", message_type, about] = parts.as_slice() else {
            return false;
        };
        let accepts = |wanted: Option<&str>, found| wanted.is_none_or(|wanted| wanted == found);
        accepts(self.message_type.as_deref(), message_type)
            && accepts(self.about.as_ref().map(Name::as_str), about)
    }

    /// Some subject matches both.
    pub fn overlaps(&self, other: &Self) -> bool {
        fn meet<T: PartialEq>(a: Option<&T>, b: Option<&T>) -> bool {
            a.zip(b).is_none_or(|(a, b)| a == b)
        }
        meet(self.message_type.as_ref(), other.message_type.as_ref())
            && meet(self.about.as_ref(), other.about.as_ref())
    }
}
