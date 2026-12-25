//! Threads that help with the walking of a tick.

use std::{
    io,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    },
    thread,
};

use worldsim_core::Vec3;

use crate::{Body, World, walk};

/// How many walkers a thread takes at a time: about 0.1 ms of work.
const AT_ONCE: usize = 64;

/// One walker of a tick, and how far it wants to go.
#[derive(Clone, Copy)]
pub(crate) struct Move {
    pub(crate) from: Vec3,
    pub(crate) east: f32,
    pub(crate) north: f32,
}

/// The threads besides the one of the caller. They end when the crew is dropped.
///
/// Where a walker gets to depends on nothing but its move, so it does not matter who works it out,
/// nor whether two threads do. The caller therefore never waits for a thread: what is still
/// missing once every share is taken, it works out itself.
#[derive(Default)]
pub(crate) struct Crew {
    helpers: Vec<SyncSender<Round>>,
}

/// The moves of one tick.
#[derive(Clone)]
struct Round {
    world: Arc<World>,
    body: Body,
    moves: Arc<[Move]>,
    /// The first share that nobody has taken.
    next: Arc<AtomicUsize>,
    done: Sender<(usize, Vec<Vec3>)>,
}

impl Round {
    fn shares(&self) -> usize {
        self.moves.len().div_ceil(AT_ONCE)
    }

    fn take(&self) -> Option<usize> {
        // Only the number itself is shared: the moves were there before the round was sent.
        let share = self.next.fetch_add(1, Ordering::Relaxed);
        (share < self.shares()).then_some(share)
    }

    fn work_out(&self, share: usize) -> Vec<Vec3> {
        self.moves
            .iter()
            .skip(share * AT_ONCE)
            .take(AT_ONCE)
            .map(|m| {
                walk(
                    self.world.collisions.as_ref(),
                    self.body,
                    m.from,
                    m.east,
                    m.north,
                )
            })
            .collect()
    }
}

fn help(rounds: &Receiver<Round>) {
    for round in rounds {
        while let Some(share) = round.take() {
            // The caller may have worked it out by now, and gone on.
            round.done.send((share, round.work_out(share))).ok();
        }
    }
}

impl Crew {
    /// A crew of `threads`, the one of the caller included.
    pub(crate) fn new(threads: NonZeroUsize) -> io::Result<Self> {
        let helpers = (1..threads.get())
            .map(|_| {
                let (send, rounds) = sync_channel(1);
                thread::Builder::new()
                    .name("walkers".to_owned())
                    .spawn(move || help(&rounds))?;
                Ok(send)
            })
            .collect::<io::Result<_>>()?;
        Ok(Self { helpers })
    }

    /// Where each move ends, in the order of `moves`.
    pub(crate) fn walk(&self, world: &Arc<World>, body: Body, moves: Vec<Move>) -> Vec<Vec3> {
        let (done, results) = channel();
        let round = Round {
            world: Arc::clone(world),
            body,
            moves: moves.into(),
            next: Arc::default(),
            done,
        };
        let mut ends: Vec<Option<Vec<Vec3>>> = vec![None; round.shares()];
        // One share is for the caller. A helper that has not begun the last round is left out.
        for helper in self.helpers.iter().take(ends.len().saturating_sub(1)) {
            helper.try_send(round.clone()).ok();
        }
        while let Some(share) = round.take() {
            ends[share] = Some(round.work_out(share));
        }
        for share in 0..ends.len() {
            for (share, result) in results.try_iter() {
                ends[share] = Some(result);
            }
            ends[share].get_or_insert_with(|| round.work_out(share));
        }
        ends.into_iter().flatten().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_world;

    /// Walkers on a line through the test world, blocks included, each with its own way.
    fn moves() -> Vec<Move> {
        (0..500_u16)
            .map(|i| {
                let angle = f32::from(i);
                Move {
                    from: Vec3::new(f32::from(i) * 0.3 - 75.0, 5.0, 0.0),
                    east: angle.cos() * 3.0,
                    north: angle.sin() * 3.0,
                }
            })
            .collect()
    }

    /// Whatever the other threads do, every walker gets to the same place.
    #[test]
    fn helpers_that_are_late_or_gone_change_nothing() {
        let body = Body::new(0.4, 1.8, 4.0).expect("a body");
        let world = Arc::new(load_world("test", body).expect("the test world"));
        let expected: Vec<Vec3> = moves()
            .iter()
            .map(|m| walk(world.collisions.as_ref(), body, m.from, m.east, m.north))
            .collect();
        assert!(moves().iter().zip(&expected).any(|(m, end)| m.from != *end));

        let alone = Crew::default();
        assert_eq!(alone.walk(&world, body, moves()), expected, "alone");

        let four = Crew::new(NonZeroUsize::new(4).expect("not zero")).expect("threads");
        for _ in 0..20 {
            assert_eq!(four.walk(&world, body, moves()), expected, "four threads");
        }

        let (asleep, _unread) = sync_channel(1);
        let (gone, _) = sync_channel(1);
        // Takes a share of every round, and never says what came out.
        let (thief, stolen) = sync_channel::<Round>(1);
        let thief_thread = thread::spawn(move || {
            stolen
                .iter()
                .map(|round| usize::from(round.take().is_some()))
                .sum::<usize>()
        });
        let bad = Crew {
            helpers: vec![asleep, gone, thief],
        };
        for _ in 0..60 {
            assert_eq!(bad.walk(&world, body, moves()), expected, "bad helpers");
        }
        drop(bad);
        assert!(thief_thread.join().expect("the thief") > 0, "none stolen");
    }
}
