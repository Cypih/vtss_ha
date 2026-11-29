use serde::Serialize;
use serde_json::json;

use crate::config::{Config, FireplaceConfig, ThermostatConfig, WaterHeaterConfig};

pub const PAYLOAD_ONLINE: &str = "online";
pub const PAYLOAD_OFFLINE: &str = "offline";

/// HVAC modes advertised to Home Assistant. A boiler cannot cool.
pub const MODES: [&str; 2] = ["off", "heat"];

/// The only water heater mode: hot water is always heated by the gas boiler.
pub const WATER_HEATER_MODE: &str = "gas";

/// The only mode of hot water as a climate entity; it cannot be switched off.
pub const HOT_WATER_CLIMATE_MODE: &str = "heat";

/// All MQTT topics of one thermostat, derived once from its prefix. Availability
/// is the first thermostat's status topic, shared by every entity.
pub struct Topics {
    pub discovery: String,
    pub availability: String,
    pub mode_state: String,
    pub mode_command: String,
    pub target_temp_state: String,
    pub target_temp_command: String,
    pub current_temp: String,
    /// Climate action (`heating` / `idle`), with `boiler_status` only.
    pub action: String,
    pub burner: String,
    pub hot_water_heating: String,
    /// Outside temperature sensor (first thermostat only, with vcontrold).
    pub outside_temp: String,
}

impl Topics {
    pub fn new(config: &Config, t: &ThermostatConfig) -> Self {
        let p = &t.topic_prefix;
        Self {
            discovery: format!("homeassistant/climate/{}/config", t.unique_id),
            availability: format!("{}/status", config.thermostat().topic_prefix),
            mode_state: format!("{p}/mode"),
            mode_command: format!("{p}/set_mode"),
            target_temp_state: format!("{p}/target_temp"),
            target_temp_command: format!("{p}/set_temp"),
            current_temp: format!("{p}/current_temp"),
            action: format!("{p}/action"),
            burner: format!("{p}/burner"),
            hot_water_heating: format!("{p}/hot_water_heating"),
            outside_temp: format!("{p}/outside_temp"),
        }
    }
}

/// MQTT topics of the hot water entity. Availability is shared with the
/// thermostat, because one MQTT connection can only have one last will.
pub struct WaterHeaterTopics {
    /// Discovery topic of the configured entity type.
    pub discovery: String,
    /// Discovery topic of the other type, cleared so a switch leaves no stale entity.
    pub other_discovery: String,
    /// Climate action (`heating` / `idle`), as a climate entity with `boiler_status`.
    pub action: String,
    pub mode_state: String,
    pub target_temp_state: String,
    pub target_temp_command: String,
    pub current_temp: String,
}

impl WaterHeaterTopics {
    pub fn new(w: &WaterHeaterConfig) -> Self {
        let p = &w.topic_prefix;
        let water_heater = format!("homeassistant/water_heater/{}/config", w.unique_id);
        let climate = format!("homeassistant/climate/{}/config", w.unique_id);
        let (discovery, other_discovery) = if w.is_climate() {
            (climate, water_heater)
        } else {
            (water_heater, climate)
        };
        Self {
            discovery,
            other_discovery,
            action: format!("{p}/action"),
            mode_state: format!("{p}/mode"),
            target_temp_state: format!("{p}/target_temp"),
            target_temp_command: format!("{p}/set_temp"),
            current_temp: format!("{p}/current_temp"),
        }
    }
}

/// MQTT topics of the fireplace interlock entities.
pub struct FireplaceTopics {
    pub prefix: String,
    pub burning: String,
    pub overheat: String,
    pub burner_blocked: String,
    pub state: String,
    pub party_state: String,
    pub party_command: String,
    pub blocking_state: String,
    pub blocking_command: String,
    pub reheat_offset_state: String,
    pub reheat_offset_command: String,
}

impl FireplaceTopics {
    pub fn new(f: &FireplaceConfig) -> Self {
        let p = &f.topic_prefix;
        Self {
            prefix: p.clone(),
            burning: format!("{p}/burning"),
            overheat: format!("{p}/overheat"),
            burner_blocked: format!("{p}/burner_blocked"),
            state: format!("{p}/state"),
            party_state: format!("{p}/party"),
            party_command: format!("{p}/party/set"),
            blocking_state: format!("{p}/blocking"),
            blocking_command: format!("{p}/blocking/set"),
            reheat_offset_state: format!("{p}/reheat_offset"),
            reheat_offset_command: format!("{p}/reheat_offset/set"),
        }
    }
}

/// Device block shared by all entities, so Home Assistant groups them under one device.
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
            identifiers: [&config.thermostat().unique_id],
            name: format!("Thermostat Device {}", config.thermostat().name),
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
    #[serde(skip_serializing_if = "Option::is_none")]
    mode_cmd_t: Option<&'a str>,
    mode_stat_t: &'a str,
    temp_cmd_t: &'a str,
    temp_stat_t: &'a str,
    curr_temp_t: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    act_t: Option<&'a str>,
    avty_t: &'a str,
    pl_avail: &'a str,
    pl_not_avail: &'a str,
    min_temp: f32,
    max_temp: f32,
    temp_step: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    precision: Option<f32>,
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

pub fn discovery_payload(config: &Config, t: &ThermostatConfig, topics: &Topics) -> String {
    let payload = ClimateDiscovery {
        name: &t.name,
        uniq_id: &t.unique_id,
        mode_cmd_t: Some(&topics.mode_command),
        mode_stat_t: &topics.mode_state,
        temp_cmd_t: &topics.target_temp_command,
        temp_stat_t: &topics.target_temp_state,
        curr_temp_t: &topics.current_temp,
        act_t: config
            .boiler_status_enabled()
            .then_some(topics.action.as_str()),
        avty_t: &topics.availability,
        pl_avail: PAYLOAD_ONLINE,
        pl_not_avail: PAYLOAD_OFFLINE,
        min_temp: t.min_temp,
        max_temp: t.max_temp,
        temp_step: t.temp_step,
        precision: None,
        temp_unit: "C",
        modes: &MODES,
        device: Device::new(config),
    };
    serde_json::to_string(&payload).expect("discovery payload is always serializable")
}

/// Discovery messages (topic, payload) for the fireplace interlock entities.
pub fn fireplace_discovery(
    config: &Config,
    f: &FireplaceConfig,
    t: &FireplaceTopics,
    availability_topic: &str,
    states: &[&str],
) -> Vec<(String, String)> {
    let (offset_min, offset_max) = crate::fireplace::REHEAT_OFFSET_RANGE;
    let interlock_name = if f.is_active() {
        "Fireplace interlock"
    } else {
        "Fireplace interlock (shadow)"
    };
    let entities = [
        (
            "binary_sensor",
            "burning",
            json!({"name": "Fireplace burning", "state_topic": t.burning, "device_class": "heat"}),
        ),
        (
            "binary_sensor",
            "overheat",
            json!({"name": "Fireplace overheat", "state_topic": t.overheat, "device_class": "problem"}),
        ),
        (
            "binary_sensor",
            "burner_blocked",
            json!({"name": "Burner blocked", "state_topic": t.burner_blocked, "icon": "mdi:fire-off"}),
        ),
        (
            "sensor",
            "interlock",
            json!({"name": interlock_name, "state_topic": t.state, "device_class": "enum", "options": states}),
        ),
        (
            "switch",
            "party",
            json!({"name": "Party mode", "state_topic": t.party_state, "command_topic": t.party_command, "icon": "mdi:party-popper"}),
        ),
        (
            "switch",
            "blocking",
            json!({"name": "Block burner while fireplace burns", "state_topic": t.blocking_state,
                   "command_topic": t.blocking_command, "retain": true, "icon": "mdi:fireplace"}),
        ),
        (
            "number",
            "reheat_offset",
            json!({"name": "Hot water reheat offset", "state_topic": t.reheat_offset_state,
                   "command_topic": t.reheat_offset_command, "retain": true, "min": offset_min, "max": offset_max,
                   "step": 1, "unit_of_measurement": "°C", "mode": "box"}),
        ),
    ];
    entity_messages(config, &f.unique_id, availability_topic, entities)
}

/// Discovery messages for the burner and hot water heating binary sensors
/// (`boiler_status`). Their unique ids extend the thermostat's.
pub fn boiler_status_discovery(config: &Config, t: &Topics) -> Vec<(String, String)> {
    let entities = [
        (
            "binary_sensor",
            "burner",
            json!({"name": "Burner", "state_topic": t.burner, "device_class": "running", "icon": "mdi:fire"}),
        ),
        (
            "binary_sensor",
            "hot_water_heating",
            json!({"name": "Hot water heating", "state_topic": t.hot_water_heating,
                   "device_class": "running", "icon": "mdi:water-boiler"}),
        ),
    ];
    entity_messages(
        config,
        &config.thermostat().unique_id,
        &t.availability,
        entities,
    )
}

/// Discovery message for the outside temperature sensor (`getTempA`). Its
/// unique id extends the first thermostat's.
pub fn outside_temp_discovery(config: &Config, t: &Topics) -> (String, String) {
    let entity = (
        "sensor",
        "outside_temp",
        json!({"name": "Outside temperature", "state_topic": t.outside_temp,
               "device_class": "temperature", "state_class": "measurement",
               "unit_of_measurement": "°C"}),
    );
    entity_messages(
        config,
        &config.thermostat().unique_id,
        &t.availability,
        [entity],
    )
    .remove(0)
}

/// Adds unique id, availability and device to (component, key, payload) entities
/// and returns their (discovery topic, payload) messages.
fn entity_messages(
    config: &Config,
    base_unique_id: &str,
    availability_topic: &str,
    entities: impl IntoIterator<Item = (&'static str, &'static str, serde_json::Value)>,
) -> Vec<(String, String)> {
    let device = serde_json::to_value(Device::new(config)).expect("device is serializable");
    entities
        .into_iter()
        .map(|(component, key, mut payload)| {
            let unique_id = format!("{base_unique_id}_{key}");
            payload["unique_id"] = json!(unique_id);
            payload["availability_topic"] = json!(availability_topic);
            payload["payload_available"] = json!(PAYLOAD_ONLINE);
            payload["payload_not_available"] = json!(PAYLOAD_OFFLINE);
            payload["device"] = device.clone();
            (
                format!("homeassistant/{component}/{unique_id}/config"),
                payload.to_string(),
            )
        })
        .collect()
}

/// Discovery payload of the hot water entity, of the configured type.
pub fn hot_water_discovery_payload(
    config: &Config,
    w: &WaterHeaterConfig,
    topics: &WaterHeaterTopics,
    availability_topic: &str,
) -> String {
    if w.is_climate() {
        hot_water_climate_discovery_payload(config, w, topics, availability_topic)
    } else {
        water_heater_discovery_payload(config, w, topics, availability_topic)
    }
}

/// Hot water as a climate entity: same topics as the water heater, a fixed
/// `heat` mode without a mode command, and whole degrees.
fn hot_water_climate_discovery_payload(
    config: &Config,
    w: &WaterHeaterConfig,
    topics: &WaterHeaterTopics,
    availability_topic: &str,
) -> String {
    let payload = ClimateDiscovery {
        name: &w.name,
        uniq_id: &w.unique_id,
        mode_cmd_t: None,
        mode_stat_t: &topics.mode_state,
        temp_cmd_t: &topics.target_temp_command,
        temp_stat_t: &topics.target_temp_state,
        curr_temp_t: &topics.current_temp,
        act_t: config
            .boiler_status_enabled()
            .then_some(topics.action.as_str()),
        avty_t: availability_topic,
        pl_avail: PAYLOAD_ONLINE,
        pl_not_avail: PAYLOAD_OFFLINE,
        min_temp: w.min_temp,
        max_temp: w.max_temp,
        temp_step: 1.0,
        precision: Some(1.0),
        temp_unit: "C",
        modes: &[HOT_WATER_CLIMATE_MODE],
        device: Device::new(config),
    };
    serde_json::to_string(&payload).expect("discovery payload is always serializable")
}

fn water_heater_discovery_payload(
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
        let topics = Topics::new(&config, config.thermostat());
        let json: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, config.thermostat(), &topics))
                .unwrap();

        assert_eq!(
            topics.discovery,
            "homeassistant/climate/vitodens222_thermo_01/config"
        );
        assert_eq!(json["temp_cmd_t"], "home/thermo1/set_temp");
        assert_eq!(json["avty_t"], "home/thermo1/status");
        assert_eq!(json["uniq_id"], "vitodens222_thermo_01");
        assert_eq!(json["modes"], serde_json::json!(["off", "heat"]));
        assert!(
            json.get("act_t").is_none(),
            "no action without boiler_status"
        );
    }

    #[test]
    fn second_thermostat_has_own_topics_and_shares_device() {
        let config = Config::parse(&crate::config::example_with_second_thermostat()).unwrap();
        let a1 = &config.thermostats[1];
        let topics = Topics::new(&config, a1);
        let json: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, a1, &topics)).unwrap();
        let first: serde_json::Value = serde_json::from_str(&discovery_payload(
            &config,
            config.thermostat(),
            &Topics::new(&config, config.thermostat()),
        ))
        .unwrap();

        assert_eq!(
            topics.discovery,
            "homeassistant/climate/vitodens222_thermo_02/config"
        );
        assert_eq!(json["uniq_id"], "vitodens222_thermo_02");
        assert_eq!(json["temp_cmd_t"], "home/thermo2/set_temp");
        assert_eq!(json["curr_temp_t"], "home/thermo2/current_temp");
        assert_eq!(json["avty_t"], "home/thermo1/status");
        assert_eq!(json["device"], first["device"]);
    }

    #[test]
    fn outside_temp_sensor_is_on_the_shared_device() {
        let config = example();
        let topics = Topics::new(&config, config.thermostat());
        let (topic, payload) = outside_temp_discovery(&config, &topics);
        let json: serde_json::Value = serde_json::from_str(&payload).unwrap();
        let climate: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, config.thermostat(), &topics))
                .unwrap();

        assert_eq!(
            topic,
            "homeassistant/sensor/vitodens222_thermo_01_outside_temp/config"
        );
        assert_eq!(json["state_topic"], "home/thermo1/outside_temp");
        assert_eq!(json["device_class"], "temperature");
        assert_eq!(json["unit_of_measurement"], "°C");
        assert_eq!(json["availability_topic"], "home/thermo1/status");
        assert_eq!(json["device"], climate["device"]);
    }

    #[test]
    fn boiler_status_adds_action_and_binary_sensors() {
        let xml = include_str!("../config.xml.example").replace(
            "<boiler_status>false</boiler_status>",
            "<boiler_status>true</boiler_status>",
        );
        let config = Config::parse(&xml).unwrap();
        let topics = Topics::new(&config, config.thermostat());
        let climate: serde_json::Value =
            serde_json::from_str(&discovery_payload(&config, config.thermostat(), &topics))
                .unwrap();
        assert_eq!(climate["act_t"], "home/thermo1/action");

        let messages = boiler_status_discovery(&config, &topics);
        let discovery: Vec<&str> = messages.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            discovery,
            [
                "homeassistant/binary_sensor/vitodens222_thermo_01_burner/config",
                "homeassistant/binary_sensor/vitodens222_thermo_01_hot_water_heating/config",
            ]
        );
        let heating: serde_json::Value = serde_json::from_str(&messages[1].1).unwrap();
        assert_eq!(heating["state_topic"], "home/thermo1/hot_water_heating");
        assert_eq!(heating["availability_topic"], "home/thermo1/status");
        assert_eq!(heating["device"], climate["device"]);
    }

    #[test]
    fn fireplace_discovery_covers_all_entities() {
        let xml = include_str!("../config.xml.example").replace(
            "<enabled>false</enabled>\n        <mode>shadow</mode>",
            "<enabled>true</enabled>\n        <mode>shadow</mode>",
        );
        let config = Config::parse(&xml).unwrap();
        let f = config.fireplace_enabled().unwrap();
        let topics = FireplaceTopics::new(f);
        let messages = fireplace_discovery(&config, f, &topics, "home/thermo1/status", &["idle"]);

        let discovery: Vec<&str> = messages.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            discovery,
            [
                "homeassistant/binary_sensor/vitodens222_fireplace_01_burning/config",
                "homeassistant/binary_sensor/vitodens222_fireplace_01_overheat/config",
                "homeassistant/binary_sensor/vitodens222_fireplace_01_burner_blocked/config",
                "homeassistant/sensor/vitodens222_fireplace_01_interlock/config",
                "homeassistant/switch/vitodens222_fireplace_01_party/config",
                "homeassistant/switch/vitodens222_fireplace_01_blocking/config",
                "homeassistant/number/vitodens222_fireplace_01_reheat_offset/config",
            ]
        );
        let climate: serde_json::Value = serde_json::from_str(&discovery_payload(
            &config,
            config.thermostat(),
            &Topics::new(&config, config.thermostat()),
        ))
        .unwrap();
        for (_, payload) in &messages {
            let json: serde_json::Value = serde_json::from_str(payload).unwrap();
            assert_eq!(json["availability_topic"], "home/thermo1/status");
            assert_eq!(json["device"], climate["device"]);
        }
        let number: serde_json::Value = serde_json::from_str(&messages[6].1).unwrap();
        assert_eq!(number["command_topic"], "home/fireplace1/reheat_offset/set");
        assert_eq!(number["retain"], true);
        let interlock: serde_json::Value = serde_json::from_str(&messages[3].1).unwrap();
        assert_eq!(interlock["name"], "Fireplace interlock (shadow)");
    }

    #[test]
    fn water_heater_discovery_shares_device_and_availability() {
        let config = example();
        let w = config.water_heater_enabled().unwrap();
        let topics = WaterHeaterTopics::new(w);
        let climate: serde_json::Value = serde_json::from_str(&discovery_payload(
            &config,
            config.thermostat(),
            &Topics::new(&config, config.thermostat()),
        ))
        .unwrap();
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
        assert_eq!(
            topics.other_discovery,
            "homeassistant/climate/vitodens222_dhw_01/config"
        );
    }

    #[test]
    fn hot_water_as_climate_entity() {
        let xml = include_str!("../config.xml.example")
            .replace(
                "<entity_type>water_heater</entity_type>",
                "<entity_type>climate</entity_type>",
            )
            .replace(
                "<boiler_status>false</boiler_status>",
                "<boiler_status>true</boiler_status>",
            );
        let config = Config::parse(&xml).unwrap();
        let w = config.water_heater_enabled().unwrap();
        let topics = WaterHeaterTopics::new(w);
        assert_eq!(
            topics.discovery,
            "homeassistant/climate/vitodens222_dhw_01/config"
        );
        assert_eq!(
            topics.other_discovery,
            "homeassistant/water_heater/vitodens222_dhw_01/config"
        );
        let thermostat: serde_json::Value = serde_json::from_str(&discovery_payload(
            &config,
            config.thermostat(),
            &Topics::new(&config, config.thermostat()),
        ))
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&hot_water_discovery_payload(
            &config,
            w,
            &topics,
            "home/thermo1/status",
        ))
        .unwrap();

        assert_eq!(json["uniq_id"], "vitodens222_dhw_01");
        assert_eq!(json["temp_cmd_t"], "home/dhw1/set_temp");
        assert_eq!(json["curr_temp_t"], "home/dhw1/current_temp");
        assert_eq!(json["act_t"], "home/dhw1/action");
        assert_eq!(json["mode_stat_t"], "home/dhw1/mode");
        assert!(json.get("mode_cmd_t").is_none(), "mode is fixed");
        assert_eq!(json["modes"], serde_json::json!(["heat"]));
        assert_eq!(
            (json["min_temp"].as_f64(), json["max_temp"].as_f64()),
            (Some(10.0), Some(60.0))
        );
        assert_eq!(json["precision"], 1.0);
        assert_eq!(json["avty_t"], "home/thermo1/status");
        assert_eq!(json["device"], thermostat["device"]);
        assert!(thermostat.get("precision").is_none());
    }
}
