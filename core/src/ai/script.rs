use super::names::Sealed;
use super::tree::Task;
use super::{
    Ai, Input, Place, Position, RestoreError, Run, Saved, StateId, Status, TaskId, TaskTable, Tasks,
};
use crate::Tick;

/// A fixed list of tasks, played one at a time in a loop. It reads no facts and no events.
#[derive(Clone, Debug)]
pub struct Script {
    tasks: Vec<Task>,
}

impl Script {
    /// `None` when there is nothing to play, a task that `names` does not have, or more tasks than
    /// a [`Run`] can point at.
    pub fn new(names: &TaskTable, tasks: impl IntoIterator<Item = TaskId>) -> Option<Self> {
        let with_name = |id| {
            let name = names.name(id)?.to_owned();
            Some(Task { id, name })
        };
        let tasks: Vec<_> = tasks.into_iter().map(with_name).collect::<Option<_>>()?;
        let fits = !tasks.is_empty() && tasks.len() <= usize::from(u16::MAX) + 1;
        fits.then_some(Self { tasks })
    }

    fn task(&self, index: u16) -> Option<&Task> {
        self.tasks.get(usize::from(index))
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
            tasks.resume(task.id);
        }

        let (index, task) = match current {
            Some(current) if run.finished.is_empty() => current,
            _ => {
                match current {
                    Some((_, task)) => tasks.exit(task.id),
                    None => tasks.forget_all(),
                }
                let (index, task) = current
                    .and_then(|(index, _)| {
                        let next = index.checked_add(1)?;
                        Some((next, self.task(next)?))
                    })
                    .unwrap_or((0, &self.tasks[0]));
                tasks.enter(task.id);
                run.since = input.now;
                (index, task)
            }
        };
        run.entered = true;
        run.path = vec![StateId::from_raw(index)];

        run.finished.clear();
        let status = tasks.tick(task.id);
        if status != Status::Running {
            run.finished.push((0, status));
        }
    }

    fn save(&self, run: &Run) -> Saved {
        let position = match run.path.as_slice() {
            [state] => self.task(state.raw()).map(|task| Position {
                index: state.raw(),
                task: task.name.clone(),
            }),
            _ => None,
        };
        // A run of another AI starts over, so it is saved as a new one.
        let new = Run::default();
        let run = if position.is_some() { run } else { &new };
        Saved {
            place: Place::Position(position),
            since: run.since,
            finished: run.finished.clone(),
            held: Vec::new(),
            firm: Vec::new(),
            conditions: Vec::new(),
            aside: Vec::new(),
        }
    }

    fn restore(&self, saved: &Saved) -> Result<Run, RestoreError> {
        let refused = || RestoreError {
            place: saved.place.clone(),
        };
        let Place::Position(position) = &saved.place else {
            return Err(refused());
        };
        let transitions = saved.held.len() + saved.firm.len() + saved.conditions.len();
        if transitions + saved.aside.len() > 0 {
            return Err(refused());
        }
        match (position, saved.finished.as_slice()) {
            (None, []) if saved.since == Tick::default() => Ok(Run::default()),
            (Some(position), [] | [(0, Status::Done | Status::Failed)])
                if self
                    .task(position.index)
                    .is_some_and(|task| task.name == position.task) =>
            {
                Ok(Run {
                    path: vec![StateId::from_raw(position.index)],
                    since: saved.since,
                    finished: saved.finished.clone(),
                    entered: false,
                    ..Run::default()
                })
            }
            _ => Err(refused()),
        }
    }
}
