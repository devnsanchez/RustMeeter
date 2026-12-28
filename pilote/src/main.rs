//! Console de diagnostic pour un essai à durée bornée hors de l'interface.
use std::time::{Duration, Instant};
fn main() -> Result<(), String> {
    let seconds = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(1, 600);
    let driver = ondes_pilote::Driver::start()?;
    // Only this bounded, separate diagnostic server bridges B1 without UI.
    ondes_pilote::diagnostic_loopback(true);
    println!(
        "Périphériques publiés pour {seconds} s · {:?}",
        ondes_pilote::NAMES
    );
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        if !driver.active() {
            return Err("Horloge arrêtée".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
