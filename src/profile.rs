use std::collections::HashMap;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stat {
    calls: u64,
    nanos: u128,
    bytes: u64,
}

#[derive(Debug, Default)]
struct ProfileState {
    started: Option<Instant>,
    entries: HashMap<&'static str, Stat>,
}

impl ProfileState {
    fn reset(&mut self) {
        self.entries.clear();
        self.started = Some(Instant::now());
    }

    fn record(&mut self, name: &'static str, nanos: u128, bytes: u64) {
        let entry = self.entries.entry(name).or_default();
        entry.calls += 1;
        entry.nanos += nanos;
        entry.bytes += bytes;
    }

    fn format_report(&self, total_nanos: u128) -> String {
        let effective_total = if total_nanos > 0 {
            total_nanos
        } else {
            self.entries.values().map(|s| s.nanos).sum()
        };
        let total_ms = effective_total as f64 / 1_000_000.0;
        let mut rows: Vec<(&'static str, Stat)> = self.entries.iter().map(|(&k, &v)| (k, v)).collect();
        rows.sort_by(|a, b| b.1.nanos.cmp(&a.1.nanos).then_with(|| a.0.cmp(b.0)));

        let mut out = format!("[codemap-profile] total={total_ms:.2}ms\n");
        for (name, stat) in rows {
            let ms = stat.nanos as f64 / 1_000_000.0;
            let pct = if effective_total > 0 {
                (stat.nanos as f64 / effective_total as f64) * 100.0
            } else {
                0.0
            };
            if stat.bytes > 0 {
                let kb = stat.bytes as f64 / 1024.0;
                out.push_str(&format!(
                    "  {name:<28} {ms:8.2}ms  ({pct:5.1}%)  calls={}  bytes={kb:.1}KB\n",
                    stat.calls
                ));
            } else {
                out.push_str(&format!(
                    "  {name:<28} {ms:8.2}ms  ({pct:5.1}%)  calls={}\n",
                    stat.calls
                ));
            }
        }
        out
    }
}

fn state() -> &'static Mutex<ProfileState> {
    static STATE: OnceLock<Mutex<ProfileState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ProfileState::default()))
}

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("CODEMAP_PROFILE").is_some_and(|val| {
            let s = val.to_string_lossy();
            !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false")
        })
    })
}

pub(crate) fn reset() {
    if !enabled() {
        return;
    }
    if let Ok(mut guard) = state().lock() {
        guard.reset();
    }
}

pub(crate) struct ScopeGuard(Option<(&'static str, Instant)>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        if let Some((name, start)) = self.0.take() {
            record(name, start.elapsed().as_nanos(), 0);
        }
    }
}

pub(crate) fn scope(name: &'static str) -> ScopeGuard {
    ScopeGuard(enabled().then(|| (name, Instant::now())))
}

pub(crate) fn record(name: &'static str, nanos: u128, bytes: u64) {
    if !enabled() {
        return;
    }
    if let Ok(mut guard) = state().lock() {
        guard.record(name, nanos, bytes);
    }
}

pub(crate) fn dump_to_stderr() {
    if !enabled() {
        return;
    }
    let report = {
        let Ok(guard) = state().lock() else {
            return;
        };
        let total_nanos = guard.started.map_or(0, |s| s.elapsed().as_nanos());
        guard.format_report(total_nanos)
    };
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(report.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_and_formats_report() {
        let mut s = ProfileState::default();
        s.reset();
        s.record("alpha", 2_000_000, 0);
        s.record("alpha", 3_000_000, 0);
        s.record("beta", 15_000_000, 2048);

        let report = s.format_report(20_000_000);
        assert!(report.contains("[codemap-profile] total=20.00ms"));
        let beta_pos = report.find("beta").expect("beta present");
        let alpha_pos = report.find("alpha").expect("alpha present");
        assert!(beta_pos < alpha_pos, "stages must be sorted by nanos descending");
        assert!(report.contains("calls=1"));
        assert!(report.contains("bytes=2.0KB"));
        assert!(report.contains("calls=2"));
        assert!(report.contains("25.0%"));
        assert!(report.contains("75.0%"));
    }

    #[test]
    fn reset_clears_previous_entries() {
        let mut s = ProfileState::default();
        s.record("old", 1_000_000, 512);
        s.reset();
        assert!(s.entries.is_empty());
        assert!(s.started.is_some());
    }
}
