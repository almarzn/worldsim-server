//! What the zone server asks of whatever moves its entities.

use worldsim_core::{EntityId, EntityState, Errand, Tick, Universe};

use crate::{Blow, Input, Said, Traveller, Walker};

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

    /// Whether this player is in the world of this kernel now.
    fn has_player(&self, player: EntityId) -> bool;

    /// All that it knows of a player on foot, to save it. `None` for one that is not here.
    fn traveller(&self, player: EntityId) -> Option<Traveller>;

    /// Takes a player out, to hand it to another zone. `None` if it is not here, or if it is aboard a ride: rides stay.
    fn release(&mut self, player: EntityId) -> Option<Traveller>;

    /// Puts a player where it was, from the next tick on.
    fn admit(&mut self, player: EntityId, traveller: Traveller);

    /// Those that left in the last tick because they said nothing, each as it was. The next tick drops what nobody took.
    fn take_left(&mut self) -> Vec<(EntityId, Traveller)>;

    /// Entities that others have, as they were at `tick`. They can be seen and hit here, and nothing else.
    fn show(&mut self, tick: Tick, others: &[EntityState]);

    /// The blows of the last tick to those that are not here. The next tick drops what nobody took.
    fn take_blows(&mut self) -> Vec<Blow>;

    /// Takes health away in the next tick. A blow to one that is not here then does nothing.
    fn hurt(&mut self, blow: Blow);
}
