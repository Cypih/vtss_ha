mod config;
mod homeassistant;
mod vcontrold;

use anyhow::Result;
use log::{error, info, warn};
use rumqttc::{AsyncClient, Event, EventLoop, LastWill, MqttOptions, Outgoing, Packet, QoS};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep, timeout, Interval, MissedTickBehavior};

use config::Config;
use homeassistant::{Topics, MODES, PAYLOAD_OFFLINE, PAYLOAD_ONLINE};
use vcontrold::VcontroldClient;

const DEFAULT_CONFIG_PATH: &str = "config.xml";

/// What the MQTT event loop task reports to the application.
enum MqttEvent {
    Connected,
    Message { topic: String, payload: Vec<u8> },
}

struct Thermostat {
    client: AsyncClient,
    config: Config,
    topics: Topics,
    vcontrold: Option<VcontroldClient>,
    current_temp: f32,
    target_temp: f32,
    mode: String,
}

impl Thermostat {
    fn new(client: AsyncClient, config: Config) -> Self {
        let topics = Topics::new(&config);
        let vcontrold = config.vcontrold_enabled().map(VcontroldClient::new);
        let t = &config.thermostat;
        Self {
            current_temp: t.initial_current_temp,
            target_temp: t.initial_target_temp,
            mode: t.initial_mode.clone(),
            client,
            topics,
            vcontrold,
            config,
        }
    }

    /// Publish a retained message; failures only happen when the client is shutting down.
    async fn publish(&self, topic: &str, payload: impl Into<Vec<u8>>) {
        if let Err(e) = self
            .client
            .publish(topic, QoS::AtLeastOnce, true, payload)
            .await
        {
            error!("Failed to publish to {}: {}", topic, e);
        }
    }

    /// Runs after every (re)connect: the broker may have lost our session and retained state.
    async fn on_connected(&self) {
        info!("Connected to MQTT broker, announcing thermostat");
        let discovery = homeassistant::discovery_payload(&self.config, &self.topics);
        self.publish(&self.topics.discovery, discovery).await;
        self.publish(&self.topics.availability, PAYLOAD_ONLINE)
            .await;
        self.publish(&self.topics.mode_state, self.mode.as_str())
            .await;
        self.publish(&self.topics.current_temp, self.current_temp.to_string())
            .await;
        self.publish(&self.topics.target_temp_state, self.target_temp.to_string())
            .await;

        for topic in [&self.topics.mode_command, &self.topics.target_temp_command] {
            if let Err(e) = self.client.subscribe(topic, QoS::AtLeastOnce).await {
                error!("Failed to subscribe to {}: {}", topic, e);
            }
        }
        info!(
            "Listening for commands on {}/set_*",
            self.config.thermostat.topic_prefix
        );
    }

    async fn on_message(&mut self, topic: &str, payload: &[u8]) {
        let value = String::from_utf8_lossy(payload);
        let value = value.trim();
        if topic == self.topics.target_temp_command {
            self.set_target_temp(value).await;
        } else if topic == self.topics.mode_command {
            self.set_mode(value).await;
        } else {
            warn!("Ignoring message on unexpected topic {}", topic);
        }
    }

    async fn set_target_temp(&mut self, value: &str) {
        let t = &self.config.thermostat;
        let temp = match value.parse::<f32>() {
            Ok(temp) if (t.min_temp..=t.max_temp).contains(&temp) => temp,
            _ => {
                warn!(
                    "Rejected target temperature '{}' (allowed {}..{})",
                    value, t.min_temp, t.max_temp
                );
                return;
            }
        };
        info!("Target temperature requested: {}°C", temp);

        if let Some(vclient) = &self.vcontrold {
            if let Err(e) = vclient.set_target_temp(temp).await {
                error!("Failed to set temperature on heater: {:#}", e);
                // Re-publish the unchanged setpoint so Home Assistant reverts its UI.
                self.publish(&self.topics.target_temp_state, self.target_temp.to_string())
                    .await;
                return;
            }
            info!("Heater setpoint set to {}°C", temp);
        }

        self.target_temp = temp;
        self.publish(&self.topics.target_temp_state, temp.to_string())
            .await;
    }

    /// The mode is only mirrored back to Home Assistant; it is not sent to the heater.
    async fn set_mode(&mut self, value: &str) {
        if !MODES.contains(&value) {
            warn!("Rejected unsupported mode '{}'", value);
            return;
        }
        info!("Mode requested: {}", value);
        self.mode = value.to_owned();
        self.publish(&self.topics.mode_state, value).await;
    }

    async fn poll_heater(&mut self) {
        let Some(vclient) = &self.vcontrold else {
            return;
        };
        let r = vclient.read_all().await;
        info!(
            "Heater: flow {}, setpoint {}, outside {}, mode {}",
            fmt_temp(r.current_temp),
            fmt_temp(r.target_temp),
            fmt_temp(r.outside_temp),
            r.mode.as_deref().unwrap_or("n/a")
        );

        if let Some(current) = r.current_temp {
            self.current_temp = current;
            self.publish(&self.topics.current_temp, current.to_string())
                .await;
        }
        if let Some(target) = r.target_temp {
            self.target_temp = target;
            self.publish(&self.topics.target_temp_state, target.to_string())
                .await;
        }
    }

    async fn go_offline(&self) {
        self.publish(&self.topics.availability, PAYLOAD_OFFLINE)
            .await;
        if let Err(e) = self.client.disconnect().await {
            error!("Failed to disconnect: {}", e);
        }
    }
}

/// Drives the rumqttc event loop (which also handles reconnects) and forwards
/// what the application cares about. Ends once a disconnect has been sent.
async fn run_event_loop(mut eventloop: EventLoop, tx: mpsc::UnboundedSender<MqttEvent>) {
    loop {
        let event = match eventloop.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => MqttEvent::Connected,
            Ok(Event::Incoming(Packet::Publish(p))) => MqttEvent::Message {
                topic: p.topic,
                payload: p.payload.to_vec(),
            },
            Ok(Event::Outgoing(Outgoing::Disconnect)) => return,
            Ok(_) => continue,
            Err(e) => {
                error!("MQTT connection error: {} (retrying in 5s)", e);
                sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        if tx.send(event).is_err() {
            return;
        }
    }
}

fn fmt_temp(t: Option<f32>) -> String {
    t.map_or_else(|| "n/a".to_owned(), |t| format!("{t:.1}°C"))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

async fn next_poll(ticker: &mut Option<Interval>) {
    match ticker {
        Some(t) => {
            t.tick().await;
        }
        None => std::future::pending().await,
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let config_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));
    let config = Config::load(&config_path)?;

    info!("=== Vitodens 222 HA MQTT Thermostat ===");
    info!("Config: {}", config_path.display());
    info!("MQTT broker: {}:{}", config.mqtt.host, config.mqtt.port);

    let mut ticker = match config.vcontrold_enabled() {
        Some(v) => {
            info!(
                "vcontrold enabled: circuit {}, polling every {}s",
                v.circuit, v.poll_interval_secs
            );
            let mut t = interval(Duration::from_secs(v.poll_interval_secs));
            t.set_missed_tick_behavior(MissedTickBehavior::Delay);
            Some(t)
        }
        None => {
            info!("vcontrold disabled, using static initial values");
            None
        }
    };

    let mut options = MqttOptions::new(&config.mqtt.client_id, &config.mqtt.host, config.mqtt.port);
    options.set_credentials(&config.mqtt.username, &config.mqtt.password);
    options.set_keep_alive(Duration::from_secs(30));
    // Lets Home Assistant mark the entity unavailable if we die without a clean shutdown.
    options.set_last_will(LastWill::new(
        format!("{}/status", config.thermostat.topic_prefix),
        PAYLOAD_OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));

    let (client, eventloop) = AsyncClient::new(options, 32);
    let (tx, mut events) = mpsc::unbounded_channel();
    let event_task = tokio::spawn(run_event_loop(eventloop, tx));

    let mut thermostat = Thermostat::new(client, config);
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(MqttEvent::Connected) => thermostat.on_connected().await,
                Some(MqttEvent::Message { topic, payload }) => thermostat.on_message(&topic, &payload).await,
                None => anyhow::bail!("MQTT event loop stopped unexpectedly"),
            },
            _ = next_poll(&mut ticker) => thermostat.poll_heater().await,
            _ = &mut shutdown => break,
        }
    }

    info!("Shutting down");
    thermostat.go_offline().await;
    let _ = timeout(Duration::from_secs(3), event_task).await;
    Ok(())
}
