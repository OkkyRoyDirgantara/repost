//! Percentiles of a list of durations.

use std::time::Duration;

#[derive(Default, Clone)]
pub struct Stats(Vec<f64>);

impl Stats {
    pub fn push(&mut self, d: Duration) {
        self.0.push(d.as_secs_f64() * 1e3);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn at(&self, percent: f64) -> f64 {
        let mut v = self.0.clone();
        v.sort_by(f64::total_cmp);
        let i = ((v.len() as f64 - 1.0) * percent / 100.0).round() as usize;
        v.get(i).copied().unwrap_or(0.0)
    }

    pub fn over(&self, ms: f64) -> usize {
        self.0.iter().filter(|v| **v > ms).count()
    }

    pub fn mean(&self) -> f64 {
        self.0.iter().sum::<f64>() / self.0.len().max(1) as f64
    }
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "n {:5}  mean {:7.3}  p50 {:7.3}  p95 {:7.3}  p99 {:7.3}  max {:7.3} ms",
            self.len(),
            self.mean(),
            self.at(50.0),
            self.at(95.0),
            self.at(99.0),
            self.at(100.0)
        )
    }
}
