use super::names::Sealed;
use super::{Ai, Input, Run, StateId, Status, TaskId, Tasks};

/// A fixed list of tasks, played one at a time in a loop. It reads no facts and no events.
#[derive(Clone, Debug)]
pub struct Script {
    tasks: Vec<TaskId>,
}

impl Script {
    /// `None` when there is nothing to play, or more tasks than a [`Run`] can point at.
    pub fn new(tasks: impl IntoIterator<Item = TaskId>) -> Option<Self> {
        let tasks: Vec<_> = tasks.into_iter().collect();
        let fits = !tasks.is_empty() && tasks.len() <= usize::from(u16::MAX) + 1;
        fits.then_some(Self { tasks })
    }
}

impl Ai for Script {
    fn step(&self, run: &mut Run, input: &Input, tasks: &mut dyn Tasks) {
        let current = run
            .path
            .first()
            .map(|state| usize::from(state.raw()))
            .filter(|&index| run.path.len() == 1 && index < self.tasks.len());
        let finished = !run.finished.is_empty();

        let index = match current {
            Some(index) if !finished => {
                if !run.entered {
                    tasks.enter(self.tasks[index]);
                }
                index
            }
            _ => {
                if let Some(index) = current {
                    if !run.entered {
                        tasks.enter(self.tasks[index]);
                    }
                    tasks.exit(self.tasks[index]);
                }
                let next = current.map_or(0, |index| (index + 1) % self.tasks.len());
                tasks.enter(self.tasks[next]);
                run.since = input.now;
                next
            }
        };
        run.entered = true;
        // `new` caps the length, so every index fits.
        run.path = vec![StateId::from_raw(index as u16)];

        run.finished.clear();
        let status = tasks.tick(self.tasks[index]);
        if status != Status::Running {
            run.finished.push((0, status));
        }
    }
}
