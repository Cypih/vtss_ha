//! Minimal sysfs GPIO access (/sys/class/gpio) for a few slow on/off signals.
//!
//! Polarity is handled here rather than with the sysfs `active_low` attribute,
//! so reading a pin never changes how another program configured it.

use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

const SYSFS_GPIO: &str = "/sys/class/gpio";

/// One GPIO pin, addressed by its BCM number.
struct Pin {
    number: u32,
    root: PathBuf,
}

impl Pin {
    fn attr(&self, name: &str) -> PathBuf {
        self.root.join(format!("gpio{}", self.number)).join(name)
    }

    fn read_attr(&self, name: &str) -> Result<String> {
        fs::read_to_string(self.attr(name))
            .map(|s| s.trim().to_owned())
            .with_context(|| format!("Failed to read GPIO {} {}", self.number, name))
    }

    fn write_attr(&self, name: &str, value: &str) -> Result<()> {
        fs::write(self.attr(name), value).with_context(|| {
            format!(
                "Failed to write '{}' to GPIO {} {}",
                value, self.number, name
            )
        })
    }

    /// Export the pin if needed. udev needs a moment to grant access afterwards.
    fn export(&self) -> Result<()> {
        if self.attr("direction").exists() {
            return Ok(());
        }
        fs::write(self.root.join("export"), self.number.to_string())
            .with_context(|| format!("Failed to export GPIO {}", self.number))?;
        for _ in 0..40 {
            if fs::OpenOptions::new()
                .write(true)
                .open(self.attr("direction"))
                .is_ok()
            {
                return Ok(());
            }
            sleep(Duration::from_millis(50));
        }
        anyhow::bail!("GPIO {} was exported but is not writable", self.number)
    }

    fn sysfs_active_low(&self) -> Result<bool> {
        Ok(self.read_attr("active_low")? == "1")
    }

    /// Physical pin level (true = high).
    fn level(&self) -> Result<bool> {
        Ok((self.read_attr("value")? == "1") != self.sysfs_active_low()?)
    }

    fn set_level(&self, high: bool) -> Result<()> {
        let value = high != self.sysfs_active_low()?;
        self.write_attr("value", if value { "1" } else { "0" })
    }
}

/// A pin with a meaning: "active" is the asserted state (e.g. burning, overheat,
/// burner blocked), and `active_low` says whether that is the low level.
pub struct Signal {
    pin: Pin,
    active_low: bool,
}

impl Signal {
    /// Uses /sys/class/gpio, or `VTSS_HA_GPIO_ROOT` (for testing with fake files).
    pub fn new(number: u32, active_low: bool) -> Self {
        let root =
            std::env::var_os("VTSS_HA_GPIO_ROOT").map_or(PathBuf::from(SYSFS_GPIO), PathBuf::from);
        Self::with_root(number, active_low, root)
    }

    fn with_root(number: u32, active_low: bool, root: impl Into<PathBuf>) -> Self {
        Self {
            pin: Pin {
                number,
                root: root.into(),
            },
            active_low,
        }
    }

    pub fn number(&self) -> u32 {
        self.pin.number
    }

    pub fn is_active(&self) -> Result<bool> {
        Ok(self.pin.level()? != self.active_low)
    }

    pub fn set_active(&self, active: bool) -> Result<()> {
        self.pin.set_level(active != self.active_low)
    }

    pub fn configure_input(&self) -> Result<()> {
        self.pin.export()?;
        if self.pin.read_attr("direction")? != "in" {
            self.pin.write_attr("direction", "in")?;
        }
        Ok(())
    }

    /// Make the pin an output. If it is not one yet, it starts in the given state
    /// without a glitch: sysfs "high"/"low" set direction and level in one step.
    pub fn configure_output(&self, active: bool) -> Result<()> {
        self.pin.export()?;
        if self.pin.read_attr("direction")? != "out" {
            let high = active != self.active_low;
            self.pin
                .write_attr("direction", if high { "high" } else { "low" })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake /sys/class/gpio with one pin.
    fn fake_pin(name: &str, value: &str, active_low: &str, direction: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("vtss_ha_gpio_{}_{}", name, std::process::id()));
        let dir = root.join("gpio17");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("value"), value).unwrap();
        fs::write(dir.join("active_low"), active_low).unwrap();
        fs::write(dir.join("direction"), direction).unwrap();
        root
    }

    fn value(root: &std::path::Path) -> String {
        fs::read_to_string(root.join("gpio17/value")).unwrap()
    }

    #[test]
    fn active_low_signal_ignores_sysfs_polarity() {
        // Physical low, configured by another program with sysfs active_low=1.
        let root = fake_pin("in", "1\n", "1\n", "in\n");
        let signal = Signal::with_root(17, true, &root);
        assert!(signal.is_active().unwrap());

        fs::write(root.join("gpio17/active_low"), "0\n").unwrap();
        fs::write(root.join("gpio17/value"), "0\n").unwrap();
        assert!(signal.is_active().unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn active_low_output_drives_low_when_active() {
        let root = fake_pin("out", "1\n", "0\n", "out\n");
        let signal = Signal::with_root(17, true, &root);
        signal.set_active(true).unwrap();
        assert_eq!(value(&root), "0");
        signal.set_active(false).unwrap();
        assert_eq!(value(&root), "1");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn configure_output_sets_initial_level_atomically() {
        let root = fake_pin("cfg", "0\n", "0\n", "in\n");
        let signal = Signal::with_root(17, true, &root);
        signal.configure_output(false).unwrap();
        // Inactive on an active-low pin is the high level.
        assert_eq!(
            fs::read_to_string(root.join("gpio17/direction")).unwrap(),
            "high"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
