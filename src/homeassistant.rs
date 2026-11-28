use serde::Serialize;

use crate::config::{Config, WaterHeaterConfig};

pub const PAYLOAD_ONLINE: &str = "online";
pub const PAYLOAD_OFFLINE: &str = "offline";

/// HVAC modes advertised to Home Assistant. A boiler cannot cool.
pub const MODES: [&str; 2] = ["off", "heat"];

/// The only water heater mode: hot water is always heated by the gas boiler.
pub const WATER_HEATER_MODE: &str = "gas";

/// All MQTT topics used by the thermostat, derived once from the configured prefix.
pub struct Topics {
    pub discovery: String,
    pub availability: String,
    pub mode_state: String,
    pub mode_command: String,
    pub target_temp_state: String,
    pub target_temp_command: String,
    pub current_temp: String,
}

impl Topics {
    pub fn new(config: &Config) -> Self {
        let p = &config.thermostat.topic_prefix;
        Self {
            discovery: format!(
                "homeassistant/climate/{}/config",
                config.thermostat.unique_id
            ),
            availability: format!("{p}/status"),
            mode_state: format!("{p}/mode"),
            mode_command: format!("{p}/set_mode"),
            target_temp_state: format!("{p}/target_temp"),
            target_temp_command: format!("{p}/set_temp"),
            current_temp: format!("{p}/current_temp"),
        }
    }
}

/// MQTT topics of the hot water entity. Availability is shared with the
/// thermostat, because one MQTT connection can only have one last will.
pub struct WaterHeaterTopics {
    pub discovery: String,
    pub mode_state: String,
    pub target_temp_state: String,
    pub target_temp_command: String,
    pub current_temp: String,
}

impl WaterHeaterTopics {
    pub fn new(w: &WaterHeaterConfig) -> Self {
        let p = &w.topic_prefix;
        Self {
            discovery: format!("homeassistant/water_heater/{}/config", w.unique_id),
            mode_state: format!("{p}/mode"),
            target_temp_state: format!("{p}/target_temp"),
            target_temp_command: format!("{p}/set_temp"),
            current_temp: format!("{p}/current_temp"),
        }
    }
}

/// Device block shared by both entities, so Home Assistant groups them under one device.
#[derive(Debug, Serialize)]
struct Device<'a> {
    identifiers: [&'a str; 1],
    name: String,
    manufacturer: &'a str,
    model: &'a str,
    sw_version: &'a str,
}

impl<'a> Device<'a> {
    fn new(config: &'a Config) -> Self {
        Self {
            identifiers: [&config.thermostat.unique_id],
            name: format!("Thermostat Device {}", config.thermostat.name),
            manufacturer: &config.device.manufacturer,
            model: &config.device.model,
            sw_version: &config.device.sw_version,
        }
    }
}

/// MQTT discovery payload for a climate entity (abbreviated keys).
#[derive(Debug, Serialize)]
struct ClimateDiscovery<'a> {
    name: &'a str,
    uniq_id: &'a str,
    mode_cmd_t: &'a str,
    mode_stat_t: &'a str,
    temp_cmd_t: &'a str,
    temp_stat_t: &'a str,
    curr_temp_t: &'a str,
    avty_t: &'a str,
    pl_avail: &'a str,
    pl_not_avail: &'a str,
    min_temp: f32,
    max_temp: f32,
    temp_step: f32,
    temp_unit: &'a str,
    modes: &'a [&'a str],
    device: Device<'a>,
}

/// MQTT discovery payload for a water_heater entity (full key names).
#[derive(Debug, Serialize)]
struct WaterHeaterDiscovery<'a> {
    name: &'a str,
    unique_id: &'a str,
    mode_state_topic: &'a str,
    modes: [&'a str; 1],
    temperature_command_topic: &'a str,
    temperature_state_topic: &'a str,
    current_temperature_topic: &'a str,
    availability_topic: &'a str,
    payload_available: &'a str,
    payload_not_available: &'a str,
    min_temp: f32,
    max_temp: f32,
    precision: f32,
    temperature_unit: &'a str,
    device: Device<'a>,
}

pub fn discovery_payload(config: &Config, topics: &Topics) -> String {
    let t = &config.thermostat;
    let payload = ClimateDiscovery {
        name: &t.name,
        uniq_id: &t.unique_id,
        mode_cmd_t: &topics.mode_command,
        mode_stat_t: &topics.mode_state,
        temp_cmd_t: &topics.target_temp_command,
        temp_stat_t: &topics.target_temp_state,
        curr_temp_t: &topics.current_temp,
        avty_t: &topics.availability,
        pl_avail: PAYLOAD_ONLINE,
        pl_not_avail: PAYLOAD_OFFLINE,
        min_temp: t.min_temp,
        max_temp: t.max_temp,
        temp_step: t.temp_step,
        temp_unit: "C",
        modes: &MODES,
        device: Device::new(config),
    };
    serde_json::to_string(&payload).expect("discovery payload is always serializable")
}

pub fn water_heater_discovery_payload(
    config: &Config,
    w: &WaterHeaterConfig,
    topics: &WaterHeaterTopics,
    availability_topic: &str,
) -> String {
    let payload = WaterHeaterDiscovery {
        name: &w.name,
        unique_id: &w.unique_id,
        mode_state_topic: &topics.mode_state,
        modes: [WATER_HEATER_MODE],
        temperature_command_topic: &topics.target_temp_command,
        temperature_state_topic: &topics.target_temp_state,
        current_temperature_topic: &topics.current_temp,
        availability_topic,
        payload_available: PAYLOAD_ONLINE,
        payload_not_available: PAYLOAD_OFFLINE,
        min_temp: w.min_temp,
        max_temp: w.max_temp,
        precision: 1.0,
        temperature_unit: "C",
        device: Device::new(config),
    };
    serde_json::to_string(&payload).expect("discovery payload is always serializable")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Config {
        Config::parse(include_str!("../config.xml.example")).unwrap()
    }

    #[test]
    fn discovery_payload_references_topics() {
        let config = example();
        let topics = Topics::new(&config);
        let json: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, &topics)).unwrap();

        assert_eq!(
            topics.discovery,
            "homeassistant/climate/vitodens222_thermo_01/config"
        );
        assert_eq!(json["temp_cmd_t"], "home/thermo1/set_temp");
        assert_eq!(json["avty_t"], "home/thermo1/status");
        assert_eq!(json["uniq_id"], "vitodens222_thermo_01");
        assert_eq!(json["modes"], serde_json::json!(["off", "heat"]));
    }

    #[test]
    fn water_heater_discovery_shares_device_and_availability() {
        let config = example();
        let w = config.water_heater_enabled().unwrap();
        let topics = WaterHeaterTopics::new(w);
        let climate: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, &Topics::new(&config))).unwrap();
        let json: serde_json::Value = serde_json::from_str(&water_heater_discovery_payload(
            &config,
            w,
            &topics,
            "home/thermo1/status",
        ))
        .unwrap();

        assert_eq!(
            topics.discovery,
            "homeassistant/water_heater/vitodens222_dhw_01/config"
        );
        assert_eq!(json["unique_id"], "vitodens222_dhw_01");
        assert_eq!(json["temperature_command_topic"], "home/dhw1/set_temp");
        assert_eq!(json["current_temperature_topic"], "home/dhw1/current_temp");
        assert_eq!(json["availability_topic"], "home/thermo1/status");
        assert_eq!(json["modes"], serde_json::json!(["gas"]));
        assert_eq!(json["precision"], 1.0);
        assert_eq!(json["device"], climate["device"]);
    }
}
