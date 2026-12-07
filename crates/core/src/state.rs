use crate::domain::Task;
use chrono::{DateTime, Utc};
use godmode_types::{TaskStatus, TurnStatus, WorkerStatus};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskCommand {
    Queue,
    AcquireWorkerLease,
    EnvironmentReady,
    Block,
    Unblock,
    FinishImplementation,
    FailReviewGate,
    AcceptRepair,
    PassReviewGates,
    Fail,
    Cancel,
    Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid task transition from {from} via {command:?}")]
pub struct InvalidTaskTransition {
    pub from: TaskStatus,
    pub command: TaskCommand,
}

impl TaskCommand {
    pub fn target_status(self, from: TaskStatus) -> Option<TaskStatus> {
        use TaskCommand as C;
        use TaskStatus as S;

        match (from, self) {
            (S::Draft, C::Queue) => Some(S::Queued),
            (S::Draft, C::Cancel) => Some(S::Cancelled),
            (S::Queued, C::AcquireWorkerLease) => Some(S::Provisioning),
            (S::Queued, C::Fail) => Some(S::Failed),
            (S::Queued, C::Cancel) => Some(S::Cancelled),
            (S::Provisioning, C::EnvironmentReady) => Some(S::Running),
            (S::Provisioning, C::Fail) => Some(S::Failed),
            (S::Provisioning, C::Cancel) => Some(S::Cancelled),
            (S::Running, C::Block) => Some(S::Blocked),
            (S::Running, C::FinishImplementation) => Some(S::ReviewPending),
            (S::Running, C::Fail) => Some(S::Failed),
            (S::Running, C::Cancel) => Some(S::Cancelled),
            (S::Blocked, C::Unblock) => Some(S::Running),
            (S::Blocked, C::Fail) => Some(S::Failed),
            (S::Blocked, C::Cancel) => Some(S::Cancelled),
            (S::ReviewPending, C::Fail) => Some(S::Failed),
            (S::ReviewPending, C::FailReviewGate) => Some(S::ChangesRequested),
            (S::ReviewPending, C::PassReviewGates) => Some(S::Completed),
            (S::ReviewPending, C::Cancel) => Some(S::Cancelled),
            (S::ChangesRequested, C::AcceptRepair) => Some(S::Queued),
            (S::ChangesRequested, C::Cancel) => Some(S::Cancelled),
            (S::Failed, C::Retry) => Some(S::Queued),
            _ => None,
        }
    }
}

impl Task {
    pub fn can_apply(&self, command: TaskCommand) -> bool {
        command.target_status(self.status).is_some()
    }

    pub fn apply_command(
        &mut self,
        command: TaskCommand,
        at: DateTime<Utc>,
    ) -> Result<TaskStatus, InvalidTaskTransition> {
        let to = command
            .target_status(self.status)
            .ok_or(InvalidTaskTransition {
                from: self.status,
                command,
            })?;
        self.status = to;
        self.updated_at = at;
        Ok(to)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerCommand {
    Start,
    MarkRunning,
    WaitInput,
    Resume,
    ReportResult,
    PersistManifest,
    Stop,
    MarkCancelled,
    MarkLost,
    MarkFailed,
}

pub fn worker_transition(from: WorkerStatus, command: WorkerCommand) -> Option<WorkerStatus> {
    use WorkerCommand as C;
    use WorkerStatus as S;
    match (from, command) {
        (S::Created, C::Start) => Some(S::Starting),
        (S::Created, C::Stop) => Some(S::Stopping),
        (S::Starting, C::MarkRunning) => Some(S::Running),
        (S::Starting, C::Stop) => Some(S::Stopping),
        (S::Starting, C::MarkLost) => Some(S::Lost),
        (S::Running, C::WaitInput) => Some(S::WaitingInput),
        (S::Running, C::ReportResult) => Some(S::Completing),
        (S::Running, C::Stop) => Some(S::Stopping),
        (S::Running, C::MarkLost) => Some(S::Lost),
        (S::WaitingInput, C::Resume) => Some(S::Running),
        (S::WaitingInput, C::Stop) => Some(S::Stopping),
        (S::WaitingInput, C::MarkLost) => Some(S::Lost),
        (S::Completing, C::PersistManifest) => Some(S::Completed),
        (S::Completing, C::Stop) => Some(S::Stopping),
        (S::Completing, C::MarkLost) => Some(S::Lost),
        (S::Stopping, C::MarkCancelled) => Some(S::Cancelled),
        (S::Stopping, C::MarkLost) => Some(S::Lost),
        (S::Stopping, C::MarkFailed) => Some(S::Failed),
        (S::Lost, C::MarkFailed) => Some(S::Failed),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnCommand {
    Queue,
    StartStreaming,
    BeginFinalizing,
    Complete,
    RequestCancel,
    Cancel,
    Fail,
}

pub fn turn_transition(from: TurnStatus, command: TurnCommand) -> Option<TurnStatus> {
    use TurnCommand as C;
    use TurnStatus as S;
    match (from, command) {
        (S::Created, C::Queue) => Some(S::Queued),
        (S::Created, C::Cancel) => Some(S::Cancelled),
        (S::Created, C::Fail) => Some(S::Failed),
        (S::Queued, C::StartStreaming) => Some(S::Streaming),
        (S::Streaming, C::BeginFinalizing) => Some(S::Finalizing),
        (S::Finalizing, C::Complete) => Some(S::Completed),
        (S::Queued, C::RequestCancel) => Some(S::Cancelling),
        (S::Streaming, C::RequestCancel) => Some(S::Cancelling),
        (S::Finalizing, C::RequestCancel) => Some(S::Cancelling),
        (S::Queued, C::Cancel) => Some(S::Cancelled),
        (S::Streaming, C::Cancel) => Some(S::Cancelled),
        (S::Finalizing, C::Cancel) => Some(S::Cancelled),
        (S::Cancelling, C::Complete) => Some(S::Completed),
        (S::Cancelling, C::Cancel) => Some(S::Cancelled),
        (S::Queued, C::Fail) => Some(S::Failed),
        (S::Streaming, C::Fail) => Some(S::Failed),
        (S::Finalizing, C::Fail) => Some(S::Failed),
        (S::Cancelling, C::Fail) => Some(S::Failed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Task;
    use crate::ids::{ProjectId, ThreadId};

    fn task() -> Task {
        Task::new(ProjectId::new(), ThreadId::new(), "state machine test")
    }

    #[test]
    fn happy_path_uses_canonical_task_states() {
        let mut task = task();
        for command in [
            TaskCommand::Queue,
            TaskCommand::AcquireWorkerLease,
            TaskCommand::EnvironmentReady,
            TaskCommand::FinishImplementation,
            TaskCommand::PassReviewGates,
        ] {
            assert!(task.apply_command(command, Utc::now()).is_ok());
        }
        assert_eq!(task.status, TaskStatus::Completed);
    }

    #[test]
    fn canonical_task_status_names_are_stable() {
        let names: Vec<_> = [
            TaskStatus::Draft,
            TaskStatus::Queued,
            TaskStatus::Provisioning,
            TaskStatus::Running,
            TaskStatus::Blocked,
            TaskStatus::ReviewPending,
            TaskStatus::ChangesRequested,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ]
        .into_iter()
        .map(|status| serde_json::to_string(&status).unwrap())
        .collect();
        assert_eq!(
            names,
            [
                "\"draft\"",
                "\"queued\"",
                "\"provisioning\"",
                "\"running\"",
                "\"blocked\"",
                "\"review_pending\"",
                "\"changes_requested\"",
                "\"completed\"",
                "\"failed\"",
                "\"cancelled\""
            ]
        );
    }

    #[test]
    fn review_pending_fail_path() {
        for status in [
            TaskStatus::Queued,
            TaskStatus::Blocked,
            TaskStatus::ReviewPending,
        ] {
            assert_eq!(
                TaskCommand::Fail.target_status(status),
                Some(TaskStatus::Failed)
            );
        }
    }

    #[test]
    fn invalid_transition_is_rejected_without_mutating() {
        let mut task = task();
        let before = task.clone();
        let result = task.apply_command(TaskCommand::PassReviewGates, Utc::now());
        assert!(result.is_err());
        assert_eq!(task, before);
    }

    #[test]
    fn terminal_task_states_have_no_outgoing_transitions_except_failed_retry() {
        for status in [TaskStatus::Completed, TaskStatus::Cancelled] {
            for command in [
                TaskCommand::Queue,
                TaskCommand::AcquireWorkerLease,
                TaskCommand::EnvironmentReady,
                TaskCommand::Unblock,
                TaskCommand::PassReviewGates,
                TaskCommand::Cancel,
                TaskCommand::Retry,
            ] {
                assert_eq!(command.target_status(status), None);
            }
        }
        assert_eq!(
            TaskCommand::Retry.target_status(TaskStatus::Failed),
            Some(TaskStatus::Queued)
        );
    }

    #[test]
    fn worker_and_turn_machines_use_canonical_states() {
        assert_eq!(
            worker_transition(WorkerStatus::Running, WorkerCommand::WaitInput),
            Some(WorkerStatus::WaitingInput)
        );
        assert_eq!(
            worker_transition(WorkerStatus::Completing, WorkerCommand::PersistManifest),
            Some(WorkerStatus::Completed)
        );
        assert_eq!(
            turn_transition(TurnStatus::Streaming, TurnCommand::RequestCancel),
            Some(TurnStatus::Cancelling)
        );
        assert_eq!(
            turn_transition(TurnStatus::Cancelling, TurnCommand::Cancel),
            Some(TurnStatus::Cancelled)
        );
        assert_eq!(
            worker_transition(WorkerStatus::Stopping, WorkerCommand::MarkLost),
            Some(WorkerStatus::Lost)
        );
        assert_eq!(
            turn_transition(TurnStatus::Created, TurnCommand::Cancel),
            Some(TurnStatus::Cancelled)
        );
        assert_eq!(
            turn_transition(TurnStatus::Created, TurnCommand::Fail),
            Some(TurnStatus::Failed)
        );
        assert_eq!(
            turn_transition(TurnStatus::Cancelling, TurnCommand::Complete),
            Some(TurnStatus::Completed)
        );
    }
}
