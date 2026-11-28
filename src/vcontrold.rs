use anyhow::{Context, Result};
use log::{debug, warn};
use std::process::Command;

pub struct VcontroldClient {
    vclient_path: String,
    host: String,
    port: u16,
    circuit: String,
}

#[derive(Debug, Clone)]
pub struct TemperatureData {
    pub current_temp: Option<f32>,
    pub target_temp: Option<f32>,
    pub outside_temp: Option<f32>,
    pub mode: Option<String>,
}

impl VcontroldClient {
    pub fn new(vclient_path: String, host: String, port: u16, circuit: String) -> Self {
        Self {
            vclient_path,
            host,
            port,
            circuit,
        }
    }

    /// Execute a vclient command and return the output
    fn execute_command(&self, command: &str) -> Result<String> {
        let address = format!("{}:{}", self.host, self.port);

        debug!("Executing vclient command: {}", command);

        let output = Command::new(&self.vclient_path)
            .arg("-h")
            .arg(&address)
            .arg("-c")
            .arg(command)
            .output()
            .context("Failed to execute vclient")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("vclient command failed: {}", stderr);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout.to_string())
    }

    /// Parse temperature value from vclient output
    /// Format: "getTempA:\n-8.700000 Grad Celsius"
    fn parse_temp_value(&self, output: &str) -> Option<f32> {
        for line in output.lines() {
            if line.contains("server error") || line.contains("SRV ERR") {
                warn!("Server error in response: {}", line);
                return None;
            }

            // Try to extract a number (with or without "Grad Celsius")
            let parts: Vec<&str> = line.split_whitespace().collect();
            if !parts.is_empty() {
                if let Ok(temp) = parts[0].parse::<f32>() {
                    // Sanity check: temperature should be reasonable (-50 to 100°C)
                    if temp > -50.0 && temp < 100.0 {
                        return Some(temp);
                    }
                }
            }
        }
        None
    }

    /// Parse mode from getBetriebArt output
    /// Format: "getBetriebArtM2:\nH+WW"
    fn parse_mode(&self, output: &str) -> Option<String> {
        for line in output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("get") || trimmed.contains("error") {
                continue;
            }
            return Some(trimmed.to_string());
        }
        None
    }

    /// Get current flow temperature for the circuit
    /// This represents the actual heating system temperature
    pub fn get_current_temp(&self) -> Result<Option<f32>> {
        let cmd = format!("getTempVList{}", self.circuit);
        let output = self.execute_command(&cmd)?;
        Ok(self.parse_temp_value(&output))
    }

    /// Get target room temperature (normal setpoint)
    pub fn get_target_temp(&self) -> Result<Option<f32>> {
        let cmd = format!("getTempRaumNorSoll{}", self.circuit);
        let output = self.execute_command(&cmd)?;
        Ok(self.parse_temp_value(&output))
    }

    /// Get outside temperature
    pub fn get_outside_temp(&self) -> Result<Option<f32>> {
        let output = self.execute_command("getTempA")?;
        Ok(self.parse_temp_value(&output))
    }

    /// Get operation mode
    pub fn get_mode(&self) -> Result<Option<String>> {
        let cmd = format!("getBetriebArt{}", self.circuit);
        let output = self.execute_command(&cmd)?;
        Ok(self.parse_mode(&output))
    }

    /// Set target temperature using party mode
    /// This is a workaround if setTempRaumNorSoll doesn't exist
    pub fn set_temp_party_mode(&self, temp: f32) -> Result<()> {
        // Enable party mode
        let enable_cmd = format!("setBetriebParty{} 1", self.circuit);
        self.execute_command(&enable_cmd)?;

        // Set party temperature
        let set_temp_cmd = format!("setTempParty{} {}", self.circuit, temp);
        self.execute_command(&set_temp_cmd)?;

        debug!("Set party mode temperature to {}°C", temp);
        Ok(())
    }

    /// Set target temperature directly
    pub fn set_target_temp(&self, temp: f32) -> Result<()> {
        let set_cmd = format!("setTempRaumNorSoll{} {}", self.circuit, temp);
        debug!("Executing command: {}", set_cmd);

        let output = self.execute_command(&set_cmd)?;
        debug!("vclient output: {}", output.trim());

        if output.contains("server error") || output.contains("SRV ERR") || output.contains("command unknown") {
            anyhow::bail!("Command failed: {}", output.trim());
        } else if output.contains("OK") {
            debug!("Set target temperature to {}°C - SUCCESS", temp);
            Ok(())
        } else {
            anyhow::bail!("Unexpected response from vclient: {}", output.trim());
        }
    }

    /// Get all temperature data at once
    pub fn get_all_temps(&self) -> Result<TemperatureData> {
        let current_temp = self.get_current_temp().ok().flatten();
        let target_temp = self.get_target_temp().ok().flatten();
        let outside_temp = self.get_outside_temp().ok().flatten();
        let mode = self.get_mode().ok().flatten();

        Ok(TemperatureData {
            current_temp,
            target_temp,
            outside_temp,
            mode,
        })
    }

    /// Disable party mode
    pub fn disable_party_mode(&self) -> Result<()> {
        let cmd = format!("setBetriebParty{} 0", self.circuit);
        self.execute_command(&cmd)?;
        debug!("Disabled party mode");
        Ok(())
    }

    /// Check if party mode is active
    pub fn is_party_mode_active(&self) -> Result<bool> {
        let cmd = format!("getBetriebParty{}", self.circuit);
        let output = self.execute_command(&cmd)?;

        for line in output.lines() {
            let trimmed = line.trim();
            if trimmed == "1" {
                return Ok(true);
            } else if trimmed == "0" {
                return Ok(false);
            }
        }
        Ok(false)
    }
}
