// Kernel-accurate process, CPU and per-core sampler.
//
// Every metric is read directly from Linux virtual files, never by spawning an
// external process:
//
// - `/proc/self/status` supplies `VmRSS` and `VmHWM` in kilobytes.
// - `/proc/self/stat` supplies the process `utime + stime` tick counters, which
//   are divided by the wall-clock delta and `_SC_CLK_TCK` to obtain CPU %.
// - `/proc/stat` supplies per-core `total` and `idle` counters for the exact
//   utilization percentage of each logical core.
// - `/sys/devices/system/cpu/cpuN/cpufreq/scaling_cur_freq` supplies the live
//   clock in kHz, with `/proc/cpuinfo` as a fallback.
//
// The dataset inventory streams every `.db` / `.jsonl` / `.json` record file
// through a `BufReader` and reads its byte weight from `fs::metadata`, so a
// large usage database is never loaded into RAM.
use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Kernel sampling cadence.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
/// Number of samples kept by the RAM and CPU history ring buffers.
const HISTORY_LEN: usize = 120;
/// Dataset inventory cadence; databases grow slowly and are counted off-frame.
const DATASET_INTERVAL: Duration = Duration::from_secs(2);
/// Linux default when `_SC_CLK_TCK` cannot be resolved.
const CLK_TCK_FALLBACK: f64 = 100.0;
/// File extensions treated as dataset records.
const DATASET_EXTENSIONS: [&str; 3] = ["db", "jsonl", "json"];

#[cfg(unix)]
extern "C" {
    /// POSIX `sysconf`; `_SC_CLK_TCK` is 2 on Linux glibc and bionic.
    fn sysconf(name: i32) -> i64;
}

/// Live load and clock of one logical core.
#[derive(Clone, Copy, Debug, Default)]
pub struct CoreMetric {
    /// Logical core index (`cpu0` is `0`).
    pub id: usize,
    /// Exact utilization over the last sampling window, in percent.
    pub load_pct: f32,
    /// Current core clock in MHz.
    pub freq_mhz: f32,
}

/// One dataset record file discovered on disk.
#[derive(Clone, Debug, Default)]
pub struct DatasetFile {
    /// Scope-qualified label such as `project/code_history.db`.
    pub label: String,
    /// Absolute path used by tooltips.
    pub path: String,
    /// Streamed line count.
    pub lines: u64,
    /// Byte weight from `fs::metadata`.
    pub bytes: u64,
}

/// Kernel-backed system monitor shared by NodBar, the debug HUD and Statistics.
pub struct SystemMonitor {
    pid: u32,
    clock_ticks: f64,
    last_sample: Option<Instant>,
    /// Last `(utime + stime)` tick count and the instant it was read.
    process_mark: Option<(u64, Instant)>,
    rss_bytes: u64,
    peak_bytes: u64,
    cpu_pct: f32,
    ram_history: VecDeque<u64>,
    cpu_history: VecDeque<f32>,
    cores: Vec<CoreMetric>,
    /// Previous `(total, idle)` counters per logical core.
    core_marks: Vec<(u64, u64)>,
    datasets: Vec<DatasetFile>,
    dataset_bytes: u64,
    dataset_lines: u64,
    project_root: Option<PathBuf>,
    last_dataset_scan: Option<Instant>,
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMonitor {
    /// Builds an unsampled monitor; the next `tick` records the first sample.
    pub fn new() -> Self {
        Self {
            pid: std::process::id(),
            clock_ticks: clock_ticks(),
            last_sample: None,
            process_mark: None,
            rss_bytes: 0,
            peak_bytes: 0,
            cpu_pct: 0.0,
            ram_history: VecDeque::with_capacity(HISTORY_LEN),
            cpu_history: VecDeque::with_capacity(HISTORY_LEN),
            cores: Vec::new(),
            core_marks: Vec::new(),
            datasets: Vec::new(),
            dataset_bytes: 0,
            dataset_lines: 0,
            project_root: None,
            last_dataset_scan: None,
        }
    }

    /// Points the dataset inventory at the active project root.
    pub fn set_project_root(&mut self, root: &Path) {
        self.project_root = Some(root.to_path_buf());
        self.last_dataset_scan = None;
    }

    /// Advances the sampler; a frame that arrives early does no filesystem work.
    pub fn tick(&mut self) {
        let now = Instant::now();
        let sample_due = self
            .last_sample
            .map(|last| now.duration_since(last) >= SAMPLE_INTERVAL)
            .unwrap_or(true);
        if sample_due {
            self.last_sample = Some(now);
            self.sample_process(now);
            self.sample_cores();
        }
        let scan_due = self
            .last_dataset_scan
            .map(|last| now.duration_since(last) >= DATASET_INTERVAL)
            .unwrap_or(true);
        if scan_due {
            self.last_dataset_scan = Some(now);
            self.scan_datasets();
        }
    }

    /// Process id rendered by the HUD and the system card.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Resident set size in bytes (`VmRSS`).
    pub fn rss_bytes(&self) -> u64 {
        self.rss_bytes
    }

    /// Peak resident set size in bytes (`VmHWM`).
    pub fn peak_bytes(&self) -> u64 {
        self.peak_bytes
    }

    /// Process CPU utilization over the last sampling window.
    pub fn cpu_pct(&self) -> f32 {
        self.cpu_pct
    }

    /// SAMPLES ring of resident memory in bytes.
    pub fn ram_history(&self) -> &VecDeque<u64> {
        &self.ram_history
    }

    /// Ring of total process CPU utilization in percent.
    pub fn cpu_history(&self) -> &VecDeque<f32> {
        &self.cpu_history
    }

    /// Per-core load and frequency, ordered by core index.
    pub fn cores(&self) -> &[CoreMetric] {
        &self.cores
    }

    /// Every discovered dataset record file.
    pub fn datasets(&self) -> &[DatasetFile] {
        &self.datasets
    }

    /// Combined byte weight of every dataset record file.
    pub fn dataset_bytes(&self) -> u64 {
        self.dataset_bytes
    }

    /// Combined streamed line count of every dataset record file.
    pub fn dataset_lines(&self) -> u64 {
        self.dataset_lines
    }

    /// Reads `VmRSS` / `VmHWM` and the process CPU tick delta.
    fn sample_process(&mut self, now: Instant) {
        let mut rss = 0u64;
        let mut peak = 0u64;
        if let Ok(text) = fs::read_to_string("/proc/self/status") {
            rss = status_kb(&text, "VmRSS:").unwrap_or(0).saturating_mul(1024);
            peak = status_kb(&text, "VmHWM:").unwrap_or(0).saturating_mul(1024);
        }
        self.rss_bytes = rss;
        self.peak_bytes = peak.max(rss);
        push_sample(&mut self.ram_history, rss);
        push_sample(&mut self.cpu_history, self.cpu_pct);

        if let Some(ticks) = process_cpu_ticks() {
            if let Some((previous, at)) = self.process_mark {
                let seconds = now.duration_since(at).as_secs_f64();
                if seconds > 0.001 && ticks >= previous {
                    let delta = ticks.saturating_sub(previous) as f64;
                    let pct = delta / self.clock_ticks / seconds * 100.0;
                    self.cpu_pct = pct.max(0.0) as f32;
                    if let Some(last) = self.cpu_history.back_mut() {
                        *last = self.cpu_pct;
                    }
                }
            }
            self.process_mark = Some((ticks, now));
        }
    }

    /// Parses `/proc/stat` and refreshes every core load and clock.
    fn sample_cores(&mut self) {
        let Ok(text) = fs::read_to_string("/proc/stat") else {
            return;
        };
        let mut totals: Vec<(u64, u64)> = Vec::new();
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("cpu") else {
                continue;
            };
            // The aggregate line is `cpu ` while cores are `cpu0`, `cpu1`, ...
            if rest.starts_with(' ') {
                continue;
            }
            let mut fields = rest.split_whitespace();
            let Some(id) = fields
                .next()
                .and_then(|value| value.parse::<usize>().ok())
            else {
                continue;
            };
            let values: Vec<u64> = fields
                .take(8)
                .filter_map(|value| value.parse::<u64>().ok())
                .collect();
            if values.len() < 4 {
                continue;
            }
            let total: u64 = values.iter().sum();
            let idle = values[3].saturating_add(values.get(4).copied().unwrap_or(0));
            while totals.len() <= id {
                totals.push((0, 0));
            }
            totals[id] = (total, idle);
        }
        if totals.is_empty() {
            return;
        }

        let mut fallback: Option<Vec<f32>> = None;
        let mut cores = Vec::with_capacity(totals.len());
        for (id, &(total, idle)) in totals.iter().enumerate() {
            let load_pct = load_pct(self.core_marks.get(id).copied(), (total, idle));
            let freq_mhz = read_core_freq(id).unwrap_or_else(|| {
                let table = fallback.get_or_insert_with(read_cpuinfo_freqs);
                table.get(id).copied().unwrap_or(0.0)
            });
            cores.push(CoreMetric {
                id,
                load_pct,
                freq_mhz,
            });
        }
        self.core_marks = totals;
        self.cores = cores;
    }

    /// Rebuilds the dataset inventory from the project and global databases.
    fn scan_datasets(&mut self) {
        let mut files = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        if let Some(root) = self.project_root.clone() {
            collect_datasets(&root.join(".nodcode").join("db"), "project", &mut files, &mut seen);
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            collect_datasets(
                &home.join(".nodcode").join("db"),
                "global",
                &mut files,
                &mut seen,
            );
        }
        files.sort_by(|a, b| a.label.cmp(&b.label));
        self.dataset_bytes = files.iter().map(|file| file.bytes).sum();
        self.dataset_lines = files.iter().map(|file| file.lines).sum();
        self.datasets = files;
    }
}

/// Appends one value while keeping the ring at `HISTORY_LEN` samples.
fn push_sample<T>(ring: &mut VecDeque<T>, value: T) {
    if ring.len() == HISTORY_LEN {
        ring.pop_front();
    }
    ring.push_back(value);
}

/// Reads one `kB` field such as `VmRSS:` from `/proc/self/status`.
fn status_kb(text: &str, key: &str) -> Option<u64> {
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        return rest
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<u64>().ok());
    }
    None
}

/// Exact process CPU ticks (`utime + stime`) from `/proc/self/stat`.
fn process_cpu_ticks() -> Option<u64> {
    let text = fs::read_to_string("/proc/self/stat").ok()?;
    // The command name is parenthesized and may contain spaces; fields resume
    // after the last closing parenthesis.
    let close = text.rfind(')')?;
    let fields: Vec<&str> = text[close + 1..].split_whitespace().collect();
    // `state` is field 3, so `utime` (14) and `stime` (15) are offsets 11/12.
    let utime = fields.get(11)?.parse::<u64>().ok()?;
    let stime = fields.get(12)?.parse::<u64>().ok()?;
    Some(utime.saturating_add(stime))
}

/// Utilization percentage between two `(total, idle)` counter samples.
fn load_pct(previous: Option<(u64, u64)>, current: (u64, u64)) -> f32 {
    let Some((prev_total, prev_idle)) = previous else {
        return 0.0;
    };
    let total = current.0.saturating_sub(prev_total);
    if total == 0 {
        return 0.0;
    }
    let idle = current.1.saturating_sub(prev_idle).min(total);
    ((total - idle) as f32 / total as f32 * 100.0).clamp(0.0, 100.0)
}

/// Live core clock from cpufreq sysfs, in MHz.
fn read_core_freq(id: usize) -> Option<f32> {
    let path = format!("/sys/devices/system/cpu/cpu{id}/cpufreq/scaling_cur_freq");
    let text = fs::read_to_string(path).ok()?;
    let khz = text.trim().parse::<f64>().ok()?;
    let mhz = (khz / 1000.0) as f32;
    (mhz > 0.0).then_some(mhz)
}

/// Fallback core clocks parsed from `/proc/cpuinfo` `cpu MHz` lines.
fn read_cpuinfo_freqs() -> Vec<f32> {
    let Ok(text) = fs::read_to_string("/proc/cpuinfo") else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("cpu MHz")?;
            let (_, value) = rest.split_once(':')?;
            value.trim().parse::<f32>().ok()
        })
        .collect()
}

/// Resolves `_SC_CLK_TCK`, falling back to the Linux default of 100 Hz.
fn clock_ticks() -> f64 {
    #[cfg(unix)]
    {
        // `_SC_CLK_TCK` is 2 on Linux glibc and Android bionic.
        let value = unsafe { sysconf(2) };
        if value > 0 {
            return value as f64;
        }
    }
    CLK_TCK_FALLBACK
}

/// Collects dataset record files from one database directory.
fn collect_datasets(
    directory: &Path,
    scope: &str,
    files: &mut Vec<DatasetFile>,
    seen: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| {
                    let lower = extension.to_ascii_lowercase();
                    DATASET_EXTENSIONS.contains(&lower.as_str())
                })
                .unwrap_or(false)
        })
        .collect();
    paths.sort();
    for path in paths {
        if seen.iter().any(|known| known == &path) {
            continue;
        }
        let Some(bytes) = fs::metadata(&path).ok().map(|meta| meta.len()) else {
            continue;
        };
        let Some(lines) = stream_line_count(&path) else {
            continue;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        seen.push(path.clone());
        files.push(DatasetFile {
            label: format!("{scope}/{name}"),
            path: path.display().to_string(),
            lines,
            bytes,
        });
    }
}

/// Counts newline-terminated records without loading the file into RAM.
fn stream_line_count(path: &Path) -> Option<u64> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buffer = Vec::with_capacity(16 * 1024);
    let mut lines = 0u64;
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) => break,
            Ok(_) => lines = lines.saturating_add(1),
            Err(_) => return None,
        }
    }
    Some(lines)
}
