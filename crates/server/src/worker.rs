use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::{FutureExt, TryStreamExt};
use mongodb::bson::{doc, oid::ObjectId};
use reqwest::Client;

use crate::auth::MachineAuth;
use crate::claim;
use crate::state::SharedState;

/// Tiny xorshift PRNG so per-account jitter does not pull in a rand dependency.
fn next_rand() -> u64 {
    static STATE: AtomicU64 = AtomicU64::new(0);
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    x
}

fn randomize_order<T>(items: &mut [T]) {
    // `sort_by_cached_key` computes each key exactly once; using `next_rand()`
    // in `sort_by_key` would generate a new key on every comparison and violate
    // the total-order requirement of the sort implementation.
    items.sort_by_cached_key(|_| next_rand());
}

fn random_delay(min_secs: u64, max_secs: u64) -> Duration {
    let min = min_secs;
    let max = max_secs.max(min);
    let span = max - min + 1;
    Duration::from_secs(min + next_rand() % span)
}

fn is_running(state: &crate::state::AppState) -> bool {
    state.worker_running.load(Ordering::Relaxed)
}

/// Server-side execution loop: for every account in the pool that has a stored
/// access token, claim one assignment and post it. A global slot (default one)
/// makes accounts run one after another, and each run starts after a random
/// pause so activity is spread out over time.
pub fn spawn(state: SharedState) {
    tokio::spawn(async move {
        let mut builder = Client::builder()
            .timeout(Duration::from_secs(state.cfg.request_timeout_secs.max(5)))
            .connect_timeout(Duration::from_secs(15));
        if state.cfg.vk_force_ipv4 {
            builder = builder.local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
            tracing::info!("forcing IPv4 for VK requests (VK_FORCE_IPV4=true)");
        }
        let client = match builder.build() {
            Ok(client) => client,
            Err(error) => {
                tracing::error!(error = %error, "failed to build VK HTTP client");
                return;
            }
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ObjectId>();
        let gate = Arc::new(tokio::sync::Semaphore::new(
            state.cfg.worker_max_concurrent.max(1),
        ));
        let mut running: HashSet<ObjectId> = HashSet::new();
        let mut next_run: HashMap<ObjectId, Instant> = HashMap::new();
        let mut warned_no_token: HashSet<ObjectId> = HashSet::new();
        let mut first_pending = true;
        let mut last_start_seq = state.worker_start_seq.load(Ordering::Relaxed);

        let tick = Duration::from_secs(state.cfg.worker_tick_secs.max(1));
        let min_delay = state.cfg.worker_min_delay_secs;
        let max_delay = state.cfg.worker_max_delay_secs.max(min_delay);

        tracing::info!(
            tick_secs = tick.as_secs(),
            min_delay_secs = min_delay,
            max_delay_secs = max_delay,
            max_concurrent = state.cfg.worker_max_concurrent,
            running = is_running(&state),
            "server-side VK worker started"
        );

        loop {
            while let Ok(id) = rx.try_recv() {
                running.remove(&id);
                next_run.insert(id, Instant::now() + random_delay(min_delay, max_delay));
            }

            let start_seq = state.worker_start_seq.load(Ordering::Relaxed);
            if start_seq != last_start_seq {
                last_start_seq = start_seq;
                first_pending = true;
            }

            if !is_running(&state) {
                tokio::select! {
                    _ = tokio::time::sleep(tick) => {}
                    _ = state.worker_notify.notified() => {}
                }
                continue;
            }

            let now = Instant::now();
            let mut machines = match state
                .machines
                .find(doc! { "status": { "$ne": "disabled" } })
                .await
            {
                Ok(cursor) => match cursor.try_collect::<Vec<crate::models::Machine>>().await {
                    Ok(machines) => machines,
                    Err(error) => {
                        tracing::warn!(error = %error, "worker failed to load machines");
                        Vec::new()
                    }
                },
                Err(error) => {
                    tracing::warn!(error = %error, "worker failed to query machines");
                    Vec::new()
                }
            };
            randomize_order(&mut machines);
            let now_bson = mongodb::bson::DateTime::now();

            let ids: HashSet<ObjectId> = machines.iter().map(|m| m.id).collect();
            next_run.retain(|id, _| ids.contains(id));
            warned_no_token.retain(|id| ids.contains(id));
            running.retain(|id| ids.contains(id));

            for machine in machines {
                let has_token = machine
                    .access_token
                    .as_deref()
                    .map(|token| !token.trim().is_empty())
                    .unwrap_or(false);
                if !has_token {
                    if warned_no_token.insert(machine.id) {
                        tracing::warn!(
                            machine = %machine.name,
                            "account has no stored access token; replace the token to start posting"
                        );
                    }
                    continue;
                }
                warned_no_token.remove(&machine.id);

                if machine
                    .token_expires_at
                    .map(|expires| expires < now_bson)
                    .unwrap_or(false)
                {
                    tracing::debug!(
                        machine = %machine.name,
                        "worker skipped account: token expired"
                    );
                    continue;
                }

                if running.contains(&machine.id) {
                    continue;
                }

                let due = *next_run.entry(machine.id).or_insert(now);
                if now < due {
                    continue;
                }

                running.insert(machine.id);
                let skip_delay = first_pending;
                first_pending = false;

                let state = state.clone();
                let client = client.clone();
                let tx = tx.clone();
                let gate = gate.clone();
                let machine_id = machine.id;
                tokio::spawn(async move {
                    let Ok(permit) = gate.acquire_owned().await else {
                        let _ = tx.send(machine_id);
                        return;
                    };
                    if !is_running(&state) {
                        drop(permit);
                        let _ = tx.send(machine_id);
                        return;
                    }
                    // The first cycle after starting runs immediately; every
                    // later one waits a random 30-180 s.
                    if !skip_delay {
                        tokio::select! {
                            _ = tokio::time::sleep(random_delay(min_delay, max_delay)) => {}
                            _ = state.worker_notify.notified() => {}
                        }
                    }
                    if !is_running(&state) {
                        drop(permit);
                        let _ = tx.send(machine_id);
                        return;
                    }
                    match AssertUnwindSafe(run_cycle(&state, &client, machine_id))
                        .catch_unwind()
                        .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            tracing::warn!(machine_id = %machine_id, error = %error, "server worker cycle failed");
                        }
                        Err(_) => {
                            tracing::error!(machine_id = %machine_id, "server worker cycle panicked");
                        }
                    }
                    drop(permit);
                    let _ = tx.send(machine_id);
                });
            }

            tokio::select! {
                _ = tokio::time::sleep(tick) => {}
                _ = state.worker_notify.notified() => {}
            }
        }
    });
}

async fn run_cycle(
    state: &crate::state::AppState,
    client: &Client,
    machine_id: ObjectId,
) -> anyhow::Result<()> {
    if !is_running(state) {
        return Ok(());
    }
    let Some(machine) = state.machines.find_one(doc! { "_id": machine_id }).await? else {
        return Ok(());
    };
    if machine.status == "disabled" {
        return Ok(());
    }
    if machine
        .token_expires_at
        .map(|expires| expires < mongodb::bson::DateTime::now())
        .unwrap_or(false)
    {
        return Ok(());
    }
    let Some(token) = machine
        .access_token
        .clone()
        .filter(|token| !token.trim().is_empty())
    else {
        return Ok(());
    };

    let auth = MachineAuth {
        machine_id: machine.id,
        machine_name: machine.name.clone(),
        daily_day: machine.daily_day.clone(),
        daily_completed: machine.daily_completed,
        recent_content_ids: machine.recent_content_ids.clone(),
    };

    let Some(work) = claim::claim(state, &auth).await? else {
        return Ok(());
    };
    let assignment_id = ObjectId::parse_str(&work.assignment_id)?;

    // The server posts synchronously, without a separate heartbeat process, so
    // give the lease enough headroom for a slow photo/video upload.
    let lease_secs = (state.cfg.request_timeout_secs * 4)
        .max(state.cfg.upload_timeout_secs + 60)
        .max(state.cfg.lease_secs.max(0) as u64)
        .max(300);
    let lease_ms = chrono::Utc::now().timestamp_millis() + lease_secs as i64 * 1000;
    let _ = state
        .assignments
        .update_one(
            doc! { "_id": assignment_id, "status": "in_progress" },
            doc! { "$set": { "lease_expires_at": lease_ms } },
        )
        .await;

    tracing::info!(
        machine = %machine.name,
        assignment = %work.assignment_id,
        link = %work.url,
        "server worker claimed work"
    );

    match crate::vk::execute(
        state,
        client,
        &state.cfg,
        &token,
        crate::vk::ExecuteMachine {
            id: machine.id,
            name: &machine.name,
            vk_user_id: machine.vk_user_id,
        },
        &work,
    )
    .await
    {
        Ok(result) => {
            claim::complete(state, machine.id, assignment_id, Some(result)).await?;
        }
        Err(error) => {
            tracing::warn!(
                machine = %machine.name,
                assignment = %work.assignment_id,
                error = %error,
                "server worker posting failed"
            );
            claim::fail(state, machine.id, assignment_id, error, true).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_delay_stays_in_range() {
        for _ in 0..1000 {
            let delay = random_delay(30, 180).as_secs();
            assert!((30..=180).contains(&delay), "delay {delay} out of range");
        }
    }

    #[test]
    fn random_delay_handles_inverted_bounds() {
        assert_eq!(random_delay(60, 10).as_secs(), 60);
    }

    #[test]
    fn randomize_order_keeps_all_items() {
        let mut items: Vec<u32> = (0..200).collect();
        randomize_order(&mut items);
        items.sort();
        assert_eq!(items, (0..200).collect::<Vec<_>>());
    }
}
