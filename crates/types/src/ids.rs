use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn new_uuid_v7_string() -> String {
    Uuid::now_v7().to_string()
}

macro_rules! define_id {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new() -> Self {
                Self(new_uuid_v7_string())
            }

            pub fn from_string(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = std::convert::Infallible;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Ok(Self(value.to_string()))
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
    };
}

define_id!(WorkspaceId);
define_id!(ProjectId);
define_id!(ThreadId);
define_id!(TaskId);
define_id!(WorkerId);
define_id!(AgentId);
define_id!(AgentRunId);
define_id!(TurnId);
define_id!(ProviderAccountId);
define_id!(ProviderSessionId);
define_id!(WorktreeId);
define_id!(ArtifactId);
define_id!(EventId);
define_id!(AuditEventId);
define_id!(CapabilityRequestId);
define_id!(ApprovalDecisionId);
define_id!(EvidenceId);
define_id!(UsageRecordId);
define_id!(CancellationId);

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Version;

    #[test]
    fn generated_ids_are_uuid_v7() {
        let id = TaskId::new();
        let uuid = Uuid::parse_str(id.as_str()).unwrap();
        assert_eq!(uuid.get_version(), Some(Version::SortRand));
    }

    #[test]
    fn uuid_v7_generation_is_ordered_within_process() {
        let mut previous = EventId::new();
        for _ in 0..128 {
            let next = EventId::new();
            assert!(next > previous, "UUIDv7 generation regressed ordering");
            previous = next;
        }
    }
}
