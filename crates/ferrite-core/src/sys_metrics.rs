// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Cross-platform process CPU, RAM, and GPU VRAM telemetry sampler.
//! Zero external crate dependencies — works on Linux, Android, Windows, macOS, iOS, and tvOS.

use std::time::Instant;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SystemMetrics {
    /// Process CPU usage percentage (0..100*cores).
    pub cpu_percent: f32,
    /// Process resident memory (RSS / Working Set) in MiB.
    pub memory_mb: f64,
    /// GPU video memory usage in MiB when exposed by the OS/driver.
    pub vram_mb: Option<f64>,
}

/// Stateful sampler that tracks CPU time deltas across periodic UI ticks.
#[derive(Debug, Default)]
pub struct SystemMetricsSampler {
    last_wall: Option<Instant>,
    last_cpu_secs: Option<f64>,
    last_metrics: SystemMetrics,
}

impl SystemMetricsSampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Samples current process CPU %, resident RAM (MiB), and VRAM (MiB, if available).
    /// Calls closer than 150ms reuse the last computed CPU % to avoid noisy spikes.
    pub fn sample(&mut self) -> SystemMetrics {
        let now = Instant::now();
        let cpu_now = read_process_cpu_secs();
        let memory_mb = read_process_memory_mb();
        let vram_mb = read_process_or_gpu_vram_mb();

        let mut cpu_percent = self.last_metrics.cpu_percent;
        match (self.last_wall, self.last_cpu_secs, cpu_now) {
            (Some(prev_wall), Some(prev_cpu), Some(cur_cpu)) => {
                let dt = now.duration_since(prev_wall).as_secs_f64();
                if dt >= 0.15 {
                    let d_cpu = (cur_cpu - prev_cpu).max(0.0);
                    cpu_percent = ((d_cpu / dt) * 100.0).clamp(0.0, 3200.0) as f32;
                    self.last_wall = Some(now);
                    self.last_cpu_secs = Some(cur_cpu);
                }
            }
            (_, _, Some(cur_cpu)) => {
                self.last_wall = Some(now);
                self.last_cpu_secs = Some(cur_cpu);
                cpu_percent = 0.0;
            }
            _ => {}
        }

        let metrics = SystemMetrics {
            cpu_percent,
            memory_mb,
            vram_mb,
        };
        self.last_metrics = metrics;
        metrics
    }
}

/// Normalizes a subtitle text color string into `#RRGGBB` uppercase hex.
pub fn normalize_subtitle_color(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "white" => return "#FFFFFF".to_string(),
        "yellow" => return "#FFE042".to_string(),
        "cyan" => return "#66E8FF".to_string(),
        "green" => return "#7DFF8C".to_string(),
        "magenta" | "pink" => return "#FF85E8".to_string(),
        "orange" | "amber" => return "#FFAD42".to_string(),
        _ => {}
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return format!("#{}", hex.to_ascii_uppercase());
    }
    "#FFFFFF".to_string()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_process_cpu_secs() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let rparen = stat.rfind(')')?;
    let rest = stat.get(rparen + 2..)?;
    let mut fields = rest.split_whitespace();
    // After ')': field 0 = state (3), ..., field 11 = utime (14), field 12 = stime (15).
    let utime: u64 = fields.nth(11)?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    let ticks = clock_ticks_per_sec().max(1.0);
    Some((utime + stime) as f64 / ticks)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn clock_ticks_per_sec() -> f64 {
    extern "C" {
        fn sysconf(name: std::ffi::c_int) -> std::ffi::c_long;
    }
    // _SC_CLK_TCK is 2 on Linux/Android across x86_64, aarch64, arm, riscv.
    const SC_CLK_TCK: std::ffi::c_int = 2;
    let v = unsafe { sysconf(SC_CLK_TCK) };
    if v > 0 {
        v as f64
    } else {
        100.0
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_process_memory_mb() -> f64 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kb_str) = rest.split_whitespace().next() {
                    if let Ok(kb) = kb_str.parse::<f64>() {
                        return kb / 1024.0;
                    }
                }
            }
        }
    }
    0.0
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_process_or_gpu_vram_mb() -> Option<f64> {
    // 1. Try per-process DRM fdinfo (`drm-memory-vram:` or `drm-resident-vram:`) when available.
    if let Ok(entries) = std::fs::read_dir("/proc/self/fdinfo") {
        let mut total_kib = 0.0_f64;
        let mut found = false;
        for entry in entries.flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                for line in text.lines() {
                    let val = line
                        .strip_prefix("drm-memory-vram:")
                        .or_else(|| line.strip_prefix("drm-resident-vram:"));
                    if let Some(rest) = val {
                        let mut parts = rest.split_whitespace();
                        if let Some(num_str) = parts.next() {
                            if let Ok(num) = num_str.parse::<f64>() {
                                let unit = parts.next().unwrap_or("KiB");
                                let kib = match unit {
                                    "MiB" | "MB" => num * 1024.0,
                                    "GiB" | "GB" => num * 1024.0 * 1024.0,
                                    "B" => num / 1024.0,
                                    _ => num,
                                };
                                total_kib += kib;
                                found = true;
                            }
                        }
                    }
                }
            }
        }
        if found && total_kib > 0.0 {
            return Some(total_kib / 1024.0);
        }
    }

    // 2. Fallback: DRM card VRAM counter (`/sys/class/drm/card*/device/mem_info_vram_used`).
    if let Ok(cards) = std::fs::read_dir("/sys/class/drm") {
        let mut total_bytes: u64 = 0;
        let mut found = false;
        for card in cards.flatten() {
            let name = card.file_name();
            let s = name.to_string_lossy();
            if !s.starts_with("card") || s.contains('-') {
                continue;
            }
            let p = card.path().join("device/mem_info_vram_used");
            if let Ok(raw) = std::fs::read_to_string(p) {
                if let Ok(bytes) = raw.trim().parse::<u64>() {
                    total_bytes = total_bytes.saturating_add(bytes);
                    found = true;
                }
            }
        }
        if found {
            return Some(total_bytes as f64 / (1024.0 * 1024.0));
        }
    }
    None
}

#[cfg(target_os = "windows")]
mod win_metrics {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct ProcessMemoryCounters {
        pub cb: u32,
        pub page_fault_count: u32,
        pub peak_working_set_size: usize,
        pub working_set_size: usize,
        pub quota_peak_paged_pool_usage: usize,
        pub quota_paged_pool_usage: usize,
        pub quota_peak_non_paged_pool_usage: usize,
        pub quota_non_paged_pool_usage: usize,
        pub pagefile_usage: usize,
        pub peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn GetModuleHandleA(lp_module_name: *const u8) -> *mut c_void;
        pub fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
        pub fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }

    pub fn ft_to_secs(ft: FileTime) -> f64 {
        let ticks = ((ft.high as u64) << 32) | (ft.low as u64);
        // 100-nanosecond intervals -> seconds
        ticks as f64 * 1e-7
    }
}

#[cfg(target_os = "windows")]
fn read_process_cpu_secs() -> Option<f64> {
    let mut create = win_metrics::FileTime::default();
    let mut exit = win_metrics::FileTime::default();
    let mut kernel = win_metrics::FileTime::default();
    let mut user = win_metrics::FileTime::default();
    let ok = unsafe {
        let h = win_metrics::GetCurrentProcess();
        win_metrics::GetProcessTimes(h, &mut create, &mut exit, &mut kernel, &mut user)
    };
    if ok != 0 {
        Some(win_metrics::ft_to_secs(kernel) + win_metrics::ft_to_secs(user))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn read_process_memory_mb() -> f64 {
    type K32MemFn = unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *mut win_metrics::ProcessMemoryCounters,
        u32,
    ) -> i32;
    let mut pmc = win_metrics::ProcessMemoryCounters::default();
    pmc.cb = std::mem::size_of::<win_metrics::ProcessMemoryCounters>() as u32;
    let ok = unsafe {
        let k32 = win_metrics::GetModuleHandleA(b"kernel32.dll\0".as_ptr());
        if k32.is_null() {
            0
        } else {
            let proc_addr = win_metrics::GetProcAddress(k32, b"K32GetProcessMemoryInfo\0".as_ptr());
            if proc_addr.is_null() {
                0
            } else {
                let func: K32MemFn = std::mem::transmute(proc_addr);
                func(win_metrics::GetCurrentProcess(), &mut pmc, pmc.cb)
            }
        }
    };
    if ok != 0 {
        pmc.working_set_size as f64 / (1024.0 * 1024.0)
    } else {
        0.0
    }
}

#[cfg(target_os = "windows")]
fn read_process_or_gpu_vram_mb() -> Option<f64> {
    None
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn read_process_cpu_secs() -> Option<f64> {
    #[repr(C)]
    #[derive(Default)]
    struct TimeVal {
        tv_sec: isize,
        tv_usec: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct RUsage {
        ru_utime: TimeVal,
        ru_stime: TimeVal,
        _rest: [isize; 14],
    }
    extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }
    let mut ru = RUsage::default();
    if unsafe { getrusage(0, &mut ru) } == 0 {
        let u = ru.ru_utime.tv_sec as f64 + ru.ru_utime.tv_usec as f64 * 1e-6;
        let s = ru.ru_stime.tv_sec as f64 + ru.ru_stime.tv_usec as f64 * 1e-6;
        Some(u + s)
    } else {
        None
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn read_process_memory_mb() -> f64 {
    0.0
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn read_process_or_gpu_vram_mb() -> Option<f64> {
    None
}

#[cfg(not(any(unix, target_os = "windows")))]
fn read_process_cpu_secs() -> Option<f64> {
    None
}

#[cfg(not(any(unix, target_os = "windows")))]
fn read_process_memory_mb() -> f64 {
    0.0
}

#[cfg(not(any(unix, target_os = "windows")))]
fn read_process_or_gpu_vram_mb() -> Option<f64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_reports_non_negative_metrics_and_normalizes_colors() {
        let mut sampler = SystemMetricsSampler::new();
        let m1 = sampler.sample();
        assert!(m1.cpu_percent >= 0.0);
        assert!(m1.memory_mb >= 0.0);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        assert!(m1.memory_mb > 0.1, "expected positive process RSS/WorkingSet");

        assert_eq!(normalize_subtitle_color("yellow"), "#FFE042");
        assert_eq!(normalize_subtitle_color("#00ffcc"), "#00FFCC");
        assert_eq!(normalize_subtitle_color("invalid"), "#FFFFFF");
    }
}
