use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, TimeZone, Utc};

pub fn to_millis(value: DateTime<Utc>) -> i64 {
    value.timestamp_millis()
}

pub fn from_millis(value: i64) -> StoreResult<DateTime<Utc>> {
    Utc.timestamp_millis_opt(value)
        .single()
        .ok_or(StoreError::InvalidTimestamp(value))
}

pub fn opt_to_millis(value: Option<DateTime<Utc>>) -> Option<i64> {
    value.map(to_millis)
}
