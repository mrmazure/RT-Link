//! Extrait de RT One.

/// « +1,8 % » plus vite, « -1,8 % » moins vite.
pub fn percent(speed: f64) -> String {
    format!("{:+.1} %", (speed - 1.0) * 100.0).replace('.', t!("décimale|,"))
}
