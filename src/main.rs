mod vcontrold;

use anyhow::{Context, Result};
use log::{error, info, warn};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::{interval, sleep};
use vcontrold::VcontroldClient;

#[derive(Debug, Deserialize)]
struct Config {
    mqtt: MqttConfig,
    thermostat: ThermostatConfig,
    device: DeviceConfig,
    vcontrold: Option<VcontroldConfig>,
}

#[derive(Debug, Deserialize, Clone)]
struct VcontroldConfig {
    enabled: bool,
    vclient_path: String,
    host: String,
    port: u16,
    circuit: String,
    poll_interval_secs: u64,
}

#[derive(Debug, Deserialize)]
struct MqttConfig {
    host: String,
    port: u16,
    username: String,
    password: String,
    client_id: String,
}

#[derive(Debug, Deserialize)]
struct ThermostatConfig {
    name: String,
    unique_id: String,
    topic_prefix: String,
    min_temp: f32,
    max_temp: f32,
    temp_step: f32,
    initial_current_temp: f32,
    initial_target_temp: f32,
    initial_mode: String,
}

#[derive(Debug, Deserialize)]
struct DeviceConfig {
    manufacturer: String,
    model: String,
    sw_version: String,
}

#[derive(Debug, Serialize)]
struct DiscoveryPayload {
    name: String,
    #[serde(rename = "uniq_id")]
    unique_id: String,
    #[serde(rename = "mode_cmd_t")]
    mode_command_topic: String,
    #[serde(rename = "mode_stat_t")]
    mode_state_topic: String,
    #[serde(rename = "temp_cmd_t")]
    temperature_command_topic: String,
    #[serde(rename = "temp_stat_t")]
    temperature_state_topic: String,
    #[serde(rename = "curr_temp_t")]
    current_temperature_topic: String,
    #[serde(rename = "avty_t")]
    availability_topic: String,
    #[serde(rename = "pl_avail")]
    payload_available: String,
    #[serde(rename = "pl_not_avail")]
    payload_not_available: String,
    min_temp: f32,
    max_temp: f32,
    temp_step: f32,
    modes: Vec<String>,
    device: DeviceInfo,
}

#[derive(Debug, Serialize)]
struct DeviceInfo {
    identifiers: Vec<String>,
    name: String,
    manufacturer: String,
    model: String,
    sw_version: String,
}

#[derive(Clone)]
struct ThermostatState {
    current_temp: f32,
    target_temp: f32,
    mode: String,
}

fn load_config(path: &str) -> Result<Config> {
    let xml_content = fs::read_to_string(path)
        .context(format!("Failed to read config file: {}", path))?;
    let config: Config = serde_xml_rs::from_str(&xml_content)
        .context("Failed to parse XML config")?;
    Ok(config)
}

async fn publish_discovery(client: &AsyncClient, config: &Config) -> Result<()> {
    let discovery_topic = format!(
        "homeassistant/climate/{}/config",
        config.thermostat.unique_id
    );

    let discovery_payload = DiscoveryPayload {
        name: config.thermostat.name.clone(),
        unique_id: config.thermostat.unique_id.clone(),
        mode_command_topic: format!("{}/set_mode", config.thermostat.topic_prefix),
        mode_state_topic: format!("{}/mode", config.thermostat.topic_prefix),
        temperature_command_topic: format!("{}/set_temp", config.thermostat.topic_prefix),
        temperature_state_topic: format!("{}/target_temp", config.thermostat.topic_prefix),
        current_temperature_topic: format!("{}/current_temp", config.thermostat.topic_prefix),
        availability_topic: format!("{}/status", config.thermostat.topic_prefix),
        payload_available: "online".to_string(),
        payload_not_available: "offline".to_string(),
        min_temp: config.thermostat.min_temp,
        max_temp: config.thermostat.max_temp,
        temp_step: config.thermostat.temp_step,
        modes: vec!["off".to_string(), "heat".to_string(), "cool".to_string()],
        device: DeviceInfo {
            identifiers: vec![config.thermostat.unique_id.clone()],
            name: format!("Thermostat Device {}", config.thermostat.name),
            manufacturer: config.device.manufacturer.clone(),
            model: config.device.model.clone(),
            sw_version: config.device.sw_version.clone(),
        },
    };

    let payload = serde_json::to_string(&discovery_payload)
        .context("Failed to serialize discovery payload")?;

    client
        .publish(&discovery_topic, QoS::AtLeastOnce, true, payload)
        .await
        .context("Failed to publish discovery message")?;

    info!("[+] Published MQTT Discovery to: {}", discovery_topic);
    Ok(())
}

async fn publish_availability(client: &AsyncClient, config: &Config, online: bool) -> Result<()> {
    let topic = format!("{}/status", config.thermostat.topic_prefix);
    let payload = if online { "online" } else { "offline" };

    client
        .publish(&topic, QoS::AtLeastOnce, true, payload)
        .await
        .context("Failed to publish availability")?;

    info!("[+] Set availability={}", payload);
    Ok(())
}

async fn publish_state(
    client: &AsyncClient,
    config: &Config,
    state: &ThermostatState,
) -> Result<()> {
    // Publish mode
    let mode_topic = format!("{}/mode", config.thermostat.topic_prefix);
    client
        .publish(&mode_topic, QoS::AtLeastOnce, true, state.mode.as_bytes())
        .await?;
    info!("[+] Published mode: {}", state.mode);

    // Publish current temperature
    let current_temp_topic = format!("{}/current_temp", config.thermostat.topic_prefix);
    client
        .publish(
            &current_temp_topic,
            QoS::AtLeastOnce,
            true,
            state.current_temp.to_string(),
        )
        .await?;
    info!("[+] Published current temperature: {}", state.current_temp);

    // Publish target temperature
    let target_temp_topic = format!("{}/target_temp", config.thermostat.topic_prefix);
    client
        .publish(
            &target_temp_topic,
            QoS::AtLeastOnce,
            true,
            state.target_temp.to_string(),
        )
        .await?;
    info!("[+] Published target temperature: {}", state.target_temp);

    Ok(())
}

async fn handle_incoming_message(
    client: &AsyncClient,
    config: &Config,
    state: &mut ThermostatState,
    topic: &str,
    payload: &[u8],
    vcontrold_client: &Option<Arc<VcontroldClient>>,
) -> Result<()> {
    let set_temp_topic = format!("{}/set_temp", config.thermostat.topic_prefix);
    let set_mode_topic = format!("{}/set_mode", config.thermostat.topic_prefix);

    match topic {
        t if t == set_temp_topic => {
            let temp_str = String::from_utf8_lossy(payload);
            match temp_str.trim().parse::<f32>() {
                Ok(temp) => {
                    info!("[CMD] New target temperature requested: {}", temp);
                    state.target_temp = temp;

                    // Set temperature via vcontrold if available
                    if let Some(vclient) = vcontrold_client {
                        match vclient.set_target_temp(temp) {
                            Ok(_) => info!("[VControl] Temperature set to {}°C", temp),
                            Err(e) => error!("[VControl] Failed to set temperature: {}", e),
                        }
                    }

                    // Publish updated state
                    let target_temp_topic = format!("{}/target_temp", config.thermostat.topic_prefix);
                    client
                        .publish(
                            &target_temp_topic,
                            QoS::AtLeastOnce,
                            true,
                            temp.to_string(),
                        )
                        .await?;
                }
                Err(e) => {
                    warn!("[WARN] Invalid temperature value: {} - {}", temp_str, e);
                }
            }
        }
        t if t == set_mode_topic => {
            let mode = String::from_utf8_lossy(payload).trim().to_string();
            info!("[CMD] Mode requested: {}", mode);
            state.mode = mode.clone();

            // Publish updated state
            let mode_topic = format!("{}/mode", config.thermostat.topic_prefix);
            client
                .publish(&mode_topic, QoS::AtLeastOnce, true, mode.as_bytes())
                .await?;
        }
        _ => {
            warn!("[WARN] Unknown topic: {}", topic);
        }
    }

    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();

    info!("=== Vitodens 222 HA MQTT Thermostat ===");

    // Load configuration
    let config = load_config("config.xml")?;
    info!("Configuration loaded successfully");
    info!("MQTT Broker: {}:{}", config.mqtt.host, config.mqtt.port);
    info!("Thermostat: {}", config.thermostat.name);

    // Create vcontrold client if enabled
    let vcontrold_client: Option<Arc<VcontroldClient>> = if let Some(ref vcfg) = config.vcontrold {
        if vcfg.enabled {
            let client = VcontroldClient::new(
                vcfg.vclient_path.clone(),
                vcfg.host.clone(),
                vcfg.port,
                vcfg.circuit.clone(),
            );
            info!("[VControl] Enabled - Circuit: {}, Poll interval: {}s",
                  vcfg.circuit, vcfg.poll_interval_secs);
            Some(Arc::new(client))
        } else {
            info!("[VControl] Disabled in configuration");
            None
        }
    } else {
        info!("[VControl] Not configured");
        None
    };

    // Setup MQTT options
    let mut mqttoptions = MqttOptions::new(
        &config.mqtt.client_id,
        &config.mqtt.host,
        config.mqtt.port,
    );
    mqttoptions.set_credentials(&config.mqtt.username, &config.mqtt.password);
    mqttoptions.set_keep_alive(Duration::from_secs(30));

    // Create MQTT client
    let (client, mut eventloop) = AsyncClient::new(mqttoptions, 10);

    // Initial state
    let mut state = ThermostatState {
        current_temp: config.thermostat.initial_current_temp,
        target_temp: config.thermostat.initial_target_temp,
        mode: config.thermostat.initial_mode.clone(),
    };

    // Clone client for the publishing task
    let client_clone = client.clone();
    let config_clone = config;
    let initial_state = ThermostatState {
        current_temp: state.current_temp,
        target_temp: state.target_temp,
        mode: state.mode.clone(),
    };

    // Spawn task to handle initial setup and subscriptions
    tokio::spawn(async move {
        // Wait a bit for connection
        sleep(Duration::from_secs(2)).await;

        // Publish discovery
        if let Err(e) = publish_discovery(&client_clone, &config_clone).await {
            error!("Failed to publish discovery: {}", e);
            return;
        }

        // Publish availability
        if let Err(e) = publish_availability(&client_clone, &config_clone, true).await {
            error!("Failed to publish availability: {}", e);
            return;
        }

        // Publish initial state
        if let Err(e) = publish_state(&client_clone, &config_clone, &initial_state).await {
            error!("Failed to publish initial state: {}", e);
            return;
        }

        // Subscribe to command topics
        let set_temp_topic = format!("{}/set_temp", config_clone.thermostat.topic_prefix);
        let set_mode_topic = format!("{}/set_mode", config_clone.thermostat.topic_prefix);

        if let Err(e) = client_clone.subscribe(&set_temp_topic, QoS::AtLeastOnce).await {
            error!("Failed to subscribe to {}: {}", set_temp_topic, e);
            return;
        }
        info!("[+] Subscribed to: {}", set_temp_topic);

        if let Err(e) = client_clone.subscribe(&set_mode_topic, QoS::AtLeastOnce).await {
            error!("Failed to subscribe to {}: {}", set_mode_topic, e);
            return;
        }
        info!("[+] Subscribed to: {}", set_mode_topic);

        info!("");
        info!("[+] Ready. Listening for commands from HA...");
    });

    // Spawn temperature polling task if vcontrold is enabled
    if let Some(ref vclient) = vcontrold_client {
        let vclient_clone = vclient.clone();
        let client_clone = client.clone();
        let config_clone = load_config("config.xml")?;
        let poll_interval_secs = config_clone.vcontrold.as_ref()
            .map(|v| v.poll_interval_secs)
            .unwrap_or(60);
        let state_mutex = Arc::new(Mutex::new(state.clone()));
        let state_mutex_clone = state_mutex.clone();

        tokio::spawn(async move {
            let mut timer = interval(Duration::from_secs(poll_interval_secs));
            // Wait for initial connection
            sleep(Duration::from_secs(5)).await;

            info!("[VControl] Starting temperature polling task...");

            loop {
                timer.tick().await;

                match vclient_clone.get_all_temps() {
                    Ok(temp_data) => {
                        let mut state_guard = state_mutex_clone.lock().await;

                        // Update current temperature
                        if let Some(current) = temp_data.current_temp {
                            state_guard.current_temp = current;
                            let topic = format!("{}/current_temp", config_clone.thermostat.topic_prefix);
                            if let Err(e) = client_clone
                                .publish(&topic, QoS::AtLeastOnce, true, current.to_string())
                                .await
                            {
                                error!("[VControl] Failed to publish current temp: {}", e);
                            } else {
                                info!("[VControl] Current temp: {:.1}°C", current);
                            }
                        }

                        // Update target temperature
                        if let Some(target) = temp_data.target_temp {
                            state_guard.target_temp = target;
                            let topic = format!("{}/target_temp", config_clone.thermostat.topic_prefix);
                            if let Err(e) = client_clone
                                .publish(&topic, QoS::AtLeastOnce, true, target.to_string())
                                .await
                            {
                                error!("[VControl] Failed to publish target temp: {}", e);
                            } else {
                                info!("[VControl] Target temp: {:.1}°C", target);
                            }
                        }

                        // Log outside temperature
                        if let Some(outside) = temp_data.outside_temp {
                            info!("[VControl] Outside temp: {:.1}°C", outside);
                        }

                        // Log mode
                        if let Some(ref mode) = temp_data.mode {
                            info!("[VControl] Mode: {}", mode);
                        }
                    }
                    Err(e) => {
                        error!("[VControl] Failed to poll temperatures: {}", e);
                    }
                }
            }
        });
    }

    // Load config again for event loop
    let config = load_config("config.xml")?;

    // Event loop
    loop {
        match eventloop.poll().await {
            Ok(Event::Incoming(Packet::Publish(p))) => {
                let topic = p.topic.clone();
                let payload = p.payload.to_vec();

                if let Err(e) =
                    handle_incoming_message(&client, &config, &mut state, &topic, &payload, &vcontrold_client).await
                {
                    error!("Error handling message: {}", e);
                }
            }
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                info!("Connected to MQTT broker");
            }
            Ok(_) => {}
            Err(e) => {
                error!("MQTT error: {}", e);
                sleep(Duration::from_secs(5)).await;
            }
        }
    }
}
