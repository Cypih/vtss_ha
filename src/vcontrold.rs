use anyhow::{Context, Result};
use log::{debug, warn};
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

use crate::config::VcontroldConfig;

/// Upper bound for a single vclient call, so a hung Optolink link cannot stall the app.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Talks to the vcontrold daemon by running the `vclient` binary.
pub struct VcontroldClient {
    vclient_path: String,
    address: String,
    circuit: String,
}

#[derive(Debug, Default)]
pub struct Readings {
    pub current_temp: Option<f32>,
    pub target_temp: Option<f32>,
    pub outside_temp: Option<f32>,
    pub mode: Option<String>,
}

#[derive(Debug, Default)]
pub struct HotWaterReadings {
    pub current_temp: Option<f32>,
    pub target_temp: Option<f32>,
}

impl VcontroldClient {
    pub fn new(cfg: &VcontroldConfig) -> Self {
        Self {
            vclient_path: cfg.vclient_path.clone(),
            address: format!("{}:{}", cfg.host, cfg.port),
            circuit: cfg.circuit.clone(),
        }
    }

    async fn execute(&self, command: &str) -> Result<String> {
        debug!("vclient -c {}", command);

        let output = timeout(
            COMMAND_TIMEOUT,
            Command::new(&self.vclient_path)
                .args(["-h", &self.address, "-c", command])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .with_context(|| format!("vclient timed out running '{}'", command))?
        .with_context(|| format!("Failed to execute {}", self.vclient_path))?;

        if !output.status.success() {
            anyhow::bail!(
                "vclient '{}' failed: {}",
                command,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        debug!("vclient output: {}", stdout.trim());
        Ok(stdout)
    }

    async fn read_temp(&self, command: &str) -> Option<f32> {
        match self.execute(command).await {
            Ok(out) => parse_temp(&out).or_else(|| {
                warn!("No temperature in '{}' response: {}", command, out.trim());
                None
            }),
            Err(e) => {
                warn!("{:#}", e);
                None
            }
        }
    }

    /// Read everything the thermostat entity needs. Failed reads are logged and left as `None`.
    pub async fn read_all(&self) -> Readings {
        let c = &self.circuit;
        Readings {
            // Flow temperature of the circuit; the Vitodens has no room sensor here.
            current_temp: self.read_temp(&format!("getTempVList{c}")).await,
            target_temp: self.read_temp(&format!("getTempRaumNorSoll{c}")).await,
            outside_temp: self.read_temp("getTempA").await,
            mode: match self.execute(&format!("getBetriebArt{c}")).await {
                Ok(out) => parse_mode(&out),
                Err(e) => {
                    warn!("{:#}", e);
                    None
                }
            },
        }
    }

    /// Read the domestic hot water temperature and its setpoint.
    pub async fn read_hot_water(&self) -> HotWaterReadings {
        HotWaterReadings {
            current_temp: self.read_temp("getTempWWist").await,
            target_temp: self.read_temp("getTempWWsoll").await,
        }
    }

    /// Set the normal room temperature setpoint of the configured circuit.
    pub async fn set_target_temp(&self, temp: f32) -> Result<()> {
        self.set(&format!("setTempRaumNorSoll{} {}", self.circuit, temp))
            .await
    }

    /// Set the domestic hot water setpoint (the boiler only stores whole degrees).
    pub async fn set_hot_water_temp(&self, temp: u8) -> Result<()> {
        self.set(&format!("setTempWWsoll {}", temp)).await
    }

    async fn set(&self, command: &str) -> Result<()> {
        let out = self.execute(command).await?;
        check_set_response(&out).with_context(|| format!("'{}' rejected", command))
    }
}

fn is_error(output: &str) -> bool {
    output.contains("server error") || output.contains("SRV ERR")
}

/// Parse a value such as "getTempA:\n-8.700000 Grad Celsius".
fn parse_temp(output: &str) -> Option<f32> {
    if is_error(output) {
        return None;
    }
    output
        .lines()
        .filter_map(|line| line.split_whitespace().next()?.parse::<f32>().ok())
        .find(|t| (-50.0..100.0).contains(t))
}

/// Parse a mode such as "getBetriebArtM2:\nH+WW".
fn parse_mode(output: &str) -> Option<String> {
    if is_error(output) {
        return None;
    }
    output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.ends_with(':'))
        .map(str::to_owned)
}

fn check_set_response(output: &str) -> Result<()> {
    if is_error(output) {
        anyhow::bail!("{}", output.trim());
    }
    if !output.lines().any(|l| l.trim() == "OK") {
        anyhow::bail!("unexpected response: {}", output.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_temperatures() {
        assert_eq!(parse_temp("getTempA:\n1.100000 Grad Celsius\n"), Some(1.1));
        assert_eq!(parse_temp("getTempA:\n-8.700000 Grad Celsius"), Some(-8.7));
        assert_eq!(
            parse_temp("getTempRaumNorSollM1:\n20.000000 \n"),
            Some(20.0)
        );
        assert_eq!(
            parse_temp("getTempWWist:\n34.700001 Grad Celsius\n"),
            Some(34.7)
        );
        assert_eq!(parse_temp("getTempWWsoll:\n45.000000 \n"), Some(45.0));
    }

    #[test]
    fn rejects_errors_and_out_of_range_values() {
        assert_eq!(
            parse_temp("SRV ERR: command unknown\ngetX:\nserver error"),
            None
        );
        assert_eq!(parse_temp("getX:\n850.000000 Grad Celsius"), None);
        assert_eq!(parse_temp(""), None);
    }

    #[test]
    fn parses_mode() {
        assert_eq!(
            parse_mode("getBetriebArtM2:\nH+WW\n").as_deref(),
            Some("H+WW")
        );
        assert_eq!(parse_mode("getBetriebArt:\nserver error\n"), None);
    }

    #[test]
    fn checks_set_response() {
        assert!(check_set_response("setTempRaumNorSollM2 21:\nOK\n").is_ok());
        assert!(check_set_response("SRV ERR: command unknown\n").is_err());
        assert!(check_set_response("setTempRaumNorSollM2 21:\n???\n").is_err());
    }
}
