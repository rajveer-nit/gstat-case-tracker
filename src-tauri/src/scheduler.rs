//! A single blocking worker owns networking. Only the short scheduling decisions
//! run under a lock, so the tray can always request a refresh or resume.
use crate::{
    history::Store,
    source::{self, Rules},
    update, Bench, Counts, Failure, Snapshot,
};
use anyhow::Result;
use chrono::Utc;
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

const HOUR: Duration = Duration::from_secs(3600);
fn now() -> i64 {
    Utc::now().timestamp_millis()
}

struct Clock {
    due: Instant,
    running: bool,
    pending: Option<&'static str>,
    import: Option<(String, mpsc::Sender<Result<()>>)>,
}
impl Clock {
    fn new(t: Instant) -> Self {
        Self {
            due: t + HOUR,
            running: false,
            pending: Some("startup"),
            import: None,
        }
    }
    fn request(&mut self, t: Instant, reason: &'static str) {
        if reason == "resume" {
            self.due = t + HOUR;
        }
        if !self.running {
            self.pending.get_or_insert(reason);
        }
    }
    fn tick(&mut self, t: Instant) {
        if t >= self.due {
            self.request(t, "hourly");
            self.due = t + HOUR;
        }
    }
}
#[derive(Clone)]
pub struct Scheduler(Arc<(Mutex<Clock>, Condvar)>);
impl Scheduler {
    pub fn busy(&self) -> bool {
        let c = self.0 .0.lock().unwrap();
        c.running || c.pending.is_some()
    }
    pub fn request(&self, reason: &'static str) {
        self.0 .0.lock().unwrap().request(Instant::now(), reason);
        self.0 .1.notify_one();
    }
    pub fn import(&self, raw: String) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        {
            let mut c = self.0 .0.lock().unwrap();
            anyhow::ensure!(c.import.is_none(), "Another rule import is queued");
            c.import = Some((raw, tx));
            c.pending = Some("rules");
        }
        self.0 .1.notify_one();
        rx.recv()?
    }
    pub fn start(path: PathBuf, emit: impl Fn(Snapshot, bool) + Send + 'static) -> Self {
        let s = Self(Arc::new((
            Mutex::new(Clock::new(Instant::now())),
            Condvar::new(),
        )));
        let worker = s.clone();
        thread::spawn(move || {
            let (lock, signal) = &*worker.0;
            loop {
                let (reason, import) = {
                    let mut c = lock.lock().unwrap();
                    loop {
                        let t = Instant::now();
                        c.tick(t);
                        if let Some(reason) = c.pending.take() {
                            c.running = true;
                            break (reason, c.import.take());
                        }
                        let delay = c.due.saturating_duration_since(t);
                        c = signal.wait_timeout(c, delay).unwrap().0;
                    }
                };
                let result = (|| -> Result<()> {
                    let mut db = Store::open(&path)?;
                    emit(cached(&db)?, true);
                    let client = source::client()?;
                    if let Some((raw, reply)) = import {
                        let result = update::activate(&mut db, &raw, &client);
                        let ok = result.is_ok();
                        let _ = reply.send(result.map(|_| ()));
                        if !ok {
                            return Ok(());
                        }
                    }
                    collect(&mut db, &client, reason, &emit)
                })();
                if let Err(e) = result {
                    eprintln!("Collection stopped: {e}")
                }
                {
                    let mut c = lock.lock().unwrap();
                    c.tick(Instant::now());
                    c.running = false;
                }
                if let Ok(snapshot) = Store::open(&path).and_then(|db| cached(&db)) {
                    emit(snapshot, worker.busy())
                }
            }
        });
        s
    }
}
fn roster(db: &Store, rules: &Rules) -> Result<Vec<Bench>> {
    let mut all = rules.benches.clone();
    if let Some(json) = db.get("unmapped")? {
        for b in serde_json::from_str::<Vec<Bench>>(&json)? {
            if !all.iter().any(|a| a.id == b.id || a.path == b.path) {
                all.push(b)
            }
        }
    }
    Ok(all)
}
pub fn cached(db: &Store) -> Result<Snapshot> {
    db.snapshot(&roster(db, &update::current(db)?)?)
}
fn transient(err: &Failure) -> bool {
    matches!(
        err.code.as_str(),
        "timeout" | "network" | "http_408" | "http_429"
    ) || err.code.starts_with("http_5")
}
fn rounds(
    benches: &[Bench],
    mut fetch: impl FnMut(&Bench) -> Result<Counts, Failure>,
    mut save: impl FnMut(&Bench, Result<Counts, &Failure>) -> Result<()>,
    mut sleep: impl FnMut(Duration),
) -> Result<bool> {
    let mut todo = benches.iter().collect::<Vec<_>>();
    let mut structural = false;
    for backoff in [0, 5, 20] {
        if todo.is_empty() {
            break;
        }
        sleep(Duration::from_secs(backoff));
        let mut retry = vec![];
        for b in todo {
            let result = fetch(b);
            save(b, result.as_ref().copied())?;
            let mut delay = 1;
            if let Err(err) = result {
                if transient(&err) {
                    retry.push(b)
                } else {
                    structural = true
                }
                delay = err
                    .retry_after
                    .unwrap_or(if err.code == "http_429" { 60 } else { 1 })
                    .max(1);
            }
            sleep(Duration::from_secs(delay));
        }
        todo = retry;
    }
    Ok(structural)
}
fn collect(
    db: &mut Store,
    client: &reqwest::blocking::Client,
    reason: &str,
    emit: &impl Fn(Snapshot, bool),
) -> Result<()> {
    let mut rules = update::current(db)?;
    let last = db
        .get("rules_checked")?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or_default();
    let daily = now() - last >= 86_400_000;
    if daily {
        db.set("rules_checked", &now().to_string())?;
        if let Ok(raw) = update::download() {
            if let Ok(next) = update::activate(db, &raw, client) {
                rules = next;
                thread::sleep(Duration::from_secs(1))
            }
        }
    }
    let run = db.start(reason, rules.version, now())?;
    let (present, principal) = match source::discover_with_principal(client, &rules) {
        Ok((all, result)) => {
            let extra = all
                .iter()
                .filter(|b| b.jurisdiction.is_empty())
                .collect::<Vec<_>>();
            db.set("unmapped", &serde_json::to_string(&extra)?)?;
            (Some(all), result)
        }
        Err(e) => (None, Err(e)),
    };
    let mut first = Some(principal);
    let mut benches = roster(db, &rules)?;
    benches.sort_by_key(|b| b.id != "principal");
    let structural = rounds(
        &benches,
        |b| {
            if b.id == "principal" {
                if let Some(result) = first.take() {
                    return result;
                }
            }
            if present
                .as_ref()
                .is_some_and(|list| !list.iter().any(|a| a.id == b.id))
            {
                return Err(Failure {
                    code: "identity".into(),
                    message: "Bench missing from GSTAT selector".into(),
                    retry_after: None,
                });
            }
            source::fetch(client, &rules, b)
        },
        |b, result| {
            db.record(run, b, now(), result)?;
            emit(db.snapshot(&benches)?, true);
            Ok(())
        },
        thread::sleep,
    )?;
    if structural && !daily {
        if let Ok(raw) = update::download() {
            let _ = update::activate(db, &raw, client);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_coalesces_and_skips_missed_hours() {
        let t = Instant::now();
        let mut c = Clock::new(t);
        assert_eq!(c.pending.take(), Some("startup"));
        c.running = true;
        c.request(t, "manual");
        c.request(t + HOUR * 5, "resume");
        c.running = false;
        c.tick(t + HOUR * 5);
        assert_eq!(c.pending, None);
        c.tick(t + HOUR * 6);
        c.request(t + HOUR * 6, "manual");
        assert_eq!(c.pending.take(), Some("hourly"));
        c.tick(t + HOUR * 11);
        assert_eq!(c.pending.take(), Some("hourly"));
        c.request(t + HOUR * 11, "resume");
        assert_eq!(c.pending.take(), Some("resume"));
    }
    #[test]
    fn offline_recovery_and_partial_retry() {
        for offline in [false, true] {
            let rules = update::bundled().unwrap();
            let rows = &rules.benches[..3];
            let mut n = [0; 3];
            let mut successes = 0;
            let mut pauses = vec![];
            rounds(
                rows,
                |b| {
                    let i = rows.iter().position(|r| r.id == b.id).unwrap();
                    n[i] += 1;
                    if (offline || i == 1) && n[i] < 3 {
                        Err(Failure {
                            code: "network".into(),
                            message: "offline".into(),
                            retry_after: Some(12),
                        })
                    } else {
                        Ok([0; 4])
                    }
                },
                |_, result| {
                    successes += usize::from(result.is_ok());
                    Ok(())
                },
                |d| pauses.push(d.as_secs()),
            )
            .unwrap();
            assert_eq!(successes, 3);
            assert_eq!(n, if offline { [3, 3, 3] } else { [1, 3, 1] });
            assert!(pauses.contains(&12) && pauses.contains(&5) && pauses.contains(&20));
        }
    }
}
