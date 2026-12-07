use anyhow::{Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub(crate) struct Limits {
    pub calls: u32,
    pub models: u32,
    pub in_flight: Semaphore,
    pub model_slot: Semaphore,
    window: Mutex<(Instant, u32)>,
}

impl Limits {
    pub fn load() -> Result<Self> {
        Ok(Self {
            calls: super::setting("VOICE_CALLS_PER_DAY", "50")
                .parse()
                .context("invalid VOICE_CALLS_PER_DAY")?,
            models: super::setting("VOICE_MODEL_REQUESTS_PER_DAY", "0")
                .parse()
                .context("invalid VOICE_MODEL_REQUESTS_PER_DAY")?,
            in_flight: Semaphore::new(16),
            model_slot: Semaphore::new(1),
            window: Mutex::new((Instant::now(), 0)),
        })
    }

    // A single global window keeps unauthenticated traffic from allocating
    // state for every address it presents.
    pub fn accept_request(&self) -> bool {
        let Ok(mut window) = self.window.lock() else {
            return false;
        };
        if window.0.elapsed() >= Duration::from_secs(60) {
            *window = (Instant::now(), 0);
        }
        if window.1 >= 120 {
            return false;
        }
        window.1 += 1;
        true
    }

    pub fn admit(
        &self,
        c: &mut Connection,
        sid: &str,
        caller: &[u8],
        initial: bool,
    ) -> Result<bool> {
        if self.calls == 0 {
            return Ok(false);
        }
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Rolling window is shared by every process using this database.
        tx.execute("DELETE FROM calls WHERE sid IN (SELECT sid FROM voice_admissions WHERE started<=unixepoch()-86400)",[])?;
        tx.execute(
            "DELETE FROM voice_admissions WHERE started<=unixepoch()-86400",
            [],
        )?;
        if initial {
            tx.execute(
                "INSERT OR IGNORE INTO voice_admissions(sid,caller_key,started,turns)
                SELECT ?1,?2,unixepoch(),0
                WHERE (SELECT count(*) FROM voice_admissions) < ?3
                AND (SELECT count(*) FROM voice_admissions WHERE caller_key=?2)<5",
                params![sid, caller, self.calls],
            )?;
        }
        let allowed=tx.execute("UPDATE voice_admissions SET turns=turns+1 WHERE sid=? AND turns<8 AND started>unixepoch()-300",[sid])?==1;
        tx.commit()?;
        Ok(allowed)
    }

    pub fn reserve_model(&self, c: &mut Connection, sid: &str) -> Result<bool> {
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM voice_model_usage WHERE reserved<=unixepoch()-86400",
            [],
        )?;
        let reserved = tx.execute(
            "INSERT INTO voice_model_usage SELECT ?1,unixepoch()
            WHERE (SELECT count(*) FROM voice_model_usage) < ?2
            AND (SELECT count(*) FROM voice_model_usage WHERE sid=?1)<2",
            params![sid, self.models],
        )? == 1;
        tx.commit()?;
        Ok(reserved)
    }
}
