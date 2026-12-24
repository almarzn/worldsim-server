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

    fn task(&self, index: u16) -> Option<TaskId> {
        self.tasks.get(usize::from(index)).copied()
    }
}

impl Ai for Script {
    fn step(&self, run: &mut Run, input: &Input, tasks: &mut dyn Tasks) {
        let current = match run.path.as_slice() {
            [state] => self.task(state.raw()).map(|task| (state.raw(), task)),
            _ => None,
        };
        if let Some((_, task)) = current
            && !run.entered
        {
            tasks.enter(task);
        }

        let (index, task) = match current {
            Some(current) if run.finished.is_empty() => current,
            _ => {
                if let Some((_, task)) = current {
                    tasks.exit(task);
                }
                let (index, task) = current
                    .and_then(|(index, _)| {
                        let next = index.checked_add(1)?;
                        Some((next, self.task(next)?))
                    })
                    .unwrap_or((0, self.tasks[0]));
                tasks.enter(task);
                run.since = input.now;
                (index, task)
            }
        };
        run.entered = true;
        run.path = vec![StateId::from_raw(index)];

        run.finished.clear();
        let status = tasks.tick(task);
        if status != Status::Running {
            run.finished.push((0, status));
        }
    }
}
