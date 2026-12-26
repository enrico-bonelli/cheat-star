//! Timing snapshots contain only aggregate measurements, never script inputs.
use super::*;
use std::{
    collections::VecDeque,
    fmt::Write as _,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CpuSplit {
    pub user: Duration,
    pub kernel: Duration,
}

impl CpuSplit {
    #[cfg(target_os = "linux")]
    fn now() -> Option<Self> {
        use nix::sys::{
            resource::{UsageWho, getrusage},
            time::TimeValLike,
        };
        let usage = getrusage(UsageWho::RUSAGE_THREAD).ok()?;
        Some(Self {
            user: Duration::from_micros(usage.user_time().num_microseconds().try_into().ok()?),
            kernel: Duration::from_micros(usage.system_time().num_microseconds().try_into().ok()?),
        })
    }

    fn checked_sub(self, start: Self) -> Option<Self> {
        Some(Self {
            user: self.user.checked_sub(start.user)?,
            kernel: self.kernel.checked_sub(start.kernel)?,
        })
    }
}

// Read the high-resolution per-thread clock first. On some Linux kernels
// getrusage alone returns stale counters between scheduler ticks. The split
// is sampled independently and may round to zero for sub-microsecond calls.
#[derive(Clone, Copy, Debug)]
pub(super) struct ThreadCpu {
    pub total: Duration,
    pub split: Option<CpuSplit>,
}

impl ThreadCpu {
    pub fn now() -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            use rustix::time::{ClockId, DynamicClockId, clock_gettime_dynamic};
            let total = clock_gettime_dynamic(DynamicClockId::Known(ClockId::ThreadCPUTime))
                .ok()?
                .try_into()
                .ok()?;
            Some(Self {
                total,
                split: CpuSplit::now(),
            })
        }
        #[cfg(not(target_os = "linux"))]
        None
    }

    pub fn elapsed(self) -> Option<Self> {
        let end = Self::now()?;
        Some(Self {
            total: end.total.checked_sub(self.total)?,
            split: end
                .split
                .zip(self.split)
                .and_then(|(end, start)| end.checked_sub(start)),
        })
    }

    fn accumulate(self, other: Self) -> Self {
        Self {
            total: self.total + other.total,
            split: self.split.zip(other.split).map(|(a, b)| CpuSplit {
                user: a.user + b.user,
                kernel: a.kernel + b.kernel,
            }),
        }
    }
}

pub(super) fn ms(value: Duration) -> f64 {
    value.as_secs_f64() * 1000.0
}

#[derive(Debug, Serialize)]
pub struct NativeApiProfile {
    pub name: &'static str,
    pub calls: u64,
    pub total_ms: f64,
    pub max_ms: f64,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub approximate_percentiles: bool,
    pub cpu_ms: Option<f64>,
    pub cpu_user_ms: Option<f64>,
    pub cpu_kernel_ms: Option<f64>,
    /// Inclusive fraction of execution wall time, expressed as a percentage.
    pub wall_percent: f64,
}

#[derive(Debug, Serialize)]
pub struct LuaProfile {
    pub phase: String,
    pub outcome: &'static str,
    pub elapsed_ms: f64,
    pub timeout_ms: f64,
    pub preparation_ms: f64,
    pub execution_wall_ms: f64,
    pub execution_cpu_ms: Option<f64>,
    pub execution_cpu_user_ms: Option<f64>,
    pub execution_cpu_kernel_ms: Option<f64>,
    pub ui_wait_ms: f64,
    /// Memory searches, as far as they did not count towards the time limit.
    pub search_ms: f64,
    pub sleep_ms: f64,
    pub sleep_calls: u64,
    pub estimated_instructions: u32,
    pub apis: Vec<NativeApiProfile>,
}

impl LuaProfile {
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    pub(super) fn append_to(&self, message: &mut String) {
        if self.apis.is_empty() {
            return;
        }
        message.push_str("\nNative APIs (calls | total ms | max ms)");
        for row in &self.apis {
            write!(
                message,
                "\n{} | {} | {:.3} | {:.3}",
                row.name, row.calls, row.total_ms, row.max_ms
            )
            .unwrap();
            let approx = if row.approximate_percentiles { "~" } else { "" };
            write!(
                message,
                "\n  μ {:.6} ms · {:.2}%",
                row.mean_ms, row.wall_percent
            )
            .unwrap();
            match (row.cpu_ms, row.cpu_user_ms, row.cpu_kernel_ms) {
                (Some(total), Some(user), Some(kernel)) => write!(
                    message,
                    "\n  CPU {total:.4} ms · CPU user {user:.3} ms · CPU kernel {kernel:.3} ms"
                )
                .unwrap(),
                (Some(total), _, _) => write!(message, "\n  CPU {total:.4} ms").unwrap(),
                _ => message.push_str("\n  CPU —"),
            }
            write!(
                message,
                "\n  {approx}P50/P95/P99 {:.6} / {:.6} / {:.6} ms",
                row.p50_ms, row.p95_ms, row.p99_ms
            )
            .unwrap();
        }
    }
}

const COMMAND_HISTORY: usize = 20;

/// Session-scoped snapshots, newest first. Frequent timer ticks keep only their
/// latest success and latest failure, separately from the command history.
#[derive(Clone, Default)]
pub struct LuaProfiles(Arc<Mutex<VecDeque<Arc<LuaProfile>>>>);

impl LuaProfiles {
    pub fn snapshots(&self) -> Vec<Arc<LuaProfile>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    pub(super) fn push(&self, profile: LuaProfile) -> Arc<LuaProfile> {
        let profile = Arc::new(profile);
        let mut history = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if profile.phase == "timers" {
            history.retain(|p| {
                p.phase != "timers" || (p.outcome == "ok") != (profile.outcome == "ok")
            });
        } else if let Some((index, _)) = history
            .iter()
            .enumerate()
            .filter(|(_, p)| p.phase != "timers")
            .nth(COMMAND_HISTORY - 1)
        {
            history.remove(index);
        }
        history.push_front(profile.clone());
        profile
    }
}

// Use exact nearest ranks up to the threshold. On large workloads, merge
// adjacent nanosecond values into buckets with 8 significant bits (<0.8%
// relative error). The number of buckets is bounded independently of calls.
const EXACT: usize = 16_384;
#[derive(Default)]
struct Latencies {
    exact: Vec<u64>,
    buckets: BTreeMap<u64, u64>,
}

impl Latencies {
    fn record(&mut self, elapsed: Duration) {
        let ns = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        if self.buckets.is_empty() {
            if self.exact.len() < EXACT {
                self.exact.push(ns);
                return;
            }
            for sample in std::mem::take(&mut self.exact) {
                self.bucket(sample);
            }
        }
        self.bucket(ns);
    }

    fn bucket(&mut self, ns: u64) {
        let shift = ns.max(1).ilog2().saturating_sub(7);
        *self.buckets.entry((ns >> shift) << shift).or_default() += 1;
    }

    fn percentiles(&mut self, calls: u64) -> [f64; 3] {
        self.exact.sort_unstable();
        [50, 95, 99].map(|p| {
            let rank = (calls * p).div_ceil(100);
            let ns = if self.buckets.is_empty() {
                self.exact[rank as usize - 1]
            } else {
                let mut count = 0;
                *self
                    .buckets
                    .iter()
                    .find(|&(_, n)| {
                        count += n;
                        count >= rank
                    })
                    .expect("rank within recorded calls")
                    .0
            };
            ns as f64 / 1e6
        })
    }
}

#[derive(Default)]
struct Stats {
    calls: u64,
    total: Duration,
    max: Duration,
    cpu: Option<ThreadCpu>,
    latencies: Latencies,
}

impl Stats {
    fn record(&mut self, elapsed: Duration, cpu: Option<ThreadCpu>) {
        self.calls += 1;
        self.total += elapsed;
        self.max = self.max.max(elapsed);
        self.latencies.record(elapsed);
        // A missing component invalidates that aggregate for the whole API.
        self.cpu = if self.calls == 1 {
            cpu
        } else {
            self.cpu.zip(cpu).map(|(a, b)| a.accumulate(b))
        };
    }

    fn snapshot(&mut self, name: &'static str, wall: Duration) -> NativeApiProfile {
        let [p50_ms, p95_ms, p99_ms] = self.latencies.percentiles(self.calls);
        let split = self.cpu.and_then(|c| c.split);
        NativeApiProfile {
            name,
            calls: self.calls,
            total_ms: ms(self.total),
            max_ms: ms(self.max),
            mean_ms: ms(self.total) / self.calls as f64,
            p50_ms,
            p95_ms,
            p99_ms,
            approximate_percentiles: !self.latencies.buckets.is_empty(),
            cpu_ms: self.cpu.map(|c| ms(c.total)),
            cpu_user_ms: split.map(|c| ms(c.user)),
            cpu_kernel_ms: split.map(|c| ms(c.kernel)),
            wall_percent: if wall.is_zero() {
                0.0
            } else {
                100.0 * ms(self.total) / ms(wall)
            },
        }
    }
}

#[derive(Default)]
pub(super) struct NativeProfile {
    slots: RefCell<BTreeMap<&'static str, Rc<RefCell<Stats>>>>,
}

impl NativeProfile {
    pub fn reset(&self) {
        for slot in self.slots.borrow().values() {
            if slot.borrow().calls > 0 {
                *slot.borrow_mut() = Stats::default();
            }
        }
    }

    pub fn rows(&self, wall: Duration) -> Vec<NativeApiProfile> {
        let mut rows: Vec<_> = self
            .slots
            .borrow()
            .iter()
            .filter_map(|(&name, slot)| {
                let mut stats = slot.borrow_mut();
                (stats.calls > 0).then(|| stats.snapshot(name, wall))
            })
            .collect();
        rows.sort_unstable_by(|a, b| b.total_ms.total_cmp(&a.total_ms).then(a.name.cmp(b.name)));
        rows
    }
}

pub(super) struct HostApi<'a, 'scope, 'env> {
    pub host: &'a mlua::Table,
    pub scope: &'scope mlua::Scope<'scope, 'env>,
    pub profile: Option<&'a NativeProfile>,
}

impl<'scope> HostApi<'_, 'scope, '_> {
    // Wrap the typed Rust body, not the Lua function. No extra Lua stack
    // frames, hook instructions or conversions of arguments and results.
    pub fn bind<A, R, F>(&self, name: &'static str, callback: F) -> mlua::Result<()>
    where
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
        F: Fn(&Lua, A) -> mlua::Result<R> + 'scope,
    {
        let function = if let Some(profile) = self.profile {
            let slot = profile.slots.borrow_mut().entry(name).or_default().clone();
            self.scope.create_function(move |lua, args| {
                let start = Instant::now();
                let cpu = ThreadCpu::now();
                let result = callback(lua, args);
                let cpu = cpu.and_then(ThreadCpu::elapsed);
                let elapsed = start.elapsed();
                // Borrow only after returning so reentrant calls work.
                slot.borrow_mut().record(elapsed, cpu);
                result
            })?
        } else {
            self.scope.create_function(callback)?
        };
        self.host.set(name, function)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_orders_by_total_and_skips_unused_calls() {
        let p = NativeProfile::default();
        for (name, durations) in [
            ("alpha", &[400u64][..]),
            ("beta", &[250, 300]),
            ("unused", &[]),
        ] {
            let mut stats = Stats::default();
            for us in durations {
                stats.record(
                    Duration::from_micros(*us),
                    Some(ThreadCpu {
                        total: Duration::from_micros(20),
                        split: Some(CpuSplit {
                            user: Duration::from_micros(12),
                            kernel: Duration::from_micros(8),
                        }),
                    }),
                );
            }
            p.slots
                .borrow_mut()
                .insert(name, Rc::new(RefCell::new(stats)));
        }
        let rows = p.rows(Duration::from_millis(1));
        assert_eq!(rows.len(), 2);
        let row = &rows[0];
        assert_eq!((row.name, row.calls), ("beta", 2));
        assert!((row.mean_ms - 0.275).abs() < 1e-8);
        assert!((row.wall_percent - 55.0).abs() < 1e-8);
        assert_eq!(row.cpu_ms, Some(0.04));
        assert_eq!(row.cpu_user_ms, Some(0.024));
        assert_eq!(row.cpu_kernel_ms, Some(0.016));
        assert_eq!([row.p50_ms, row.p95_ms, row.p99_ms], [0.25, 0.30, 0.30]);
        p.reset();
        assert!(p.rows(Duration::ZERO).is_empty());
    }

    #[test]
    fn cpu_deltas_cross_seconds_and_missing_samples_do_not_look_like_zero() {
        let start = CpuSplit {
            user: Duration::from_micros(999_999),
            kernel: Duration::from_micros(42),
        };
        let end = CpuSplit {
            user: Duration::from_micros(1_000_004),
            kernel: Duration::from_micros(49),
        };
        let delta = end.checked_sub(start).unwrap();
        assert_eq!(delta.user, Duration::from_micros(5));
        assert_eq!(delta.kernel, Duration::from_micros(7));
        assert_eq!(start.checked_sub(end), None);
        let mut stats = Stats::default();
        let sample = ThreadCpu {
            total: Duration::from_micros(12),
            split: Some(delta),
        };
        stats.record(Duration::from_millis(1), Some(sample));
        let incomplete = sample.accumulate(ThreadCpu {
            total: Duration::from_micros(2),
            split: None,
        });
        assert_eq!(incomplete.total, Duration::from_micros(14));
        assert!(incomplete.split.is_none());
        stats.record(Duration::from_millis(2), None);
        let row = stats.snapshot("test", Duration::from_millis(5));
        assert_eq!(row.calls, 2);
        assert_eq!(row.total_ms, 3.);
        let json = serde_json::to_value(row).unwrap();
        for key in ["cpu_ms", "cpu_user_ms", "cpu_kernel_ms"] {
            assert_eq!(json.get(key), Some(&serde_json::Value::Null));
        }
    }

    #[test]
    fn exact_ranks_and_bounded_histogram_preserve_tail_latency() {
        let mut stats = Stats::default();
        for n in (1..=100).rev() {
            stats.record(Duration::from_millis(n), None);
        }
        let row = stats.snapshot("test", Duration::from_secs(10));
        assert_eq!([row.p50_ms, row.p95_ms, row.p99_ms], [50., 95., 99.]);
        assert!(!row.approximate_percentiles);
        assert!(row.cpu_ms.is_none());
        for _ in 100..EXACT {
            stats.record(Duration::from_millis(10), None);
        }
        assert!(
            !stats
                .snapshot("test", Duration::ZERO)
                .approximate_percentiles
        );
        stats.record(Duration::from_secs(2), None);
        let row = stats.snapshot("test", Duration::ZERO);
        assert!(row.approximate_percentiles);
        assert!(stats.latencies.exact.is_empty());
        assert_eq!(stats.latencies.buckets.values().sum::<u64>(), row.calls);
        assert_eq!(row.max_ms, 2000.);
        assert_eq!(row.wall_percent, 0.);
        for percentile in [row.p50_ms, row.p95_ms, row.p99_ms] {
            assert!((9.92..=10.).contains(&percentile));
        }
    }

    #[test]
    fn nested_and_failing_calls_are_counted_without_logging_payloads() -> mlua::Result<()> {
        let lua = Lua::new();
        let host = lua.create_table()?;
        let p = NativeProfile::default();
        lua.scope(|scope| {
            let api = HostApi {
                host: &host,
                scope,
                profile: Some(&p),
            };
            api.bind("nested", |_, depth: u32| {
                if depth == 0 {
                    return Err(Error::runtime("private error text"));
                }
                host.get::<mlua::Function>("nested")?.call::<()>(depth - 1)
            })?;
            let err = host
                .get::<mlua::Function>("nested")?
                .call::<()>(2)
                .unwrap_err();
            assert!(err.to_string().contains("private error text"));
            let rows = p.rows(Duration::from_secs(1));
            assert_eq!(rows[0].calls, 3);
            let report = serde_json::to_string(&rows).unwrap();
            assert!(!report.contains("private"));
            Ok(())
        })
    }
}
