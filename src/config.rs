use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub mqtt: MqttConfig,
    pub thermostat: ThermostatConfig,
    pub device: DeviceConfig,
    pub vcontrold: Option<VcontroldConfig>,
}

#[derive(Debug, Deserialize)]
pub struct MqttConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub client_id: String,
}

#[derive(Debug, Deserialize)]
pub struct ThermostatConfig {
    pub name: String,
    pub unique_id: String,
    pub topic_prefix: String,
    pub min_temp: f32,
    pub max_temp: f32,
    pub temp_step: f32,
    pub initial_current_temp: f32,
    pub initial_target_temp: f32,
    pub initial_mode: String,
}

#[derive(Debug, Deserialize)]
pub struct DeviceConfig {
    pub manufacturer: String,
    pub model: String,
    pub sw_version: String,
}

#[derive(Debug, Deserialize)]
pub struct VcontroldConfig {
    pub enabled: bool,
    pub vclient_path: String,
    pub host: String,
    pub port: u16,
    pub circuit: String,
    pub poll_interval_secs: u64,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let xml = fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        Self::parse(&xml)
    }

    pub fn parse(xml: &str) -> Result<Self> {
        let config: Config = serde_xml_rs::from_str(xml).context("Failed to parse XML config")?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        let t = &self.thermostat;
        anyhow::ensure!(
            t.min_temp < t.max_temp,
            "thermostat.min_temp ({}) must be lower than max_temp ({})",
            t.min_temp,
            t.max_temp
        );
        anyhow::ensure!(t.temp_step > 0.0, "thermostat.temp_step must be positive");
        anyhow::ensure!(
            crate::homeassistant::MODES.contains(&t.initial_mode.as_str()),
            "thermostat.initial_mode must be one of {:?}",
            crate::homeassistant::MODES
        );
        if let Some(v) = &self.vcontrold {
            anyhow::ensure!(
                v.poll_interval_secs > 0,
                "vcontrold.poll_interval_secs must be positive"
            );
        }
        Ok(())
    }

    /// vcontrold settings, only when the section exists and is enabled.
    pub fn vcontrold_enabled(&self) -> Option<&VcontroldConfig> {
        self.vcontrold.as_ref().filter(|v| v.enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../config.xml.example");

    #[test]
    fn parses_example_config() {
        let config = Config::parse(EXAMPLE).unwrap();
        assert_eq!(config.mqtt.port, 1883);
        assert_eq!(config.thermostat.topic_prefix, "home/thermo1");
        let v = config.vcontrold_enabled().unwrap();
        assert_eq!(v.circuit, "M2");
    }

    #[test]
    fn vcontrold_section_is_optional() {
        let xml = EXAMPLE.split("<vcontrold>").next().unwrap().to_owned() + "</config>";
        let config = Config::parse(&xml).unwrap();
        assert!(config.vcontrold_enabled().is_none());
    }

    #[test]
    fn rejects_inverted_temperature_range() {
        let xml = EXAMPLE.replace("<min_temp>5.0</min_temp>", "<min_temp>50.0</min_temp>");
        assert!(Config::parse(&xml).is_err());
    }
}
