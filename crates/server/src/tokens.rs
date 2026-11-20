use mongodb::bson::{doc, DateTime};

use crate::state::AppState;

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
}
