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

/// A heating circuit, as named in the vito.xml commands (`getTempRaumNorSollM2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Circuit {
    M1,
    M2,
    M3,
}

impl Circuit {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "M1" => Some(Self::M1),
            "M2" => Some(Self::M2),
            "M3" => Some(Self::M3),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::M1 => "M1",
            Self::M2 => "M2",
            Self::M3 => "M3",
        }
    }
}

/// One value read from the boiler. Each is a separate vclient call (a few seconds
/// over Optolink), so the caller can handle other events between reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reading {
    /// Flow temperature of the circuit; the thermostat's current temperature by default.
    FlowTemp(Circuit),
    /// Room temperature measured by the circuit's Vitotrol remote control
    /// (`getTempRaumIst<C>`; needs the vito.xml addition in docs/vcontrold.md).
    RoomTemp(Circuit),
    RoomSetpoint(Circuit),
    /// Operating mode of the circuit, e.g. `H+WW` (logged only).
    Mode(Circuit),
    OutsideTemp,
    HotWaterTemp,
    HotWaterSetpoint,
    PartyMode,
    /// Burner on/off (`getBrennerStatus`; needs the vito.xml addition in docs/vcontrold.md).
    Burner,
    /// 3-way valve position (`getUmschaltventil`; needs the vito.xml addition).
    Valve,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Temp(f32),
    Text(String),
    Flag(bool),
    Valve(Valve),
}

/// Position of the 3-way valve that sends the boiler's heat to the heating
/// circuit or to the hot water tank (V200KW2 address 0x0A10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Valve {
    Undefined,
    Heating,
    Middle,
    HotWater,
}

impl Valve {
    fn from_code(code: f32) -> Option<Self> {
        match code {
            0.0 => Some(Self::Undefined),
            1.0 => Some(Self::Heating),
            2.0 => Some(Self::Middle),
            3.0 => Some(Self::HotWater),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Heating => "heating",
            Self::Middle => "middle",
            Self::HotWater => "hot water",
        }
    }
}

/// A measured temperature may move this much between polls without a re-read.
const TEMP_JUMP: f32 = 2.0;
/// Two reads of a measured temperature right after each other agree within this.
const TEMP_AGREE: f32 = 1.0;

impl Reading {
    /// Setpoints change only when someone sets them, so any change is suspicious.
    fn is_measured_temp(self) -> bool {
        matches!(
            self,
            Reading::FlowTemp(_)
                | Reading::RoomTemp(_)
                | Reading::OutsideTemp
                | Reading::HotWaterTemp
        )
    }
}

/// Whether a new value must be confirmed by a second read before it is used.
///
/// When the Optolink link is out of sync, vcontrold returns the protocol's sync
/// byte (0x05) as data: a 1-byte setpoint reads as 5 °C, a 2-byte temperature as
/// 128.5 °C or, with one bad byte, as a plausible value. Errors are rare and
/// random, so a changed value that reads the same twice is real.
pub fn needs_confirmation(reading: Reading, previous: Option<&Value>, new: &Value) -> bool {
    match (previous, new) {
        (None, _) => true,
        (Some(Value::Temp(old)), Value::Temp(new)) if reading.is_measured_temp() => {
            (new - old).abs() > TEMP_JUMP
        }
        (Some(old), new) => !same(old, new),
    }
}

/// Whether two reads taken right after each other agree.
pub fn readings_agree(reading: Reading, first: &Value, second: &Value) -> bool {
    match (first, second) {
        (Value::Temp(a), Value::Temp(b)) if reading.is_measured_temp() => {
            (a - b).abs() <= TEMP_AGREE
        }
        (a, b) => same(a, b),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Temp(a), Value::Temp(b)) => (a - b).abs() < 0.05,
        (a, b) => a == b,
    }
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
        match reading {
            Reading::FlowTemp(c) => format!("getTempVList{}", c.as_str()),
            Reading::RoomTemp(c) => format!("getTempRaumIst{}", c.as_str()),
            Reading::RoomSetpoint(c) => format!("getTempRaumNorSoll{}", c.as_str()),
            Reading::OutsideTemp => "getTempA".to_owned(),
            Reading::Mode(c) => format!("getBetriebArt{}", c.as_str()),
            Reading::HotWaterTemp => "getTempWWist".to_owned(),
            Reading::HotWaterSetpoint => "getTempWWsoll".to_owned(),
            // Party mode is used by the fireplace interlock on the vcontrold circuit.
            Reading::PartyMode => format!("getBetriebParty{}", self.circuit),
            Reading::Burner => "getBrennerStatus".to_owned(),
            Reading::Valve => "getUmschaltventil".to_owned(),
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
            Reading::Mode(_) => parse_mode(&out).map(Value::Text),
            Reading::PartyMode | Reading::Burner => parse_flag(&out).map(Value::Flag),
            Reading::Valve => parse_number(&out)
                .and_then(Valve::from_code)
                .map(Value::Valve),
            _ => parse_temp(&out).map(Value::Temp),
        };
        if value.is_none() {
            warn!("Unexpected '{}' response: {}", command, out.trim());
        }
        value
    }

    /// Set the normal room temperature setpoint of a circuit.
    pub async fn set_target_temp(&self, circuit: Circuit, temp: f32) -> Result<()> {
        self.set(&format!("setTempRaumNorSoll{} {}", circuit.as_str(), temp))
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

/// Parse a plain number such as "getUmschaltventil:\n1.000000 ".
fn parse_number(output: &str) -> Option<f32> {
    if is_error(output) {
        return None;
    }
    output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.ends_with(':'))?
        .parse::<f32>()
        .ok()
}

/// Parse an on/off value such as "getBetriebPartyM2:\n0".
fn parse_flag(output: &str) -> Option<bool> {
    parse_number(output).map(|v| v != 0.0)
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
        // Stock vito.xml on a V200KW2 reads an unused address (FF).
        assert_eq!(parse_flag("getBrennerStatus:\nNOT OK\n"), None);
    }

    #[test]
    fn parses_valve_position() {
        // As read on the real boiler: 1 while idle, 3 while heating hot water.
        let valve = |out| parse_number(out).and_then(Valve::from_code);
        assert_eq!(
            valve("getUmschaltventil:\n1.000000 \n"),
            Some(Valve::Heating)
        );
        assert_eq!(
            valve("getUmschaltventil:\n3.000000 \n"),
            Some(Valve::HotWater)
        );
        assert_eq!(valve("getUmschaltventil:\n7.000000 \n"), None);
        assert_eq!(valve("SRV ERR: command unknown\n"), None);
    }

    #[test]
    fn confirms_changed_setpoints_and_jumps() {
        let t = Value::Temp;
        let sp = Reading::HotWaterSetpoint;
        // A sync byte read as a 5 °C setpoint, as seen on the real boiler.
        assert!(needs_confirmation(sp, Some(&t(45.0)), &t(5.0)));
        assert!(!needs_confirmation(sp, Some(&t(45.0)), &t(45.0)));
        assert!(needs_confirmation(sp, None, &t(45.0)));

        let hw = Reading::HotWaterTemp;
        assert!(!needs_confirmation(hw, Some(&t(35.6)), &t(36.9)));
        assert!(needs_confirmation(hw, Some(&t(35.6)), &t(26.1)));

        let burner = Reading::Burner;
        assert!(needs_confirmation(
            burner,
            Some(&Value::Flag(false)),
            &Value::Flag(true)
        ));
        assert!(!needs_confirmation(
            burner,
            Some(&Value::Flag(true)),
            &Value::Flag(true)
        ));
        let mode = Reading::Mode(Circuit::M2);
        let text = |s: &str| Value::Text(s.to_owned());
        assert!(needs_confirmation(
            mode,
            Some(&text("H+WW")),
            &text("ABSCHALT")
        ));
    }

    #[test]
    fn second_read_must_agree() {
        let t = Value::Temp;
        assert!(!readings_agree(
            Reading::HotWaterSetpoint,
            &t(5.0),
            &t(45.0)
        ));
        assert!(readings_agree(
            Reading::HotWaterSetpoint,
            &t(46.0),
            &t(46.0)
        ));
        // Hot water can warm up a little between the two reads during a charge.
        assert!(readings_agree(Reading::HotWaterTemp, &t(26.9), &t(27.4)));
        assert!(!readings_agree(Reading::HotWaterTemp, &t(26.1), &t(35.7)));
        assert!(!readings_agree(
            Reading::Burner,
            &Value::Flag(true),
            &Value::Flag(false)
        ));
    }

    #[test]
    fn readings_use_their_circuit() {
        let client = VcontroldClient {
            vclient_path: String::new(),
            address: String::new(),
            circuit: "M2".to_owned(),
        };
        assert_eq!(
            client.read_command(Reading::RoomSetpoint(Circuit::M1)),
            "getTempRaumNorSollM1"
        );
        assert_eq!(
            client.read_command(Reading::RoomTemp(Circuit::M2)),
            "getTempRaumIstM2"
        );
        assert_eq!(client.read_command(Reading::PartyMode), "getBetriebPartyM2");
        assert_eq!(Circuit::parse("M1"), Some(Circuit::M1));
        assert_eq!(Circuit::parse("A1"), None);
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
