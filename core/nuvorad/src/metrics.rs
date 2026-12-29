//! Samples hardware every two seconds while keeping history in memory, so the card is not worn.
use crate::App;
use common::hw;
use common::proto::Request;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Point {
    pub time: i64,
    pub cpu: f32,
    pub memory: f32,
    pub temperature: Option<f32>,
    pub rx: f32,
    pub tx: f32,
    pub read: f32,
    pub write: f32,
    pub npu: Option<f32>,
}

pub struct Metrics {
    pub live: watch::Sender<Value>,
    pub probe: RwLock<Value>,
    /// Two-second points for ten minutes and one-minute averages for a day.
    recent: Mutex<VecDeque<Point>>,
    day: Mutex<VecDeque<Point>>,
}
impl Default for Metrics {
    fn default() -> Self {
        Metrics { live: watch::channel(Value::Null).0, probe: RwLock::new(Value::Null), recent: Default::default(), day: Default::default() }
    }
}
impl Metrics {
    pub fn latest_cpu(&self) -> Option<f32> {
        self.recent.lock().unwrap().back().map(|p| p.cpu)
    }
    pub fn history(&self, day: bool) -> Vec<Point> {
        (if day { &self.day } else { &self.recent }).lock().unwrap().iter().copied().collect()
    }
}
fn average(p: &[Point]) -> Point {
    let n = p.len().max(1) as f32;
    let mean = |f: fn(&Point) -> f32| p.iter().map(f).sum::<f32>() / n;
    let some = |f: fn(&Point) -> Option<f32>| {
        let v: Vec<f32> = p.iter().filter_map(f).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    };
    Point {
        time: p.last().map(|p| p.time).unwrap_or(0),
        cpu: mean(|p| p.cpu),
        memory: mean(|p| p.memory),
        temperature: some(|p| p.temperature),
        rx: mean(|p| p.rx),
        tx: mean(|p| p.tx),
        read: mean(|p| p.read),
        write: mean(|p| p.write),
        npu: some(|p| p.npu),
    }
}

pub async fn sampler(app: Arc<App>) {
    let m = &app.metrics;
    let (mut cpu, mut net, mut disk) = (hw::cpu_times(), hw::interfaces(), hw::disk_io());
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    let mut last = std::time::Instant::now();
    let mut n = 0u32;
    loop {
        tick.tick().await;
        // The helper is only asked while somebody is looking, or once a minute for the history.
        if m.live.receiver_count() > 0 || n % 30 == 0 {
            if let Ok(v) = crate::helper(Request::Probe).await {
                *m.probe.write().unwrap() = v;
            }
        }
        let secs = last.elapsed().as_secs_f32().max(0.1);
        last = std::time::Instant::now();
        let (c2, n2, d2) = (hw::cpu_times(), hw::interfaces(), hw::disk_io());
        let load = hw::cpu_percent(&cpu, &c2);
        let rate = |now: u64, old: u64| now.saturating_sub(old) as f32 / secs;
        let nets: Vec<Value> = n2
            .iter()
            .map(|i| {
                let o = net.iter().find(|o| o.name == i.name);
                json!({ "name": i.name, "up": i.up, "speed_mbps": i.speed_mbps,
                    "rx": o.map(|o| rate(i.rx_bytes, o.rx_bytes)), "tx": o.map(|o| rate(i.tx_bytes, o.tx_bytes)) })
            })
            .collect();
        let sum = |k: &str| nets.iter().filter_map(|n| n[k].as_f64()).sum::<f64>() as f32;
        let disks: Vec<Value> = d2
            .iter()
            .filter_map(|(name, r, w, busy)| {
                let o = disk.iter().find(|o| &o.0 == name)?;
                Some(json!({ "name": name, "read": rate(*r, o.1), "write": rate(*w, o.2), "busy": (busy.saturating_sub(o.3) as f32 / secs / 10.0).min(100.0) }))
            })
            .collect();
        let total = |k: &str| disks.iter().filter_map(|n| n[k].as_f64()).sum::<f64>() as f32;
        let mem = hw::memory();
        let temps = hw::temperatures();
        let npu = m.probe.read().unwrap()["npu_load"].as_f64().map(|x| x as f32);
        let p = Point {
            time: crate::db::now(),
            cpu: load.first().copied().unwrap_or(0.0),
            memory: if mem.total > 0 { (mem.total - mem.available) as f32 * 100.0 / mem.total as f32 } else { 0.0 },
            temperature: temps.iter().map(|t| t.celsius).reduce(f32::max),
            rx: sum("rx"),
            tx: sum("tx"),
            read: total("read"),
            write: total("write"),
            npu,
        };
        {
            let mut r = m.recent.lock().unwrap();
            r.push_back(p);
            while r.len() > 300 {
                r.pop_front();
            }
            n += 1;
            if n % 30 == 0 {
                let last: Vec<Point> = r.iter().rev().take(30).rev().copied().collect();
                let mut d = m.day.lock().unwrap();
                d.push_back(average(&last));
                while d.len() > 1440 {
                    d.pop_front();
                }
            }
        }
        m.live.send_replace(json!({
            "point": p, "cores": load.get(1..), "cpu": hw::cpu(), "memory": mem, "temperatures": temps, "throttling": hw::throttling(),
            "network": nets, "disks": disks, "uptime": hw::uptime(),
            "gpu": hw::gpu(), "npu": { "engine": hw::npu(), "load": npu }, "pressure": { "cpu": hw::pressure("cpu"), "io": hw::pressure("io") },
        }));
        (cpu, net, disk) = (c2, n2, d2);
    }
}
