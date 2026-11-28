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

/// One value read from the boiler. Each is a separate vclient call (a few seconds
/// over Optolink), so the caller can handle other events between reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Flow temperature of the circuit; shown as the thermostat's current temperature.
    FlowTemp,
    RoomSetpoint,
    OutsideTemp,
    Mode,
    HotWaterTemp,
    HotWaterSetpoint,
    PartyMode,
}

#[derive(Debug, PartialEq)]
pub enum Value {
    Temp(f32),
    Text(String),
    Flag(bool),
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

    fn read_command(&self, reading: Reading) -> String {
        let c = &self.circuit;
        match reading {
            Reading::FlowTemp => format!("getTempVList{c}"),
            Reading::RoomSetpoint => format!("getTempRaumNorSoll{c}"),
            Reading::OutsideTemp => "getTempA".to_owned(),
            Reading::Mode => format!("getBetriebArt{c}"),
            Reading::HotWaterTemp => "getTempWWist".to_owned(),
            Reading::HotWaterSetpoint => "getTempWWsoll".to_owned(),
            Reading::PartyMode => format!("getBetriebParty{c}"),
        }
    }

    /// Read one value. Failures are logged and returned as `None`.
    pub async fn read(&self, reading: Reading) -> Option<Value> {
        let command = self.read_command(reading);
        let out = match self.execute(&command).await {
            Ok(out) => out,
            Err(e) => {
                warn!("{:#}", e);
                return None;
            }
        };
        let value = match reading {
            Reading::Mode => parse_mode(&out).map(Value::Text),
            Reading::PartyMode => parse_flag(&out).map(Value::Flag),
            _ => parse_temp(&out).map(Value::Temp),
        };
        if value.is_none() {
            warn!("Unexpected '{}' response: {}", command, out.trim());
        }
        value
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

    pub async fn set_party_mode(&self, on: bool) -> Result<()> {
        self.set(&format!("setBetriebParty{} {}", self.circuit, u8::from(on)))
            .await
    }

    pub async fn set_party_temp(&self, temp: u8) -> Result<()> {
        self.set(&format!("setTempParty{} {}", self.circuit, temp))
            .await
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

/// Parse an on/off value such as "getBetriebPartyM2:\n0".
fn parse_flag(output: &str) -> Option<bool> {
    if is_error(output) {
        return None;
    }
    output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.ends_with(':'))?
        .parse::<f32>()
        .ok()
        .map(|v| v != 0.0)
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
    fn parses_flag() {
        assert_eq!(parse_flag("getBetriebPartyM2:\n0\n"), Some(false));
        assert_eq!(parse_flag("getBetriebPartyM2:\n1\n"), Some(true));
        assert_eq!(parse_flag("SRV ERR: command unknown\n"), None);
        assert_eq!(parse_flag("getBetriebPartyM2:\n"), None);
    }

    #[test]
    fn checks_set_response() {
        assert!(check_set_response("setTempRaumNorSollM2 21:\nOK\n").is_ok());
        // As logged by checker.sh on the real boiler.
        assert!(check_set_response("setBetriebPartyM2 1:\nOK\n").is_ok());
        assert!(check_set_response("SRV ERR: command unknown\n").is_err());
        assert!(check_set_response("setTempRaumNorSollM2 21:\n???\n").is_err());
    }
}
