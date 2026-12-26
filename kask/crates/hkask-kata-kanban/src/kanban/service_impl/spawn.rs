use super::{KanbanError, KanbanService};
use crate::kanban::Task;
use hkask_types::WebID;
use hkask_types::id::TaskId;

impl KanbanService {
    /// Read a task for spawning: only its owner may delegate it. Writes
    /// nothing — the task's record of a spawn is the comment made once the
    /// spawn port has accepted the request.
    pub fn task_for_spawn(&self, task_id: TaskId, actor: WebID) -> Result<Task, KanbanError> {
        let task = self.require_task(task_id)?;
        Self::require_task_owner(&task, actor)?;
        // Spawn delegates work off the task; a read-only mirror must refuse
        // it like every other task write path (F041).
        self.require_mutable_task_board_snapshot(&task)?;
        Ok(task)
    }
}
