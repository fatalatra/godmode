use chrono::Utc;
use godmode_types::{
    CancellationId, CancellationReason, CancellationTarget, CancellationTokenRef,
    CancellationTokenState,
};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct CancellationHandle {
    token_ref: Arc<Mutex<CancellationTokenRef>>,
    token: CancellationToken,
}

impl CancellationHandle {
    /// `generation` is owned by the future store-backed registry. Initial registration
    /// normally uses 1; crash recovery re-registering the same logical target must use
    /// the last durable generation + 1 so stale handles cannot be confused with live ones.
    pub fn new(target: CancellationTarget, target_id: impl Into<String>, generation: u64) -> Self {
        Self {
            token_ref: Arc::new(Mutex::new(CancellationTokenRef {
                schema_version: CancellationTokenRef::VERSION,
                id: CancellationId::new().to_string(),
                target,
                target_id: target_id.into(),
                generation,
                state: CancellationTokenState::Active,
                reason: None,
                registered_at: Utc::now(),
                expires_at: None,
                parent_token_id: None,
            })),
            token: CancellationToken::new(),
        }
    }

    pub fn child(
        &self,
        target: CancellationTarget,
        target_id: impl Into<String>,
        generation: u64,
    ) -> Self {
        let mut child = Self::new(target, target_id, generation);
        child.token = self.token.child_token();
        child.token_ref.lock().unwrap().parent_token_id =
            Some(self.token_ref.lock().unwrap().id.clone());
        child
    }

    pub fn token_ref(&self) -> CancellationTokenRef {
        self.token_ref.lock().unwrap().clone()
    }

    pub fn state(&self) -> CancellationTokenState {
        self.token_ref.lock().unwrap().state
    }

    pub fn reason(&self) -> Option<CancellationReason> {
        self.token_ref.lock().unwrap().reason
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }

    pub fn cancel(&self, reason: CancellationReason) {
        {
            let mut token_ref = self.token_ref.lock().unwrap();
            if token_ref.state == CancellationTokenState::Active {
                token_ref.state = CancellationTokenState::CancelRequested;
                token_ref.reason = Some(reason);
            }
        }
        self.token.cancel();
    }

    pub fn begin_cancelling(&self) {
        let mut token_ref = self.token_ref.lock().unwrap();
        if token_ref.state == CancellationTokenState::CancelRequested {
            token_ref.state = CancellationTokenState::Cancelling;
        }
    }

    pub fn mark_cancelled(&self) {
        let mut token_ref = self.token_ref.lock().unwrap();
        if matches!(
            token_ref.state,
            CancellationTokenState::CancelRequested | CancellationTokenState::Cancelling
        ) {
            token_ref.state = CancellationTokenState::Cancelled;
        }
    }

    pub fn mark_completed(&self) {
        let mut token_ref = self.token_ref.lock().unwrap();
        if token_ref.state == CancellationTokenState::Active {
            token_ref.state = CancellationTokenState::Completed;
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_handle_serializes_reason_state_and_generation() {
        let handle = CancellationHandle::new(CancellationTarget::Turn, "turn_test", 2);
        handle.cancel(CancellationReason::BudgetHardCap);
        assert_eq!(handle.state(), CancellationTokenState::CancelRequested);
        handle.begin_cancelling();
        assert_eq!(handle.state(), CancellationTokenState::Cancelling);
        handle.mark_cancelled();
        let json = serde_json::to_value(handle.token_ref()).unwrap();
        assert_eq!(json["generation"], 2);
        assert_eq!(json["reason"], "budget-hard-cap");
        assert_eq!(json["state"], "cancelled");
        assert!(json.get("token").is_none());
    }

    #[test]
    fn parent_cancellation_reaches_child_runtime_token() {
        let parent = CancellationHandle::new(CancellationTarget::Task, "task_test", 1);
        let child = parent.child(CancellationTarget::Turn, "turn_test", 1);
        parent.cancel(CancellationReason::UserCancel);
        assert!(child.cancellation_token().is_cancelled());
        assert_eq!(parent.reason(), Some(CancellationReason::UserCancel));
    }
}
