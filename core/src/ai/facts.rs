use super::names::ids;

ids!(
    /// A fact a universe declared. Opaque.
    FactId
);

/// What one character knows right now, as numbers. A tag is a fact worth 0 or 1.
pub trait Facts {
    fn number(&self, fact: FactId) -> f32;
}
