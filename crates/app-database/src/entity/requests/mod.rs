use std::sync::Arc;

pub mod file_reference;
pub mod request_info;

/// Lease id fencing bot deliveries: a stale scheduled task cannot mutate a
/// newer attempt.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeliveryAttemptId(pub Arc<str>);

impl DeliveryAttemptId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Arc<str>> for DeliveryAttemptId {
    fn from(value: Arc<str>) -> Self {
        Self(value)
    }
}

impl From<&str> for DeliveryAttemptId {
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for DeliveryAttemptId {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}
