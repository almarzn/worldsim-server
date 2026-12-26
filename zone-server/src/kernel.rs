//! What the zone server asks of whatever moves its entities.

use worldsim_core::{EntityId, Errand, Tick, Universe};

use crate::{Input, Said, Walker};

/// The entities of a zone, one tick at a time. [`crate::Server`] tells the gateways about them, and [`crate::Link`] the
/// slow modules. The same calls give the same answers (rule 23).
pub trait Kernel {
    /// Applies `inputs` in order, then moves everyone by one tick. The new tick is `now`, or the one after the last if
    /// `now` is not later.
    ///
    /// An entity belongs to the highest connection that sent for it, until it says nothing for 10 s. An input from
    /// before the kernel loaded counts for nobody.
    fn step(&mut self, now: Tick, inputs: &[Input]);

    fn tick(&self) -> Tick;

    /// Everyone, each once.
    fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_;

    /// Whose characters live here, if any do.
    fn universe(&self) -> Option<&dyn Universe>;

    fn has_character(&self, character: EntityId) -> bool;

    /// Sends a character on an errand. False if there is no such character, or if it refuses.
    fn ask(&mut self, character: EntityId, errand: &Errand) -> bool;

    /// What the characters said since the last call, one character after another, and in the order in which each one said
    /// it. Only the last tick is kept: the next one drops what nobody took.
    fn take_words(&mut self) -> Vec<Said>;
}
