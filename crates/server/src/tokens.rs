use chrono::{Duration, FixedOffset, TimeZone, Utc};
use mongodb::bson::{doc, DateTime};

use crate::state::AppState;

/// Tokens live until the next 00:00 GMT+3, which is 21:00 UTC.
pub fn next_midnight_gmt3() -> DateTime {
    let tz = FixedOffset::east_opt(3 * 3600).expect("valid GMT+3 offset");
    let now = Utc::now();
    let local = now.with_timezone(&tz);
    let midnight = tz
        .from_local_datetime(&local.date_naive().and_hms_opt(0, 0, 0).expect("valid time"))
        .single()
        .expect("valid local midnight");
    let next = if midnight > now {
        midnight
    } else {
        midnight + Duration::days(1)
    };
    DateTime::from_millis(next.timestamp_millis())
}

/// Assigns a TTL to legacy tokens and clears tokens once they expire. Clearing
/// keeps the account (links/content/history) but makes the worker skip it until
/// a new token is pasted.
pub async fn expire(state: &AppState) -> anyhow::Result<()> {
    let next = next_midnight_gmt3();
    state
        .machines
        .update_many(
            doc! {
                "access_token": { "$type": "string" },
                "token_expires_at": { "$exists": false }
            },
            doc! { "$set": { "token_expires_at": next } },
        )
        .await?;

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
    use chrono::Timelike;

    #[test]
    fn next_midnight_is_in_the_future_and_at_21_utc() {
        let next = next_midnight_gmt3();
        let secs = next.timestamp_millis() / 1000;
        assert!(secs > Utc::now().timestamp());
        let utc = chrono::DateTime::from_timestamp(secs, 0).expect("valid timestamp");
        assert_eq!((utc.hour(), utc.minute(), utc.second()), (21, 0, 0));
    }
}
