mod config;
mod fireplace;
mod gpio;
mod homeassistant;
mod mqtt;
mod vcontrold;

use anyhow::Result;
use log::{debug, error, info, warn};
use rumqttc::{AsyncClient, Event, EventLoop, LastWill, MqttOptions, Outgoing, Packet, QoS};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep, timeout, Interval, MissedTickBehavior};

use config::{Config, ThermostatConfig};
use fireplace::Fireplace;
use homeassistant::{
    Topics, WaterHeaterTopics, HOT_WATER_CLIMATE_MODE, MODES, PAYLOAD_OFFLINE, PAYLOAD_ONLINE,
    WATER_HEATER_MODE,
};
use mqtt::{on_off, publish, subscribe};
use vcontrold::{
    needs_confirmation, readings_agree, Circuit, Reading, Value, Valve, VcontroldClient,
};

const DEFAULT_CONFIG_PATH: &str = "config.xml";

/// What the MQTT event loop task reports to the application.
enum MqttEvent {
    Connected,
    Message { topic: String, payload: Vec<u8> },
}

/// The optional hot water (water_heater) entity.
struct HotWater {
    topics: WaterHeaterTopics,
    discovery: String,
    /// Published as a climate entity (with an action) instead of a water_heater.
    climate: bool,
    min_temp: f32,
    max_temp: f32,
}

impl HotWater {
    fn mode(&self) -> &'static str {
        if self.climate {
            HOT_WATER_CLIMATE_MODE
        } else {
            WATER_HEATER_MODE
        }
    }
}

/// One heating circuit as a Home Assistant climate entity.
struct Thermostat {
    /// None only without vcontrold, when nothing is read from or set on the boiler.
    circuit: Option<Circuit>,
    topics: Topics,
    discovery: String,
    /// Current temperature from the Vitotrol room sensor instead of the flow.
    room_temp: bool,
    min_temp: f32,
    max_temp: f32,
    current_temp: f32,
    target_temp: f32,
    mode: String,
    boiler_mode: Option<String>,
}

impl Thermostat {
    fn new(config: &Config, t: &ThermostatConfig) -> Self {
        let topics = Topics::new(config, t);
        Self {
            circuit: config.circuit_of(t),
            discovery: homeassistant::discovery_payload(config, t, &topics),
            topics,
            room_temp: t.shows_room_temp(),
            min_temp: t.min_temp,
            max_temp: t.max_temp,
            current_temp: t.initial_current_temp,
            target_temp: t.initial_target_temp,
            mode: t.initial_mode.clone(),
            boiler_mode: None,
        }
    }

    /// Name used in log messages.
    fn label(&self) -> &'static str {
        self.circuit.map_or("thermostat", Circuit::as_str)
    }

    /// What one poll reads for this circuit.
    fn readings(&self) -> Option<[Reading; 3]> {
        let c = self.circuit?;
        let current = if self.room_temp {
            Reading::RoomTemp(c)
        } else {
            Reading::FlowTemp(c)
        };
        Some([current, Reading::RoomSetpoint(c), Reading::Mode(c)])
    }
}

/// Bridges the heating circuits (climate entities), hot water (water_heater
/// entity) and the fireplace interlock between vcontrold, GPIO and Home Assistant.
struct Bridge {
    client: AsyncClient,
    config: Config,
    /// One per heating circuit. The first one's topics also hold the shared
    /// status topic and the boiler-wide burner and hot water heating sensors.
    thermostats: Vec<Thermostat>,
    vcontrold: Option<VcontroldClient>,
    outside_temp: Option<f32>,
    hot_water: Option<HotWater>,
    hot_water_temp: Option<f32>,
    hot_water_setpoint: Option<f32>,
    fireplace: Option<Fireplace>,
    /// Burner and 3-way valve, read only with `boiler_status`.
    burner_on: Option<bool>,
    valve: Option<Valve>,
    /// Readings of the current poll that are still to be done, one vclient call each.
    poll_queue: VecDeque<Reading>,
    /// A changed value waiting for the second read that confirms it.
    unconfirmed: Option<(Reading, Value)>,
    /// The last accepted value of each reading, to spot changes.
    accepted: HashMap<Reading, Value>,
}

/// What the boiler is doing: (hot water heating, climate action). The burner
/// heats the hot water tank when the valve is in the hot water position, and
/// the heating circuits otherwise.
fn boiler_activity(burner_on: bool, valve: Valve) -> (bool, &'static str) {
    let hot_water = burner_on && valve == Valve::HotWater;
    let action = if burner_on && !hot_water {
        "heating"
    } else {
        "idle"
    };
    (hot_water, action)
}

/// Parse a setpoint sent by Home Assistant and check it against the allowed range.
fn parse_setpoint(value: &str, min: f32, max: f32) -> Option<f32> {
    value
        .parse::<f32>()
        .ok()
        .filter(|t| (min..=max).contains(t))
}

impl Bridge {
    fn new(client: AsyncClient, config: Config) -> Result<Self> {
        let thermostats: Vec<Thermostat> = config
            .thermostats
            .iter()
            .map(|t| Thermostat::new(&config, t))
            .collect();
        let availability = thermostats[0].topics.availability.clone();
        let vcontrold = config.vcontrold_enabled().map(VcontroldClient::new);
        let hot_water = config.water_heater_enabled().map(|w| {
            let wh_topics = WaterHeaterTopics::new(w);
            HotWater {
                discovery: homeassistant::hot_water_discovery_payload(
                    &config,
                    w,
                    &wh_topics,
                    &availability,
                ),
                topics: wh_topics,
                climate: w.is_climate(),
                min_temp: w.min_temp,
                max_temp: w.max_temp,
            }
        });
        let fireplace = config
            .fireplace_enabled()
            .map(|f| Fireplace::new(&config, f, &availability))
            .transpose()?;
        Ok(Self {
            client,
            thermostats,
            vcontrold,
            outside_temp: None,
            hot_water,
            hot_water_temp: None,
            hot_water_setpoint: None,
            fireplace,
            burner_on: None,
            valve: None,
            poll_queue: VecDeque::new(),
            unconfirmed: None,
            accepted: HashMap::new(),
            config,
        })
    }

    /// Topics of the first thermostat: status topic and boiler-wide sensors.
    fn main_topics(&self) -> &Topics {
        &self.thermostats[0].topics
    }

    /// Runs after every (re)connect: the broker may have lost our session and retained state.
    async fn on_connected(&mut self) {
        info!("Connected to MQTT broker, announcing entities");
        let c = &self.client;
        for th in &self.thermostats {
            let t = &th.topics;
            publish(c, &t.discovery, th.discovery.as_str()).await;
            publish(c, &t.mode_state, th.mode.as_str()).await;
            publish(c, &t.current_temp, th.current_temp.to_string()).await;
            publish(c, &t.target_temp_state, th.target_temp.to_string()).await;
            subscribe(c, &t.mode_command).await;
            subscribe(c, &t.target_temp_command).await;
            info!(
                "Thermostat {} commands on {} and {}",
                th.label(),
                t.target_temp_command,
                t.mode_command
            );
        }
        let t = self.main_topics();
        publish(c, &t.availability, PAYLOAD_ONLINE).await;

        if self.vcontrold.is_some() {
            let (topic, payload) = homeassistant::outside_temp_discovery(&self.config, t);
            publish(c, &topic, payload).await;
            if let Some(outside) = self.outside_temp {
                publish(c, &t.outside_temp, outside.to_string()).await;
            }
        }

        if let Some(hw) = &self.hot_water {
            // An empty retained config removes the entity of the other type, so
            // switching entity_type does not leave a stale entity behind.
            publish(c, &hw.topics.other_discovery, "").await;
            publish(c, &hw.topics.discovery, hw.discovery.as_str()).await;
            publish(c, &hw.topics.mode_state, hw.mode()).await;
            if let Some(current) = self.hot_water_temp {
                publish(c, &hw.topics.current_temp, current.to_string()).await;
            }
            if let Some(target) = self.hot_water_setpoint {
                publish(c, &hw.topics.target_temp_state, target.to_string()).await;
            }
            subscribe(c, &hw.topics.target_temp_command).await;
            info!("Hot water commands on {}", hw.topics.target_temp_command);
        }

        if self.config.boiler_status_enabled() {
            for (topic, payload) in homeassistant::boiler_status_discovery(&self.config, t) {
                publish(c, &topic, payload).await;
            }
            if let Some(on) = self.burner_on {
                publish(c, &t.burner, on_off(on)).await;
            }
            self.publish_activity().await;
        }

        if let Some(fp) = self.fireplace.as_mut() {
            fp.on_connected(c).await;
        }
    }

    async fn on_message(&mut self, topic: &str, payload: &[u8]) {
        let value = String::from_utf8_lossy(payload);
        let value = value.trim();
        if let Some(i) = self
            .thermostats
            .iter()
            .position(|th| topic == th.topics.target_temp_command)
        {
            self.set_target_temp(i, value).await;
        } else if let Some(i) = self
            .thermostats
            .iter()
            .position(|th| topic == th.topics.mode_command)
        {
            self.set_mode(i, value).await;
        } else if self
            .hot_water
            .as_ref()
            .is_some_and(|hw| topic == hw.topics.target_temp_command)
        {
            self.set_hot_water_temp(value).await;
        } else if let Some(fp) = self.fireplace.as_mut() {
            if !fp
                .on_message(&self.client, self.vcontrold.as_ref(), topic, value)
                .await
            {
                warn!("Ignoring message on unexpected topic {}", topic);
            }
        } else {
            warn!("Ignoring message on unexpected topic {}", topic);
        }
    }

    async fn set_target_temp(&mut self, i: usize, value: &str) {
        let th = &self.thermostats[i];
        let Some(temp) = parse_setpoint(value, th.min_temp, th.max_temp) else {
            warn!(
                "{}: rejected target temperature '{}' (allowed {}..{})",
                th.label(),
                value,
                th.min_temp,
                th.max_temp
            );
            return;
        };
        info!("{}: target temperature requested: {}°C", th.label(), temp);

        if let (Some(vclient), Some(circuit)) = (&self.vcontrold, th.circuit) {
            if let Err(e) = vclient.set_target_temp(circuit, temp).await {
                error!(
                    "{}: failed to set temperature on heater: {:#}",
                    th.label(),
                    e
                );
                // Re-publish the unchanged setpoint so Home Assistant reverts its UI.
                publish(
                    &self.client,
                    &th.topics.target_temp_state,
                    th.target_temp.to_string(),
                )
                .await;
                return;
            }
            info!("{}: heater setpoint set to {}°C", th.label(), temp);
            self.accepted
                .insert(Reading::RoomSetpoint(circuit), Value::Temp(temp));
        }

        let th = &mut self.thermostats[i];
        th.target_temp = temp;
        publish(&self.client, &th.topics.target_temp_state, temp.to_string()).await;
    }

    /// The mode is only mirrored back to Home Assistant; it is not sent to the heater.
    async fn set_mode(&mut self, i: usize, value: &str) {
        if !MODES.contains(&value) {
            warn!("Rejected unsupported mode '{}'", value);
            return;
        }
        let th = &mut self.thermostats[i];
        info!("{}: mode requested: {}", th.label(), value);
        th.mode = value.to_owned();
        publish(&self.client, &th.topics.mode_state, value).await;
    }

    async fn set_hot_water_temp(&mut self, value: &str) {
        let Some(hw) = &self.hot_water else {
            return;
        };
        let Some(temp) = parse_setpoint(value, hw.min_temp, hw.max_temp) else {
            warn!(
                "Rejected hot water temperature '{}' (allowed {}..{})",
                value, hw.min_temp, hw.max_temp
            );
            return;
        };
        // The boiler stores whole degrees; the config check keeps this within 0..=95.
        let temp = temp.round();
        info!("Hot water setpoint requested: {}°C", temp);

        if let Some(vclient) = &self.vcontrold {
            if let Err(e) = vclient.set_hot_water_temp(temp as u8).await {
                error!("Failed to set hot water temperature on heater: {:#}", e);
                if let Some(old) = self.hot_water_setpoint {
                    publish(&self.client, &hw.topics.target_temp_state, old.to_string()).await;
                }
                return;
            }
            info!("Hot water setpoint set to {}°C", temp);
        }

        self.hot_water_setpoint = Some(temp);
        self.accepted
            .insert(Reading::HotWaterSetpoint, Value::Temp(temp));
        publish(&self.client, &hw.topics.target_temp_state, temp.to_string()).await;
    }

    /// Start a poll: queue every reading the enabled entities need.
    fn queue_poll(&mut self) {
        if self.vcontrold.is_none() {
            return;
        }
        if self.poll_pending() {
            debug!("Previous poll still running, skipping this one");
            return;
        }
        // The fireplace interlock needs hot water values (even without the water_heater
        // entity) and party mode; read those first so it has data soon after startup.
        if self.fireplace.is_some() {
            self.poll_queue.extend([
                Reading::HotWaterSetpoint,
                Reading::HotWaterTemp,
                Reading::PartyMode,
            ]);
        }
        self.poll_queue.extend(
            self.thermostats
                .iter()
                .filter_map(Thermostat::readings)
                .flatten(),
        );
        self.poll_queue.push_back(Reading::OutsideTemp);
        if self.config.boiler_status_enabled() {
            // Valve last: hot water heating and the action are published after it.
            self.poll_queue.extend([Reading::Burner, Reading::Valve]);
        }
        if self.hot_water.is_some() && self.fireplace.is_none() {
            self.poll_queue
                .extend([Reading::HotWaterTemp, Reading::HotWaterSetpoint]);
        }
    }

    fn poll_pending(&self) -> bool {
        !self.poll_queue.is_empty() || self.unconfirmed.is_some()
    }

    /// Do the next reading of the current poll: one vclient call. A value that
    /// changed is only used once a second read (the next step) agrees with it.
    async fn poll_step(&mut self) {
        let Some(vclient) = &self.vcontrold else {
            return;
        };
        if let Some((reading, first)) = self.unconfirmed.take() {
            match vclient.read(reading).await {
                Some(second) if readings_agree(reading, &first, &second) => {
                    self.accept(reading, second).await;
                }
                second => warn!(
                    "Ignoring {:?}: two reads disagree ({:?}, then {:?})",
                    reading, first, second
                ),
            }
        } else if let Some(reading) = self.poll_queue.pop_front() {
            if let Some(value) = vclient.read(reading).await {
                if needs_confirmation(reading, self.accepted.get(&reading), &value) {
                    debug!("{:?} changed to {:?}, reading it again", reading, value);
                    self.unconfirmed = Some((reading, value));
                } else {
                    self.accept(reading, value).await;
                }
            }
        }
        if !self.poll_pending() {
            self.log_poll_summary();
        }
    }

    async fn accept(&mut self, reading: Reading, value: Value) {
        self.accepted.insert(reading, value.clone());
        self.apply(reading, value).await;
    }

    fn thermostat_mut(&mut self, circuit: Circuit) -> Option<&mut Thermostat> {
        self.thermostats
            .iter_mut()
            .find(|th| th.circuit == Some(circuit))
    }

    async fn apply(&mut self, reading: Reading, value: Value) {
        match (reading, value) {
            (Reading::FlowTemp(circuit) | Reading::RoomTemp(circuit), Value::Temp(t)) => {
                if let Some(th) = self.thermostat_mut(circuit) {
                    th.current_temp = t;
                    let topic = th.topics.current_temp.clone();
                    publish(&self.client, &topic, t.to_string()).await;
                }
            }
            (Reading::RoomSetpoint(circuit), Value::Temp(t)) => {
                if let Some(th) = self.thermostat_mut(circuit) {
                    th.target_temp = t;
                    let topic = th.topics.target_temp_state.clone();
                    publish(&self.client, &topic, t.to_string()).await;
                }
            }
            (Reading::Mode(circuit), Value::Text(m)) => {
                if let Some(th) = self.thermostat_mut(circuit) {
                    th.boiler_mode = Some(m);
                }
            }
            (Reading::OutsideTemp, Value::Temp(t)) => {
                self.outside_temp = Some(t);
                publish(
                    &self.client,
                    &self.main_topics().outside_temp,
                    t.to_string(),
                )
                .await;
            }
            (Reading::HotWaterTemp, Value::Temp(t)) => {
                self.hot_water_temp = Some(t);
                if let Some(hw) = &self.hot_water {
                    publish(&self.client, &hw.topics.current_temp, t.to_string()).await;
                }
            }
            (Reading::HotWaterSetpoint, Value::Temp(t)) => {
                self.hot_water_setpoint = Some(t);
                if let Some(hw) = &self.hot_water {
                    publish(&self.client, &hw.topics.target_temp_state, t.to_string()).await;
                }
            }
            (Reading::PartyMode, Value::Flag(on)) => {
                if let Some(fp) = self.fireplace.as_mut() {
                    fp.on_party_reading(&self.client, on).await;
                }
            }
            (Reading::Burner, Value::Flag(on)) => {
                self.burner_on = Some(on);
                publish(&self.client, &self.main_topics().burner, on_off(on)).await;
            }
            (Reading::Valve, Value::Valve(v)) => {
                self.valve = Some(v);
                self.publish_activity().await;
            }
            (reading, value) => warn!("Unexpected value {:?} for {:?}", value, reading),
        }
    }

    /// Publish the burner/valve derived states. The burner and valve serve all
    /// circuits, so every thermostat gets the same action.
    async fn publish_activity(&self) {
        let (Some(burner_on), Some(valve)) = (self.burner_on, self.valve) else {
            return;
        };
        let (hot_water, action) = boiler_activity(burner_on, valve);
        publish(
            &self.client,
            &self.main_topics().hot_water_heating,
            on_off(hot_water),
        )
        .await;
        for th in &self.thermostats {
            publish(&self.client, &th.topics.action, action).await;
        }
        if let Some(hw) = self.hot_water.as_ref().filter(|hw| hw.climate) {
            let action = if hot_water { "heating" } else { "idle" };
            publish(&self.client, &hw.topics.action, action).await;
        }
    }

    fn log_poll_summary(&self) {
        let circuits: Vec<String> = self
            .thermostats
            .iter()
            .map(|th| {
                format!(
                    "{} {} {}, setpoint {}, mode {}",
                    th.label(),
                    if th.room_temp { "room" } else { "flow" },
                    fmt_temp(Some(th.current_temp)),
                    fmt_temp(Some(th.target_temp)),
                    th.boiler_mode.as_deref().unwrap_or("n/a")
                )
            })
            .collect();
        let mut summary = format!(
            "Heater: {}; outside {}",
            circuits.join("; "),
            fmt_temp(self.outside_temp)
        );
        if self.hot_water.is_some() || self.fireplace.is_some() {
            summary += &format!(
                "; hot water {} (setpoint {})",
                fmt_temp(self.hot_water_temp),
                fmt_temp(self.hot_water_setpoint)
            );
        }
        if self.config.boiler_status_enabled() {
            summary += &format!(
                "; burner {}, valve {}",
                self.burner_on.map_or("n/a", on_off),
                self.valve.map_or("n/a", Valve::as_str)
            );
        }
        info!("{}", summary);
    }

    async fn fireplace_tick(&mut self) {
        if let Some(fp) = self.fireplace.as_mut() {
            fp.tick(
                &self.client,
                self.vcontrold.as_ref(),
                self.hot_water_temp,
                self.hot_water_setpoint,
            )
            .await;
        }
    }

    async fn shutdown(&mut self) {
        if let Some(fp) = self.fireplace.as_mut() {
            fp.release();
        }
        publish(
            &self.client,
            &self.main_topics().availability,
            PAYLOAD_OFFLINE,
        )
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

async fn next_tick(ticker: &mut Option<Interval>) {
    match ticker {
        Some(t) => {
            t.tick().await;
        }
        None => std::future::pending().await,
    }
}

fn ticker(period: Duration, missed: MissedTickBehavior) -> Interval {
    let mut t = interval(period);
    t.set_missed_tick_behavior(missed);
    t
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let config_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));
    let config = Config::load(&config_path)?;

    info!("=== vtss_ha {} ===", env!("CARGO_PKG_VERSION"));
    info!("Config: {}", config_path.display());
    info!("MQTT broker: {}:{}", config.mqtt.host, config.mqtt.port);
    for t in &config.thermostats {
        info!(
            "Thermostat '{}' on circuit {} (current temperature: {})",
            t.name,
            config.circuit_of(t).map_or("n/a", Circuit::as_str),
            t.current_temp_source
        );
    }
    match config.water_heater_enabled() {
        Some(w) => info!(
            "Hot water entity enabled as {} ({}..{}°C)",
            w.entity_type, w.min_temp, w.max_temp
        ),
        None => info!("Hot water entity disabled"),
    }
    if config.boiler_status_enabled() {
        info!("Boiler status enabled (burner, 3-way valve)");
    }
    if let Some(f) = config.fireplace_enabled() {
        info!(
            "Fireplace interlock enabled in {} mode (burning GPIO {}, overheat GPIO {}, burner block GPIO {})",
            f.mode, f.burning_gpio, f.overheat_gpio, f.burner_block_gpio
        );
    }

    let mut poll_ticker = match config.vcontrold_enabled() {
        Some(v) => {
            info!(
                "vcontrold enabled: circuit {}, polling every {}s",
                v.circuit, v.poll_interval_secs
            );
            Some(ticker(
                Duration::from_secs(v.poll_interval_secs),
                MissedTickBehavior::Delay,
            ))
        }
        None => {
            info!("vcontrold disabled, using static initial values");
            None
        }
    };
    let mut fireplace_ticker = config
        .fireplace_enabled()
        .map(|_| ticker(Duration::from_secs(1), MissedTickBehavior::Skip));

    let mut options = MqttOptions::new(&config.mqtt.client_id, &config.mqtt.host, config.mqtt.port);
    options.set_credentials(&config.mqtt.username, &config.mqtt.password);
    options.set_keep_alive(Duration::from_secs(30));
    // Lets Home Assistant mark the entities unavailable if we die without a clean shutdown.
    options.set_last_will(LastWill::new(
        format!("{}/status", config.thermostat().topic_prefix),
        PAYLOAD_OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));

    let (client, eventloop) = AsyncClient::new(options, 64);
    let mut bridge = Bridge::new(client, config)?;
    let (tx, mut events) = mpsc::unbounded_channel();
    let event_task = tokio::spawn(run_event_loop(eventloop, tx));
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    // Each branch does at most one vclient call, so the fireplace loop and MQTT
    // commands are handled between the readings of a poll.
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            event = events.recv() => match event {
                Some(MqttEvent::Connected) => bridge.on_connected().await,
                Some(MqttEvent::Message { topic, payload }) => bridge.on_message(&topic, &payload).await,
                None => anyhow::bail!("MQTT event loop stopped unexpectedly"),
            },
            _ = next_tick(&mut fireplace_ticker) => bridge.fireplace_tick().await,
            _ = next_tick(&mut poll_ticker) => bridge.queue_poll(),
            _ = std::future::ready(()), if bridge.poll_pending() => bridge.poll_step().await,
        }
    }

    info!("Shutting down");
    bridge.shutdown().await;
    let _ = timeout(Duration::from_secs(3), event_task).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_setpoints_within_range() {
        assert_eq!(parse_setpoint("21.5", 5.0, 35.0), Some(21.5));
        assert_eq!(parse_setpoint("46.0", 10.0, 60.0), Some(46.0));
        assert_eq!(parse_setpoint("10", 10.0, 60.0), Some(10.0));
        assert_eq!(parse_setpoint("61", 10.0, 60.0), None);
        assert_eq!(parse_setpoint("NaN", 10.0, 60.0), None);
        assert_eq!(parse_setpoint("hot", 10.0, 60.0), None);
    }

    #[test]
    fn derives_boiler_activity() {
        assert_eq!(boiler_activity(true, Valve::HotWater), (true, "idle"));
        assert_eq!(boiler_activity(true, Valve::Heating), (false, "heating"));
        assert_eq!(boiler_activity(false, Valve::HotWater), (false, "idle"));
        assert_eq!(boiler_activity(false, Valve::Heating), (false, "idle"));
    }
}
