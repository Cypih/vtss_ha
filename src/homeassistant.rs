use serde::Serialize;

use crate::config::Config;

pub const PAYLOAD_ONLINE: &str = "online";
pub const PAYLOAD_OFFLINE: &str = "offline";

/// HVAC modes advertised to Home Assistant. A boiler cannot cool.
pub const MODES: [&str; 2] = ["off", "heat"];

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

/// MQTT discovery payload for a climate entity (abbreviated keys).
#[derive(Debug, Serialize)]
struct Discovery<'a> {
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

#[derive(Debug, Serialize)]
struct Device<'a> {
    identifiers: [&'a str; 1],
    name: String,
    manufacturer: &'a str,
    model: &'a str,
    sw_version: &'a str,
}

pub fn discovery_payload(config: &Config, topics: &Topics) -> String {
    let t = &config.thermostat;
    let payload = Discovery {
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
        device: Device {
            identifiers: [&t.unique_id],
            name: format!("Thermostat Device {}", t.name),
            manufacturer: &config.device.manufacturer,
            model: &config.device.model,
            sw_version: &config.device.sw_version,
        },
    };
    serde_json::to_string(&payload).expect("discovery payload is always serializable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_payload_references_topics() {
        let config = Config::parse(include_str!("../config.xml.example")).unwrap();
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
}
