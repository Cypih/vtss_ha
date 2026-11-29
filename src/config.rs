use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::vcontrold::Circuit;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub mqtt: MqttConfig,
    /// One climate entity per heating circuit. The sections must follow each
    /// other; the first one identifies the device and holds the status topic.
    #[serde(rename = "thermostat")]
    pub thermostats: Vec<ThermostatConfig>,
    pub water_heater: Option<WaterHeaterConfig>,
    pub fireplace: Option<FireplaceConfig>,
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
    /// Heating circuit (M1, M2, M3); defaults to the vcontrold `circuit`.
    #[serde(default)]
    pub circuit: Option<String>,
    /// What the thermostat shows as its current temperature: "flow" (default,
    /// `getTempVList<C>`) or "room" (`getTempRaumIst<C>`, the room sensor of a
    /// Vitotrol remote control; needs the vito.xml addition in docs/vcontrold.md).
    #[serde(default = "default_current_temp_source")]
    pub current_temp_source: String,
}

fn default_current_temp_source() -> String {
    "flow".to_owned()
}

impl ThermostatConfig {
    pub fn shows_room_temp(&self) -> bool {
        self.current_temp_source == "room"
    }
}

/// Domestic hot water, exposed as a Home Assistant water_heater entity.
#[derive(Debug, Deserialize)]
pub struct WaterHeaterConfig {
    pub enabled: bool,
    pub name: String,
    pub unique_id: String,
    pub topic_prefix: String,
    pub min_temp: f32,
    pub max_temp: f32,
    /// Home Assistant entity type: "water_heater" (default) or "climate". A
    /// climate entity shows heating/idle on the thermostat card (with
    /// `boiler_status`), which a water_heater entity cannot.
    #[serde(default = "default_hot_water_entity")]
    pub entity_type: String,
}

fn default_hot_water_entity() -> String {
    "water_heater".to_owned()
}

impl WaterHeaterConfig {
    pub fn is_climate(&self) -> bool {
        self.entity_type == "climate"
    }
}

/// Interlock with a water-jacketed fireplace (GPIO inputs and burner block relay).
#[derive(Debug, Deserialize)]
pub struct FireplaceConfig {
    pub enabled: bool,
    /// "shadow" (only observe and report) or "active" (drive the relay and party mode).
    pub mode: String,
    pub unique_id: String,
    pub topic_prefix: String,
    pub burning_gpio: u32,
    pub burning_active_low: bool,
    pub overheat_gpio: u32,
    pub overheat_active_low: bool,
    pub burner_block_gpio: u32,
    pub burner_block_active_low: bool,
    /// The burner may reheat hot water once it is this many degrees below the hot
    /// water setpoint. Initial value; can be changed from Home Assistant.
    pub hot_water_reheat_offset: f32,
    /// Party mode room temperature used to draw heat away on overheat.
    pub party_temp: u8,
}

impl FireplaceConfig {
    pub fn is_active(&self) -> bool {
        self.mode == "active"
    }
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
    /// Also read the burner and 3-way valve state. Needs `getBrennerStatus` and
    /// `getUmschaltventil` in vito.xml (docs/vcontrold.md). Off when missing.
    #[serde(default)]
    pub boiler_status: bool,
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
        anyhow::ensure!(
            !self.thermostats.is_empty(),
            "at least one <thermostat> is needed"
        );
        let mut circuits = HashSet::new();
        for t in &self.thermostats {
            let name = &t.name;
            anyhow::ensure!(
                t.min_temp < t.max_temp,
                "thermostat '{name}': min_temp ({}) must be lower than max_temp ({})",
                t.min_temp,
                t.max_temp
            );
            anyhow::ensure!(
                t.temp_step > 0.0,
                "thermostat '{name}': temp_step must be positive"
            );
            anyhow::ensure!(
                t.current_temp_source == "flow" || t.current_temp_source == "room",
                "thermostat '{name}': current_temp_source must be 'flow' or 'room'"
            );
            anyhow::ensure!(
                crate::homeassistant::MODES.contains(&t.initial_mode.as_str()),
                "thermostat '{name}': initial_mode must be one of {:?}",
                crate::homeassistant::MODES
            );
            if self.vcontrold_enabled().is_some() {
                let circuit = self.circuit_of(t).with_context(|| {
                    format!("thermostat '{name}': circuit must be M1, M2 or M3")
                })?;
                anyhow::ensure!(
                    circuits.insert(circuit),
                    "thermostat '{name}': circuit {} is used twice",
                    circuit.as_str()
                );
            }
        }
        let ids: HashSet<_> = self.thermostats.iter().map(|t| &t.unique_id).collect();
        let prefixes: HashSet<_> = self.thermostats.iter().map(|t| &t.topic_prefix).collect();
        anyhow::ensure!(
            ids.len() == self.thermostats.len() && prefixes.len() == self.thermostats.len(),
            "each thermostat needs its own unique_id and topic_prefix"
        );
        if let Some(w) = &self.water_heater {
            // The boiler stores the hot water setpoint as a whole number of degrees.
            anyhow::ensure!(
                0.0 <= w.min_temp && w.min_temp < w.max_temp && w.max_temp <= 95.0,
                "water_heater needs 0 <= min_temp < max_temp <= 95 (got {}..{})",
                w.min_temp,
                w.max_temp
            );
            anyhow::ensure!(
                w.entity_type == "water_heater" || w.entity_type == "climate",
                "water_heater.entity_type must be 'water_heater' or 'climate'"
            );
            anyhow::ensure!(
                !ids.contains(&w.unique_id),
                "water_heater.unique_id must differ from the thermostats'"
            );
            anyhow::ensure!(
                !prefixes.contains(&w.topic_prefix),
                "water_heater.topic_prefix must differ from the thermostats'"
            );
        }
        if let Some(f) = self.fireplace.as_ref().filter(|f| f.enabled) {
            anyhow::ensure!(
                f.mode == "shadow" || f.mode == "active",
                "fireplace.mode must be 'shadow' or 'active'"
            );
            anyhow::ensure!(
                self.vcontrold_enabled().is_some(),
                "fireplace needs vcontrold enabled (hot water temperature and party mode)"
            );
            let pins = [f.burning_gpio, f.overheat_gpio, f.burner_block_gpio];
            anyhow::ensure!(
                pins[0] != pins[1] && pins[0] != pins[2] && pins[1] != pins[2],
                "fireplace GPIO numbers must be different"
            );
            let (min, max) = crate::fireplace::REHEAT_OFFSET_RANGE;
            anyhow::ensure!(
                (min..=max).contains(&f.hot_water_reheat_offset),
                "fireplace.hot_water_reheat_offset must be within {min}..{max}"
            );
            anyhow::ensure!(
                (10..=35).contains(&f.party_temp),
                "fireplace.party_temp must be within 10..35"
            );
            anyhow::ensure!(
                !prefixes.contains(&f.topic_prefix)
                    && self
                        .water_heater
                        .as_ref()
                        .is_none_or(|w| w.topic_prefix != f.topic_prefix),
                "fireplace.topic_prefix must differ from the other entities"
            );
        }
        if let Some(v) = &self.vcontrold {
            anyhow::ensure!(
                v.poll_interval_secs > 0,
                "vcontrold.poll_interval_secs must be positive"
            );
        }
        Ok(())
    }

    /// The first thermostat: its unique_id identifies the Home Assistant device
    /// and its topic_prefix holds the status topic shared by all entities.
    pub fn thermostat(&self) -> &ThermostatConfig {
        &self.thermostats[0]
    }

    /// The circuit of a thermostat: its own `<circuit>`, else the vcontrold one.
    pub fn circuit_of(&self, t: &ThermostatConfig) -> Option<Circuit> {
        t.circuit
            .as_deref()
            .or(self.vcontrold.as_ref().map(|v| v.circuit.as_str()))
            .and_then(Circuit::parse)
    }

    /// Hot water settings, only when the section exists and is enabled.
    pub fn water_heater_enabled(&self) -> Option<&WaterHeaterConfig> {
        self.water_heater.as_ref().filter(|w| w.enabled)
    }

    /// Fireplace interlock settings, only when the section exists and is enabled.
    pub fn fireplace_enabled(&self) -> Option<&FireplaceConfig> {
        self.fireplace.as_ref().filter(|f| f.enabled)
    }

    /// vcontrold settings, only when the section exists and is enabled.
    pub fn vcontrold_enabled(&self) -> Option<&VcontroldConfig> {
        self.vcontrold.as_ref().filter(|v| v.enabled)
    }

    /// Whether the burner and valve state are read and reported.
    pub fn boiler_status_enabled(&self) -> bool {
        self.vcontrold_enabled().is_some_and(|v| v.boiler_status)
    }
}

/// The example config with its commented-out second thermostat (circuit M1) enabled.
#[cfg(test)]
pub(crate) fn example_with_second_thermostat() -> String {
    let example = include_str!("../config.xml.example");
    let start = example
        .find("    <thermostat>\n        <name>Vitodens 222 A1</name>")
        .unwrap();
    let end = example[start..].find("</thermostat>").unwrap() + start + "</thermostat>".len();
    let block = &example[start..end];
    let without = example.replacen(block, "", 1);
    let first_end = without.find("</thermostat>").unwrap() + "</thermostat>".len();
    format!(
        "{}\n{}{}",
        &without[..first_end],
        block,
        &without[first_end..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../config.xml.example");

    #[test]
    fn parses_example_config() {
        let config = Config::parse(EXAMPLE).unwrap();
        assert_eq!(config.mqtt.port, 1883);
        assert_eq!(config.thermostat().topic_prefix, "home/thermo1");
        assert_eq!(config.thermostats.len(), 1);
        assert_eq!(config.circuit_of(config.thermostat()), Some(Circuit::M2));
        let v = config.vcontrold_enabled().unwrap();
        assert_eq!(v.circuit, "M2");
    }

    /// Removes `<name>...</name>` (and a comment right before it) from the example.
    fn without_section(xml: &str, name: &str) -> String {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let mut start = xml.find(&open).unwrap();
        if let Some(comment) = xml[..start].rfind("<!--") {
            let between = &xml[comment..start];
            if between
                .find("-->")
                .is_some_and(|end| between[end + 3..].trim().is_empty())
            {
                start = comment;
            }
        }
        let end = xml.find(&close).unwrap() + close.len();
        format!("{}{}", &xml[..start], &xml[end..])
    }

    #[test]
    fn minimal_config_without_optional_sections() {
        let xml = without_section(&without_section(EXAMPLE, "fireplace"), "water_heater");
        assert!(!xml.contains("fireplace") && !xml.contains("water_heater"));
        let config = Config::parse(&xml).unwrap();
        assert!(config.fireplace.is_none());
        assert!(config.water_heater.is_none());
        assert!(config.vcontrold_enabled().is_some());
    }

    #[test]
    fn boiler_status_is_opt_in() {
        assert!(!Config::parse(EXAMPLE).unwrap().boiler_status_enabled());
        // Configs written before the setting existed still load.
        let without = EXAMPLE.replace("        <boiler_status>false</boiler_status>\n", "");
        assert_ne!(without, EXAMPLE);
        assert!(!Config::parse(&without).unwrap().boiler_status_enabled());
        let with = EXAMPLE.replace(
            "<boiler_status>false</boiler_status>",
            "<boiler_status>true</boiler_status>",
        );
        assert!(Config::parse(&with).unwrap().boiler_status_enabled());
    }

    #[test]
    fn vcontrold_section_is_optional() {
        let xml = EXAMPLE.split("<vcontrold>").next().unwrap().to_owned() + "</config>";
        let config = Config::parse(&xml).unwrap();
        assert!(config.vcontrold_enabled().is_none());
    }

    #[test]
    fn parses_water_heater() {
        let config = Config::parse(EXAMPLE).unwrap();
        let w = config.water_heater_enabled().unwrap();
        assert_eq!(w.topic_prefix, "home/dhw1");
        assert_eq!((w.min_temp, w.max_temp), (10.0, 60.0));
    }

    #[test]
    fn water_heater_section_is_optional() {
        let start = EXAMPLE.find("<water_heater>").unwrap();
        let end = EXAMPLE.find("</water_heater>").unwrap() + "</water_heater>".len();
        let xml = format!("{}{}", &EXAMPLE[..start], &EXAMPLE[end..]);
        let config = Config::parse(&xml).unwrap();
        assert!(config.water_heater_enabled().is_none());
    }

    #[test]
    fn parses_two_thermostats_on_their_circuits() {
        let config = Config::parse(&example_with_second_thermostat()).unwrap();
        assert_eq!(config.thermostats.len(), 2);
        let a1 = &config.thermostats[1];
        assert_eq!(a1.topic_prefix, "home/thermo2");
        assert_eq!(config.circuit_of(a1), Some(Circuit::M1));
        assert_eq!(config.circuit_of(config.thermostat()), Some(Circuit::M2));
        assert!(a1.shows_room_temp());
    }

    #[test]
    fn rejects_thermostats_sharing_circuit_id_or_prefix() {
        let xml = example_with_second_thermostat();
        for (from, to) in [
            ("<circuit>M1</circuit>", "<circuit>M2</circuit>"),
            ("<circuit>M1</circuit>", "<circuit>A1</circuit>"),
            (
                "<unique_id>vitodens222_thermo_02</unique_id>",
                "<unique_id>vitodens222_thermo_01</unique_id>",
            ),
            (
                "<topic_prefix>home/thermo2</topic_prefix>",
                "<topic_prefix>home/thermo1</topic_prefix>",
            ),
        ] {
            assert!(xml.contains(from), "{from}");
            assert!(Config::parse(&xml.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn current_temp_source_defaults_to_flow() {
        assert!(!Config::parse(EXAMPLE)
            .unwrap()
            .thermostat()
            .shows_room_temp());
        let without = EXAMPLE.replace(
            "        <current_temp_source>flow</current_temp_source>\n",
            "",
        );
        assert_ne!(without, EXAMPLE);
        assert!(!Config::parse(&without)
            .unwrap()
            .thermostat()
            .shows_room_temp());
        let room = EXAMPLE.replace(
            "<current_temp_source>flow</current_temp_source>",
            "<current_temp_source>room</current_temp_source>",
        );
        assert!(Config::parse(&room).unwrap().thermostat().shows_room_temp());
        let invalid = EXAMPLE.replace(
            "<current_temp_source>flow</current_temp_source>",
            "<current_temp_source>outside</current_temp_source>",
        );
        assert!(Config::parse(&invalid).is_err());
    }

    #[test]
    fn hot_water_entity_type_defaults_to_water_heater() {
        let config = Config::parse(EXAMPLE).unwrap();
        assert!(!config.water_heater_enabled().unwrap().is_climate());
        let without = EXAMPLE.replace("        <entity_type>water_heater</entity_type>\n", "");
        assert_ne!(without, EXAMPLE);
        assert!(!Config::parse(&without)
            .unwrap()
            .water_heater_enabled()
            .unwrap()
            .is_climate());
        let climate = EXAMPLE.replace(
            "<entity_type>water_heater</entity_type>",
            "<entity_type>climate</entity_type>",
        );
        let config = Config::parse(&climate).unwrap();
        assert!(config.water_heater_enabled().unwrap().is_climate());
        let invalid = EXAMPLE.replace(
            "<entity_type>water_heater</entity_type>",
            "<entity_type>boiler</entity_type>",
        );
        assert!(Config::parse(&invalid).is_err());
    }

    #[test]
    fn rejects_water_heater_sharing_thermostat_id() {
        let xml = EXAMPLE.replace(
            "<unique_id>vitodens222_dhw_01</unique_id>",
            "<unique_id>vitodens222_thermo_01</unique_id>",
        );
        assert!(Config::parse(&xml).is_err());
    }

    fn with_fireplace_enabled() -> String {
        let start = EXAMPLE.find("<fireplace>").unwrap();
        let (head, tail) = EXAMPLE.split_at(start);
        format!(
            "{}{}",
            head,
            tail.replacen("<enabled>false</enabled>", "<enabled>true</enabled>", 1)
        )
    }

    #[test]
    fn fireplace_is_disabled_in_example_and_parses_when_enabled() {
        assert!(Config::parse(EXAMPLE)
            .unwrap()
            .fireplace_enabled()
            .is_none());
        let config = Config::parse(&with_fireplace_enabled()).unwrap();
        let f = config.fireplace_enabled().unwrap();
        assert!(!f.is_active());
        assert_eq!(
            (f.burning_gpio, f.overheat_gpio, f.burner_block_gpio),
            (8, 7, 17)
        );
        assert!(f.burning_active_low && f.overheat_active_low && f.burner_block_active_low);
        assert_eq!((f.hot_water_reheat_offset, f.party_temp), (10.0, 30));
    }

    #[test]
    fn rejects_invalid_fireplace_settings() {
        let xml = with_fireplace_enabled();
        for (from, to) in [
            ("<mode>shadow</mode>", "<mode>on</mode>"),
            (
                "<overheat_gpio>7</overheat_gpio>",
                "<overheat_gpio>8</overheat_gpio>",
            ),
            (
                "<hot_water_reheat_offset>10</hot_water_reheat_offset>",
                "<hot_water_reheat_offset>2</hot_water_reheat_offset>",
            ),
            (
                "<topic_prefix>home/fireplace1</topic_prefix>",
                "<topic_prefix>home/dhw1</topic_prefix>",
            ),
            (
                "<vcontrold>\n        <enabled>true</enabled>",
                "<vcontrold>\n        <enabled>false</enabled>",
            ),
        ] {
            assert!(xml.contains(from), "{from}");
            assert!(Config::parse(&xml.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn rejects_inverted_temperature_range() {
        let xml = EXAMPLE.replace("<min_temp>5.0</min_temp>", "<min_temp>50.0</min_temp>");
        assert!(Config::parse(&xml).is_err());
    }
}
