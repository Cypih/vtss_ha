//! Interlock for a water-jacketed fireplace that feeds the same heating system as the boiler.
//!
//! - While the fireplace burns, the boiler burner is blocked through a GPIO relay.
//! - If hot water drops more than the reheat offset below its setpoint, the burner
//!   is allowed again until hot water is back near the setpoint, then blocked again.
//!   Both points follow the current hot water setpoint.
//! - On fireplace overheat, the burner is blocked and party mode is switched on,
//!   so the heating circuit draws heat away and the fireplace water does not boil.
//!   Party mode is switched off afterwards only if this module switched it on.
//!
//! In shadow mode the inputs are read and decisions reported, but nothing is driven.

use anyhow::Result;
use log::{error, info, warn};
use rumqttc::AsyncClient;
use std::time::{Duration, Instant};

use crate::config::{Config, FireplaceConfig};
use crate::gpio::Signal;
use crate::homeassistant::{self, FireplaceTopics};
use crate::mqtt::{on_off, parse_on_off, publish, subscribe};
use crate::vcontrold::VcontroldClient;

/// Range offered in Home Assistant for the reheat offset (degrees below the setpoint).
/// The minimum keeps the hysteresis at least 2 °C wide with `SETPOINT_MARGIN`.
pub const REHEAT_OFFSET_RANGE: (f32, f32) = (3.0, 30.0);
/// Block again slightly below the setpoint, so a cylinder peaking just under it still counts.
const SETPOINT_MARGIN: f32 = 1.0;
/// Consecutive identical samples (one per second) before an input change is accepted.
const DEBOUNCE_SAMPLES: u8 = 3;
/// Minimum time between party mode commands, so a failing vclient is not hammered.
const PARTY_RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Inputs or hot water temperature/setpoint not known yet; burner allowed.
    Waiting,
    /// Fireplace not burning; burner allowed.
    Idle,
    /// Fireplace burning; burner blocked.
    Blocked,
    /// Fireplace burning but hot water too cold; burner allowed until it is reheated.
    Reheating,
    /// Fireplace burning but blocking is switched off in Home Assistant.
    BlockingOff,
    /// Fireplace overheating; burner blocked and party mode on.
    Overheat,
}

impl State {
    pub const ALL: [State; 6] = [
        State::Waiting,
        State::Idle,
        State::Blocked,
        State::Reheating,
        State::BlockingOff,
        State::Overheat,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Idle => "idle",
            State::Blocked => "blocked",
            State::Reheating => "reheating",
            State::BlockingOff => "blocking_off",
            State::Overheat => "overheat",
        }
    }

    pub fn blocks_burner(self) -> bool {
        matches!(self, State::Blocked | State::Overheat)
    }
}

pub struct Inputs {
    pub burning: bool,
    pub overheat: bool,
    pub blocking_enabled: bool,
    pub hot_water_temp: Option<f32>,
    pub hot_water_setpoint: Option<f32>,
    pub reheat_offset: f32,
}

/// Hot water temperature below which the burner is allowed again to reheat it.
pub fn reheat_below(setpoint: f32, reheat_offset: f32) -> f32 {
    setpoint - reheat_offset
}

/// Hot water temperature at which reheating ends and the burner is blocked again.
pub fn block_again_at(setpoint: f32) -> f32 {
    setpoint - SETPOINT_MARGIN
}

pub fn next_state(prev: State, i: &Inputs) -> State {
    if i.overheat {
        return State::Overheat;
    }
    if !i.burning {
        return State::Idle;
    }
    if !i.blocking_enabled {
        return State::BlockingOff;
    }
    let (Some(temp), Some(setpoint)) = (i.hot_water_temp, i.hot_water_setpoint) else {
        return State::Waiting;
    };
    if prev == State::Reheating {
        if temp >= block_again_at(setpoint) {
            State::Blocked
        } else {
            State::Reheating
        }
    } else if temp < reheat_below(setpoint, i.reheat_offset) {
        State::Reheating
    } else {
        State::Blocked
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartyAction {
    None,
    Enable,
    Disable,
}

/// Party mode is forced on during overheat, and switched off afterwards only if we own it.
pub fn party_action(state: State, party_on: Option<bool>, owned: bool) -> PartyAction {
    if state == State::Overheat {
        if party_on != Some(true) {
            return PartyAction::Enable;
        }
    } else if owned && party_on != Some(false) {
        return PartyAction::Disable;
    }
    PartyAction::None
}

/// Accepts an input change only after it was stable for `DEBOUNCE_SAMPLES` samples.
#[derive(Default)]
pub struct Debounced {
    value: Option<bool>,
    candidate: bool,
    count: u8,
}

impl Debounced {
    pub fn update(&mut self, sample: bool) -> Option<bool> {
        if Some(sample) == self.value {
            self.count = 0;
        } else {
            if sample == self.candidate {
                self.count += 1;
            } else {
                self.candidate = sample;
                self.count = 1;
            }
            if self.count >= DEBOUNCE_SAMPLES {
                self.value = Some(sample);
                self.count = 0;
            }
        }
        self.value
    }

    pub fn value(&self) -> Option<bool> {
        self.value
    }
}

#[derive(Default)]
struct Published {
    burning: Option<bool>,
    overheat: Option<bool>,
    burner_blocked: Option<bool>,
    state: Option<State>,
}

pub struct Fireplace {
    topics: FireplaceTopics,
    discovery: Vec<(String, String)>,
    active: bool,
    party_temp: u8,
    burning_input: Signal,
    overheat_input: Signal,
    burner_block: Signal,
    burning: Debounced,
    overheat: Debounced,
    state: State,
    blocking_enabled: bool,
    reheat_offset: f32,
    party_on: Option<bool>,
    party_owned: bool,
    /// Time of the last failed party mode command, to pace retries.
    last_party_failure: Option<Instant>,
    burner_blocked: Option<bool>,
    input_error: bool,
    output_error: bool,
    shadow_note: String,
    published: Published,
}

impl Fireplace {
    pub fn new(config: &Config, f: &FireplaceConfig, availability_topic: &str) -> Result<Self> {
        let topics = FireplaceTopics::new(f);
        let states = State::ALL.map(State::as_str);
        let discovery =
            homeassistant::fireplace_discovery(config, f, &topics, availability_topic, &states);
        let fireplace = Self {
            topics,
            discovery,
            active: f.is_active(),
            party_temp: f.party_temp,
            burning_input: Signal::new(f.burning_gpio, f.burning_active_low),
            overheat_input: Signal::new(f.overheat_gpio, f.overheat_active_low),
            burner_block: Signal::new(f.burner_block_gpio, f.burner_block_active_low),
            burning: Debounced::default(),
            overheat: Debounced::default(),
            state: State::Waiting,
            blocking_enabled: true,
            reheat_offset: f.hot_water_reheat_offset,
            party_on: None,
            party_owned: false,
            last_party_failure: None,
            burner_blocked: None,
            input_error: false,
            output_error: false,
            shadow_note: String::new(),
            published: Published::default(),
        };
        if fireplace.active {
            fireplace.burning_input.configure_input()?;
            fireplace.overheat_input.configure_input()?;
            fireplace.burner_block.configure_output(false)?;
        }
        Ok(fireplace)
    }

    pub async fn on_connected(&mut self, client: &AsyncClient) {
        for (topic, payload) in &self.discovery {
            publish(client, topic, payload.as_str()).await;
        }
        self.published = Published::default();
        self.publish_changes(client).await;
        if let Some(on) = self.party_on {
            publish(client, &self.topics.party_state, on_off(on)).await;
        }
        publish(
            client,
            &self.topics.blocking_state,
            on_off(self.blocking_enabled),
        )
        .await;
        publish(
            client,
            &self.topics.reheat_offset_state,
            self.reheat_offset.to_string(),
        )
        .await;
        // The blocking switch and reheat offset are retained by Home Assistant,
        // so subscribing also restores the last values set there.
        subscribe(client, &self.topics.party_command).await;
        subscribe(client, &self.topics.blocking_command).await;
        subscribe(client, &self.topics.reheat_offset_command).await;
        info!(
            "Fireplace interlock in {} mode, commands on {}/*/set",
            if self.active { "active" } else { "shadow" },
            self.topics.prefix
        );
    }

    /// Handle a command for one of the fireplace entities. Returns false if the topic is not ours.
    pub async fn on_message(
        &mut self,
        client: &AsyncClient,
        vclient: Option<&VcontroldClient>,
        topic: &str,
        value: &str,
    ) -> bool {
        if topic == self.topics.blocking_command {
            match parse_on_off(value) {
                Some(on) => {
                    info!("Burner blocking while the fireplace burns: {}", on_off(on));
                    self.blocking_enabled = on;
                    publish(client, &self.topics.blocking_state, on_off(on)).await;
                }
                None => warn!("Rejected blocking command '{}'", value),
            }
        } else if topic == self.topics.reheat_offset_command {
            let (min, max) = REHEAT_OFFSET_RANGE;
            match value
                .parse::<f32>()
                .ok()
                .filter(|t| (min..=max).contains(t))
            {
                Some(t) => {
                    self.reheat_offset = t.round();
                    info!(
                        "Hot water reheat offset set to {}°C below the setpoint",
                        self.reheat_offset
                    );
                    publish(
                        client,
                        &self.topics.reheat_offset_state,
                        self.reheat_offset.to_string(),
                    )
                    .await;
                }
                None => warn!(
                    "Rejected hot water reheat offset '{}' (allowed {}..{})",
                    value, min, max
                ),
            }
        } else if topic == self.topics.party_command {
            let (Some(on), Some(v)) = (parse_on_off(value), vclient) else {
                warn!("Rejected party mode command '{}'", value);
                return true;
            };
            match v.set_party_mode(on).await {
                Ok(()) => {
                    info!("Party mode switched {} from Home Assistant", on_off(on));
                    // Manual party mode belongs to the user: never switch it off automatically.
                    self.party_on = Some(on);
                    self.party_owned = false;
                    publish(client, &self.topics.party_state, on_off(on)).await;
                }
                Err(e) => {
                    error!("Failed to switch party mode: {:#}", e);
                    if let Some(on) = self.party_on {
                        publish(client, &self.topics.party_state, on_off(on)).await;
                    }
                }
            }
        } else {
            return false;
        }
        true
    }

    /// Latest party mode state read from the boiler.
    pub async fn on_party_reading(&mut self, client: &AsyncClient, on: bool) {
        if self.party_on != Some(on) {
            publish(client, &self.topics.party_state, on_off(on)).await;
        }
        self.party_on = Some(on);
    }

    /// One control step, called every second.
    pub async fn tick(
        &mut self,
        client: &AsyncClient,
        vclient: Option<&VcontroldClient>,
        hot_water_temp: Option<f32>,
        hot_water_setpoint: Option<f32>,
    ) {
        let samples = self
            .burning_input
            .is_active()
            .and_then(|b| Ok((b, self.overheat_input.is_active()?)));
        let (burning, overheat) = match samples {
            Ok(s) => {
                if self.input_error {
                    info!("Fireplace inputs readable again");
                    self.input_error = false;
                }
                s
            }
            Err(e) => {
                if !self.input_error {
                    error!("Cannot read fireplace inputs: {:#}", e);
                    self.input_error = true;
                }
                if self.active {
                    self.drive_burner(false); // fail safe: let the boiler work normally
                }
                return;
            }
        };
        let (Some(burning), Some(overheat)) =
            (self.burning.update(burning), self.overheat.update(overheat))
        else {
            return; // inputs not stable yet after startup
        };

        let inputs = Inputs {
            burning,
            overheat,
            blocking_enabled: self.blocking_enabled,
            hot_water_temp,
            hot_water_setpoint,
            reheat_offset: self.reheat_offset,
        };
        let next = next_state(self.state, &inputs);
        if next != self.state {
            info!(
                "Fireplace interlock: {} -> {} (burning {}, overheat {}, hot water {}, setpoint {}: reheat below {}, block again at {})",
                self.state.as_str(),
                next.as_str(),
                on_off(burning),
                on_off(overheat),
                fmt_temp(hot_water_temp),
                fmt_temp(hot_water_setpoint),
                fmt_temp(hot_water_setpoint.map(|s| reheat_below(s, self.reheat_offset))),
                fmt_temp(hot_water_setpoint.map(block_again_at)),
            );
            self.state = next;
        }

        let action = party_action(self.state, self.party_on, self.party_owned);
        if self.active {
            self.drive_burner(self.state.blocks_burner());
            if let Some(v) = vclient {
                self.apply_party(client, v, action).await;
            }
        } else {
            self.observe(action);
        }
        self.publish_changes(client).await;
    }

    fn drive_burner(&mut self, blocked: bool) {
        if self.burner_blocked == Some(blocked) {
            return;
        }
        match self.burner_block.set_active(blocked) {
            Ok(()) => {
                info!(
                    "Burner {} (GPIO {})",
                    if blocked { "blocked" } else { "allowed" },
                    self.burner_block.number()
                );
                self.burner_blocked = Some(blocked);
                self.output_error = false;
            }
            Err(e) => {
                if !self.output_error {
                    error!("Cannot drive burner block output: {:#}", e);
                    self.output_error = true;
                }
            }
        }
    }

    /// Shadow mode: read the relay as driven by someone else and log where we would differ.
    fn observe(&mut self, action: PartyAction) {
        let want = self.state.blocks_burner();
        let actual = self.burner_block.is_active().ok();
        self.burner_blocked = actual;
        let mut notes = Vec::new();
        if actual.is_some_and(|a| a != want) {
            notes.push(format!(
                "would {} the burner (currently {})",
                if want { "block" } else { "allow" },
                if want { "allowed" } else { "blocked" }
            ));
        }
        match action {
            PartyAction::Enable => notes.push("would switch party mode on".to_owned()),
            PartyAction::Disable => notes.push("would switch party mode off".to_owned()),
            PartyAction::None => {}
        }
        let note = notes.join(", ");
        if note != self.shadow_note {
            if note.is_empty() {
                info!("Fireplace (shadow): decisions match the current state again");
            } else {
                info!(
                    "Fireplace (shadow, state {}): {}",
                    self.state.as_str(),
                    note
                );
            }
            self.shadow_note = note;
        }
    }

    async fn apply_party(
        &mut self,
        client: &AsyncClient,
        v: &VcontroldClient,
        action: PartyAction,
    ) {
        if action == PartyAction::None {
            return;
        }
        if self
            .last_party_failure
            .is_some_and(|t| t.elapsed() < PARTY_RETRY)
        {
            return;
        }
        let on = action == PartyAction::Enable;
        let party_temp = self.party_temp;
        let result = async {
            v.set_party_mode(on).await?;
            if on {
                v.set_party_temp(party_temp).await?;
            }
            anyhow::Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                if on {
                    info!(
                        "Party mode on at {}°C to cool the fireplace",
                        self.party_temp
                    );
                } else {
                    info!("Party mode off, fireplace no longer overheating");
                }
                self.party_on = Some(on);
                self.party_owned = on;
                self.last_party_failure = None;
                publish(client, &self.topics.party_state, on_off(on)).await;
            }
            Err(e) => {
                error!("Failed to switch party mode {}: {:#}", on_off(on), e);
                self.last_party_failure = Some(Instant::now());
            }
        }
    }

    async fn publish_changes(&mut self, client: &AsyncClient) {
        let t = &self.topics;
        let p = &mut self.published;
        if let Some(v) = self.burning.value().filter(|v| p.burning != Some(*v)) {
            publish(client, &t.burning, on_off(v)).await;
            p.burning = Some(v);
        }
        if let Some(v) = self.overheat.value().filter(|v| p.overheat != Some(*v)) {
            publish(client, &t.overheat, on_off(v)).await;
            p.overheat = Some(v);
        }
        if let Some(v) = self.burner_blocked.filter(|v| p.burner_blocked != Some(*v)) {
            publish(client, &t.burner_blocked, on_off(v)).await;
            p.burner_blocked = Some(v);
        }
        if p.state != Some(self.state) {
            publish(client, &t.state, self.state.as_str()).await;
            p.state = Some(self.state);
        }
    }

    /// On shutdown in active mode, leave the burner allowed.
    pub fn release(&mut self) {
        if self.active {
            self.drive_burner(false);
        }
    }
}

fn fmt_temp(t: Option<f32>) -> String {
    t.map_or_else(|| "n/a".to_owned(), |t| format!("{t:.1}°C"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hot water setpoint 45 °C, reheat offset 10 °C: reheat below 35, block again at 44.
    fn inputs(burning: bool, overheat: bool, hot_water: Option<f32>) -> Inputs {
        Inputs {
            burning,
            overheat,
            blocking_enabled: true,
            hot_water_temp: hot_water,
            hot_water_setpoint: Some(45.0),
            reheat_offset: 10.0,
        }
    }

    #[test]
    fn blocks_while_burning_and_hot_water_is_warm() {
        assert_eq!(
            next_state(State::Idle, &inputs(true, false, Some(35.0))),
            State::Blocked
        );
        assert_eq!(
            next_state(State::Blocked, &inputs(false, false, Some(34.0))),
            State::Idle
        );
    }

    #[test]
    fn reheats_hot_water_with_hysteresis() {
        let s = next_state(State::Blocked, &inputs(true, false, Some(34.9)));
        assert_eq!(s, State::Reheating);
        // Keeps reheating above the reheat point...
        assert_eq!(
            next_state(s, &inputs(true, false, Some(40.0))),
            State::Reheating
        );
        // ...until it is back near the setpoint (45 - 1).
        assert_eq!(
            next_state(s, &inputs(true, false, Some(44.0))),
            State::Blocked
        );
    }

    #[test]
    fn thresholds_follow_the_setpoint() {
        assert_eq!(
            (reheat_below(45.0, 10.0), block_again_at(45.0)),
            (35.0, 44.0)
        );
        assert_eq!(
            (reheat_below(50.0, 10.0), block_again_at(50.0)),
            (40.0, 49.0)
        );
        let mut i = inputs(true, false, Some(38.0));
        assert_eq!(next_state(State::Blocked, &i), State::Blocked);
        i.hot_water_setpoint = Some(50.0);
        assert_eq!(next_state(State::Blocked, &i), State::Reheating);
    }

    #[test]
    fn overheat_wins_and_unknown_data_allows_burner() {
        assert_eq!(
            next_state(State::Reheating, &inputs(true, true, Some(20.0))),
            State::Overheat
        );
        assert_eq!(
            next_state(State::Overheat, &inputs(true, false, Some(40.0))),
            State::Blocked
        );
        let s = next_state(State::Waiting, &inputs(true, false, None));
        assert_eq!(s, State::Waiting);
        assert!(!s.blocks_burner());
        let mut no_setpoint = inputs(true, false, Some(40.0));
        no_setpoint.hot_water_setpoint = None;
        assert_eq!(next_state(State::Blocked, &no_setpoint), State::Waiting);
        let mut off = inputs(true, false, Some(40.0));
        off.blocking_enabled = false;
        assert_eq!(next_state(State::Blocked, &off), State::BlockingOff);
    }

    #[test]
    fn party_mode_is_only_cancelled_when_owned() {
        let action = party_action;
        assert_eq!(
            action(State::Overheat, Some(false), false),
            PartyAction::Enable
        );
        assert_eq!(action(State::Overheat, None, false), PartyAction::Enable);
        assert_eq!(
            action(State::Overheat, Some(true), false),
            PartyAction::None
        );
        assert_eq!(
            action(State::Blocked, Some(true), true),
            PartyAction::Disable
        );
        assert_eq!(action(State::Blocked, Some(true), false), PartyAction::None);
        assert_eq!(action(State::Idle, Some(false), true), PartyAction::None);
    }

    #[test]
    fn debounce_needs_stable_samples() {
        let mut d = Debounced::default();
        assert_eq!(d.update(true), None);
        assert_eq!(d.update(true), None);
        assert_eq!(d.update(true), Some(true));
        assert_eq!(d.update(false), Some(true));
        assert_eq!(d.update(true), Some(true));
        assert_eq!(d.update(false), Some(true));
        assert_eq!(d.update(false), Some(true));
        assert_eq!(d.update(false), Some(false));
    }
}
