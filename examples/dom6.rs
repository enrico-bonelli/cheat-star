//! Read the four supported fields once, optionally verifying expected values.
use anyhow::{Context, Result, ensure};
use cheat_star::dom6::{Game, RESOURCES};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let pid = args
        .next()
        .context("Usage: dom6 PID [GOLD FIRE AIR BLOOD]")?
        .parse::<u32>()?;
    let expected = args
        .map(|arg| arg.parse::<i32>())
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        expected.is_empty() || expected.len() == 4,
        "Expected gold, fire, air and blood"
    );
    let game = Game::running()?
        .into_iter()
        .find(|g| g.pid == pid)
        .context("Dominions 6 not running at this PID")?;
    let monitor = game.connect()?;
    let players = monitor.sample()?;
    ensure!(!players.is_empty(), "No human nation loaded");
    for player in &players {
        println!("Nation {}", player.id);
        for (resource, value) in RESOURCES.iter().zip(player.values) {
            println!("{resource}: {value}");
        }
    }
    ensure!(
        expected.is_empty() || players.iter().any(|p| p.values == expected.as_slice()),
        "No human nation matches all four values"
    );
    Ok(())
}
