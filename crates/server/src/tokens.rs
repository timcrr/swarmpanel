use chrono::{FixedOffset, TimeZone, Utc};
use mongodb::bson::{doc, DateTime};

use crate::state::AppState;

/// Current calendar day in GMT+3, e.g. `2026-11-24`.
pub fn day_key_gmt3() -> String {
    let tz = FixedOffset::east_opt(3 * 3600).expect("valid GMT+3 offset");
    Utc::now().with_timezone(&tz).format("%Y-%m-%d").to_string()
}

/// Start of the current calendar day in GMT+3, as an RFC3339 UTC string.
/// Assignment `finished_at` values use the same format, so string `$gte`
/// comparisons work.
pub fn day_start_gmt3() -> String {
    let tz = FixedOffset::east_opt(3 * 3600).expect("valid GMT+3 offset");
    let local = Utc::now().with_timezone(&tz);
    let start = tz
        .from_local_datetime(&local.date_naive().and_hms_opt(0, 0, 0).expect("valid time"))
        .single()
        .expect("valid local midnight");
    start.with_timezone(&Utc).to_rfc3339()
}

/// Turns VK's `expires_in` (seconds) into an absolute expiry. `0` (offline /
/// non-expiring token) or a negative value means "no TTL".
pub fn expiry_from_secs(seconds: i64) -> Option<DateTime> {
    if seconds <= 0 {
        return None;
    }
    Some(DateTime::from_millis(
        DateTime::now().timestamp_millis() + seconds * 1000,
    ))
}

/// Assigns a TTL to legacy tokens and clears tokens once they expire. Clearing
/// keeps the account (links/content/history) but makes the worker skip it until
/// a new token is pasted.
pub async fn expire(state: &AppState) -> anyhow::Result<()> {
    if let Some(expires) = expiry_from_secs(state.cfg.default_token_ttl_secs) {
        state
            .machines
            .update_many(
                doc! {
                    "access_token": { "$type": "string" },
                    "token_expires_at": { "$exists": false }
                },
                doc! { "$set": { "token_expires_at": expires } },
            )
            .await?;
    }

    let cleared = state
        .machines
        .update_many(
            doc! { "token_expires_at": { "$lt": DateTime::now() } },
            doc! {
                "$unset": { "access_token": "", "token_expires_at": "" },
                "$set": { "status": "offline" }
            },
        )
        .await?;
    if cleared.modified_count > 0 {
        tracing::info!(
            count = cleared.modified_count,
            "cleared expired VK access tokens"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_or_negative_means_no_expiry() {
        assert!(expiry_from_secs(0).is_none());
        assert!(expiry_from_secs(-60).is_none());
    }

    #[test]
    fn positive_seconds_produce_future_expiry() {
        let expires = expiry_from_secs(3600).expect("expiry");
        let delta = expires.timestamp_millis() - DateTime::now().timestamp_millis();
        assert!((3_500_000..=3_700_000).contains(&delta), "delta {delta}");
    }

    #[test]
    fn day_start_is_within_the_last_24_hours() {
        let start = chrono::DateTime::parse_from_rfc3339(&day_start_gmt3()).expect("valid date");
        let delta = chrono::Utc::now().signed_duration_since(start.with_timezone(&chrono::Utc));
        assert!(delta.num_seconds() >= 0);
        assert!(delta.num_seconds() < 24 * 3600);
    }
}
