#!/bin/bash
# Fake MQTT thermostat for testing the Home Assistant side without a heater.
# Usage: MQTT_PASS=... ./scripts/mock_thermostat.sh

MQTT_HOST="${MQTT_HOST:-192.168.1.100}"
MQTT_PORT="${MQTT_PORT:-1883}"
MQTT_USER="${MQTT_USER:-MQTT}"
MQTT_PASS="${MQTT_PASS:?Set MQTT_PASS environment variable}"

# MQTT topics (change the device name if you like)
PREFIX="home/thermo1"
DISCOVERY_TOPIC="homeassistant/climate/thermo1/config"

# Initial values
CURRENT_TEMP="22.5"
TARGET_TEMP="21.0"
MODE="heat"

echo "[+] Publishing MQTT Discovery..."
mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT \
  -t $DISCOVERY_TOPIC \
  -m "{
    \"name\": \"My Thermostat\",
    \"uniq_id\": \"my_thermostat_01\",
    \"mode_cmd_t\": \"$PREFIX/set_mode\",
    \"mode_stat_t\": \"$PREFIX/mode\",
    \"temp_cmd_t\": \"$PREFIX/set_temp\",
    \"temp_stat_t\": \"$PREFIX/target_temp\",
    \"curr_temp_t\": \"$PREFIX/current_temp\",
    \"avty_t\": \"$PREFIX/status\",
    \"pl_avail\": \"online\",
    \"pl_not_avail\": \"offline\",
    \"min_temp\": 5,
    \"max_temp\": 35,
    \"temp_step\": 0.5,
    \"modes\": [\"off\", \"heat\"],
    \"device\": {
        \"identifiers\": [\"my_thermostat_device\"],
        \"name\": \"Thermostat Device My Thermostat\",
        \"manufacturer\": \"Custom\",
        \"model\": \"MQTT Thermostat\",
        \"sw_version\": \"1.0\"
    }
  }"

echo "[+] Setting availability=online"
mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/status" -m "online"

echo "[+] Setting initial mode=$MODE"
mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/mode" -m "$MODE"

echo "[+] Publishing current temperature: $CURRENT_TEMP"
mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/current_temp" -m "$CURRENT_TEMP"

echo "[+] Publishing initial target temperature: $TARGET_TEMP"
mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h  $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/target_temp" -m "$TARGET_TEMP"

echo
echo "[+] Ready. Listening for commands from HA..."
echo "    - set_mode on $PREFIX/set_mode"
echo "    - set_temp on $PREFIX/set_temp"
echo

mosquitto_sub -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -v \
  -t "$PREFIX/set_temp" -t "$PREFIX/set_mode" | \
while IFS= read -r line; do
    TOPIC="${line%% *}"         # everything before the first space
    VALUE="${line#* }"          # everything after the first space
    case "$TOPIC" in
        "$PREFIX/set_mode")
            echo "[CMD] Mode requested: $VALUE"
            mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/mode" -m "$VALUE"
            ;;
        "$PREFIX/set_temp")
            echo "[CMD] New target temperature requested: $VALUE"
            mosquitto_pub -r -u "$MQTT_USER" -P "$MQTT_PASS" -h $MQTT_HOST -p $MQTT_PORT -t "$PREFIX/target_temp" -m "$VALUE"
            ;;
        *)
            echo "[WARN] Unknown topic: $TOPIC"
            ;;
    esac
done

