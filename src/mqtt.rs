use log::error;
use rumqttc::{AsyncClient, QoS};

/// Publish a retained message; failures only happen when the client is shutting down.
pub async fn publish(client: &AsyncClient, topic: &str, payload: impl Into<Vec<u8>>) {
    if let Err(e) = client.publish(topic, QoS::AtLeastOnce, true, payload).await {
        error!("Failed to publish to {}: {}", topic, e);
    }
}

pub async fn subscribe(client: &AsyncClient, topic: &str) {
    if let Err(e) = client.subscribe(topic, QoS::AtLeastOnce).await {
        error!("Failed to subscribe to {}: {}", topic, e);
    }
}

pub fn on_off(value: bool) -> &'static str {
    if value {
        "ON"
    } else {
        "OFF"
    }
}

pub fn parse_on_off(value: &str) -> Option<bool> {
    match value {
        "ON" => Some(true),
        "OFF" => Some(false),
        _ => None,
    }
}
