//! Connected-device inventory and hot-plug change detection.
//!
//! The operator console must always show *exactly* which project hardware is
//! attached to the workstation and must announce every connect / disconnect.
//! This module provides the platform-independent core of that feature:
//!
//! * [`DeviceInfo`] — one attached device (SDR receiver, GPS, USB audio, serial
//!   adapter) with its USB identity and, for SDRs, the AeroPulse channel role
//!   (SDR-1 / SDR-2 / SDR-3) derived from the serial-lock channel plan.
//! * [`classify`] — decides whether a USB device belongs to the project and
//!   what it is. Unrelated devices (mice, flash drives, ...) are ignored so
//!   operators are not flooded with notifications.
//! * [`DeviceTracker`] — turns a stream of inventory scans into
//!   `connected` / `disconnected` events. A device must be missing from two
//!   consecutive scans before it is reported as disconnected, because USB
//!   devices briefly vanish while re-enumerating and a false "disconnected"
//!   alert would be worse than a one-second delay.
//! * [`scan_usb`] — the real enumeration (cross-platform, via `nusb`).
//!
//! Antennas are passive and cannot be detected electronically; they are
//! declared by the operator in the UI. Audio devices that are not USB (3.5 mm
//! jacks, Bluetooth) are discovered by the front end through the browser media
//! API. Neither is handled here.
//!
//! Everything except [`scan_usb`] is pure and unit-tested without hardware.

use serde::{Deserialize, Serialize};

use super::sdr_registry::ChannelPlan;

/// A device must be absent from this many consecutive scans to be reported
/// as disconnected.
pub const MISS_LIMIT: u8 = 2;

/// What a tracked device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// Software-defined radio receiver (RTL-SDR, Airspy, HackRF, SDRplay, ...).
    Sdr,
    /// GPS / GNSS timing receiver.
    Gps,
    /// USB audio device (headset, microphone, speakers, sound card).
    Audio,
    /// USB serial adapter (radio control, CAT, GPS NMEA, ...).
    Serial,
}

/// One attached, project-relevant device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stable identifier, unique within one scan.
    pub id: String,
    pub kind: DeviceKind,
    /// Human-readable name shown in notifications.
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// Physical location on the host, e.g. `USB bus 1 · device 7`.
    pub location: String,
    /// Negotiated USB speed, e.g. `High (480 Mbit/s)`.
    pub speed: Option<String>,
    /// AeroPulse channel role for SDRs matching the serial-lock plan
    /// (`SDR-1` ADS-B, `SDR-2` ACARS, `SDR-3` VHF guard).
    pub role: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceEventKind {
    Connected,
    Disconnected,
}

/// A hot-plug event, emitted to every window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceEvent {
    pub event: DeviceEventKind,
    pub device: DeviceInfo,
    /// Wall-clock time of detection, Unix milliseconds.
    pub at_ms: u64,
}

/// Raw facts about a USB device, independent of the enumeration backend.
#[derive(Debug, Clone, PartialEq)]
pub struct RawUsb {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub bus: u8,
    pub address: u8,
    pub speed: Option<String>,
    /// USB interface class codes (0x01 = audio).
    pub interface_classes: Vec<u8>,
}

const USB_CLASS_AUDIO: u8 = 0x01;

/// Decides whether `raw` is project hardware and what kind.
/// Returns `(kind, generic name)` or `None` to ignore the device.
pub fn classify(raw: &RawUsb) -> Option<(DeviceKind, &'static str)> {
    let (v, p) = (raw.vendor_id, raw.product_id);
    match (v, p) {
        // Realtek RTL2832U family (RTL-SDR Blog, Nooelec, FlightAware Pro Stick, ...)
        (0x0bda, 0x2838) | (0x0bda, 0x2832) | (0x0bda, 0x2831) | (0x0bda, 0x8832) => {
            return Some((DeviceKind::Sdr, "RTL-SDR receiver"))
        }
        (0x1d50, 0x60a1) => return Some((DeviceKind::Sdr, "Airspy receiver")),
        (0x1d50, 0x6089) => return Some((DeviceKind::Sdr, "HackRF One")),
        (0x1d50, 0x6108) => return Some((DeviceKind::Sdr, "LimeSDR")),
        (0x1df7, _) => return Some((DeviceKind::Sdr, "SDRplay receiver")),
        // u-blox GNSS receivers
        (0x1546, 0x01a5..=0x01a9) => return Some((DeviceKind::Gps, "GPS receiver")),
        // Common USB-serial bridges (FTDI, CH340, Prolific, CP210x)
        (0x0403, 0x6001) | (0x0403, 0x6010) | (0x0403, 0x6014) | (0x1a86, 0x7523)
        | (0x067b, 0x2303) | (0x10c4, 0xea60) => {
            return Some((DeviceKind::Serial, "USB serial adapter"))
        }
        _ => {}
    }
    if raw.interface_classes.contains(&USB_CLASS_AUDIO) {
        return Some((DeviceKind::Audio, "USB audio device"));
    }
    None
}

/// Builds the display name: the device's own product string when it has one,
/// otherwise the generic class name.
fn display_name(raw: &RawUsb, generic: &str) -> String {
    match raw.product.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => generic.to_string(),
    }
}

/// Maps an SDR serial number to its AeroPulse channel role via the default
/// serial-lock plan.
pub fn role_for_serial(serial: Option<&str>, plan: &ChannelPlan) -> Option<String> {
    let s = serial?;
    plan.bindings
        .iter()
        .find(|(_, bound)| bound == s)
        .map(|(role, _)| role.channel_id().to_string())
}

/// Converts raw USB facts into tracked devices, dropping unrelated ones and
/// guaranteeing unique ids (two identical dongles often share the factory
/// serial `00000001`, so a duplicate id is disambiguated by location).
pub fn build_inventory(raws: &[RawUsb], plan: &ChannelPlan) -> Vec<DeviceInfo> {
    let mut out: Vec<DeviceInfo> = Vec::new();
    for raw in raws {
        let Some((kind, generic)) = classify(raw) else { continue };
        let location = format!("USB bus {} · device {}", raw.bus, raw.address);
        let base = format!(
            "usb:{:04x}:{:04x}:{}",
            raw.vendor_id,
            raw.product_id,
            raw.serial.clone().unwrap_or_else(|| format!("b{}d{}", raw.bus, raw.address))
        );
        out.push(DeviceInfo {
            id: base,
            kind,
            name: display_name(raw, generic),
            vendor_id: raw.vendor_id,
            product_id: raw.product_id,
            serial: raw.serial.clone(),
            manufacturer: raw.manufacturer.clone(),
            product: raw.product.clone(),
            location,
            speed: raw.speed.clone(),
            role: if kind == DeviceKind::Sdr { role_for_serial(raw.serial.as_deref(), plan) } else { None },
        });
    }
    // Disambiguate duplicate ids by appending the location.
    let ids: Vec<String> = out.iter().map(|d| d.id.clone()).collect();
    for d in out.iter_mut() {
        if ids.iter().filter(|i| **i == d.id).count() > 1 {
            d.id = format!("{}@{}", d.id, d.location.replace(' ', "").replace('·', "-"));
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Turns inventory scans into hot-plug events.
#[derive(Debug, Default)]
pub struct DeviceTracker {
    /// Known devices with their consecutive-miss counter.
    known: Vec<(DeviceInfo, u8)>,
    primed: bool,
}

impl DeviceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Currently attached devices (those not yet considered gone).
    pub fn snapshot(&self) -> Vec<DeviceInfo> {
        self.known.iter().filter(|(_, m)| *m < MISS_LIMIT).map(|(d, _)| d.clone()).collect()
    }

    /// Feeds one scan; returns the events it caused.
    ///
    /// The first scan only primes the tracker (devices already attached at
    /// start-up are reported through [`snapshot`](Self::snapshot), not as
    /// events).
    pub fn update(&mut self, scan: Vec<DeviceInfo>, now_ms: u64) -> Vec<DeviceEvent> {
        if !self.primed {
            self.known = scan.into_iter().map(|d| (d, 0)).collect();
            self.primed = true;
            return Vec::new();
        }
        let mut events = Vec::new();

        // Present now: new -> connected; known -> reset miss counter, refresh info.
        for d in &scan {
            match self.known.iter_mut().find(|(k, _)| k.id == d.id) {
                Some((k, miss)) => {
                    *miss = 0;
                    *k = d.clone();
                }
                None => {
                    self.known.push((d.clone(), 0));
                    events.push(DeviceEvent { event: DeviceEventKind::Connected, device: d.clone(), at_ms: now_ms });
                }
            }
        }
        // Absent now: count a miss; at the limit -> disconnected and forget.
        let mut gone = Vec::new();
        for (k, miss) in self.known.iter_mut() {
            if !scan.iter().any(|d| d.id == k.id) {
                *miss += 1;
                if *miss == MISS_LIMIT {
                    gone.push(k.clone());
                }
            }
        }
        self.known.retain(|(_, m)| *m < MISS_LIMIT);
        for g in gone {
            events.push(DeviceEvent { event: DeviceEventKind::Disconnected, device: g, at_ms: now_ms });
        }
        events
    }
}

/// Enumerates attached USB devices and returns the project-relevant ones.
/// Never panics; an enumeration failure yields an empty inventory.
pub fn scan_usb() -> Vec<DeviceInfo> {
    let plan = ChannelPlan::default();
    let Ok(iter) = nusb::list_devices() else { return Vec::new() };
    let raws: Vec<RawUsb> = iter
        .map(|d| RawUsb {
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            serial: d.serial_number().map(str::to_owned),
            bus: d.bus_number(),
            address: d.device_address(),
            speed: d.speed().map(|s| format!("{:?}", s)),
            interface_classes: d.interfaces().map(|i| i.class()).collect(),
        })
        .collect();
    build_inventory(&raws, &plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(vid: u16, pid: u16, serial: Option<&str>, bus: u8, addr: u8) -> RawUsb {
        RawUsb {
            vendor_id: vid,
            product_id: pid,
            manufacturer: None,
            product: None,
            serial: serial.map(str::to_owned),
            bus,
            address: addr,
            speed: None,
            interface_classes: vec![],
        }
    }

    fn rtl(serial: &str, addr: u8) -> RawUsb {
        raw(0x0bda, 0x2838, Some(serial), 1, addr)
    }

    #[test]
    fn classifies_known_hardware() {
        assert_eq!(classify(&rtl("1", 2)).unwrap().0, DeviceKind::Sdr);
        assert_eq!(classify(&raw(0x1d50, 0x60a1, None, 1, 2)).unwrap().0, DeviceKind::Sdr);
        assert_eq!(classify(&raw(0x1546, 0x01a8, None, 1, 2)).unwrap().0, DeviceKind::Gps);
        assert_eq!(classify(&raw(0x0403, 0x6001, None, 1, 2)).unwrap().0, DeviceKind::Serial);
        let mut headset = raw(0x046d, 0x0a87, None, 1, 3);
        headset.interface_classes = vec![0x01, 0x03];
        assert_eq!(classify(&headset).unwrap().0, DeviceKind::Audio);
    }

    #[test]
    fn ignores_unrelated_devices() {
        // A mouse (HID class 0x03) and a flash drive (mass storage 0x08).
        let mut mouse = raw(0x046d, 0xc077, None, 1, 4);
        mouse.interface_classes = vec![0x03];
        let mut stick = raw(0x0781, 0x5567, None, 1, 5);
        stick.interface_classes = vec![0x08];
        assert!(classify(&mouse).is_none());
        assert!(classify(&stick).is_none());
    }

    #[test]
    fn inventory_assigns_roles_from_serial_lock_plan() {
        let plan = ChannelPlan::default();
        let inv = build_inventory(&[rtl("00000001", 2), rtl("00000002", 3), rtl("99999999", 4)], &plan);
        let roles: Vec<_> = inv.iter().map(|d| d.role.clone()).collect();
        assert!(roles.contains(&Some("SDR-1".into())));
        assert!(roles.contains(&Some("SDR-2".into())));
        assert!(roles.contains(&None), "unknown serial stays unassigned");
    }

    #[test]
    fn duplicate_serials_get_unique_ids() {
        // Two dongles from the same batch commonly both report serial 00000001.
        let inv = build_inventory(&[rtl("00000001", 2), rtl("00000001", 3)], &ChannelPlan::default());
        assert_eq!(inv.len(), 2);
        assert_ne!(inv[0].id, inv[1].id);
    }

    #[test]
    fn product_string_is_used_as_name() {
        let mut r = rtl("1", 2);
        r.product = Some("RTL2838UHIDIR".into());
        let inv = build_inventory(&[r], &ChannelPlan::default());
        assert_eq!(inv[0].name, "RTL2838UHIDIR");
        let inv = build_inventory(&[rtl("1", 2)], &ChannelPlan::default());
        assert_eq!(inv[0].name, "RTL-SDR receiver");
    }

    fn inv(devs: &[RawUsb]) -> Vec<DeviceInfo> {
        build_inventory(devs, &ChannelPlan::default())
    }

    #[test]
    fn first_scan_primes_without_events() {
        let mut t = DeviceTracker::new();
        let ev = t.update(inv(&[rtl("00000001", 2)]), 1000);
        assert!(ev.is_empty());
        assert_eq!(t.snapshot().len(), 1);
    }

    #[test]
    fn connect_is_reported_immediately() {
        let mut t = DeviceTracker::new();
        t.update(inv(&[]), 0);
        let ev = t.update(inv(&[rtl("00000001", 2)]), 1000);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].event, DeviceEventKind::Connected);
        assert_eq!(ev[0].device.role.as_deref(), Some("SDR-1"));
        assert_eq!(ev[0].at_ms, 1000);
    }

    #[test]
    fn disconnect_needs_two_consecutive_misses() {
        let mut t = DeviceTracker::new();
        t.update(inv(&[rtl("00000001", 2)]), 0);
        assert!(t.update(inv(&[]), 1000).is_empty(), "one miss is not enough");
        assert_eq!(t.snapshot().len(), 1, "still counted as attached after one miss");
        let ev = t.update(inv(&[]), 2000);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].event, DeviceEventKind::Disconnected);
        assert!(t.snapshot().is_empty());
        // No repeat events afterwards.
        assert!(t.update(inv(&[]), 3000).is_empty());
    }

    #[test]
    fn brief_dropout_is_not_reported() {
        let mut t = DeviceTracker::new();
        let d = inv(&[rtl("00000001", 2)]);
        t.update(d.clone(), 0);
        assert!(t.update(vec![], 1000).is_empty());
        assert!(t.update(d.clone(), 2000).is_empty(), "re-appeared: no connect event either");
        assert!(t.update(vec![], 3000).is_empty(), "miss counter restarted");
    }

    #[test]
    fn reconnect_after_disconnect_is_a_new_connect() {
        let mut t = DeviceTracker::new();
        let d = inv(&[rtl("00000001", 2)]);
        t.update(d.clone(), 0);
        t.update(vec![], 1000);
        t.update(vec![], 2000);
        let ev = t.update(d, 3000);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].event, DeviceEventKind::Connected);
    }

    #[test]
    fn mixed_changes_in_one_scan() {
        let mut t = DeviceTracker::new();
        t.update(inv(&[rtl("00000001", 2), rtl("00000002", 3)]), 0);
        t.update(inv(&[rtl("00000001", 2), rtl("00000003", 4)]), 1000);
        let ev = t.update(inv(&[rtl("00000001", 2), rtl("00000003", 4)]), 2000);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].event, DeviceEventKind::Disconnected);
        assert_eq!(ev[0].device.serial.as_deref(), Some("00000002"));
    }

    #[test]
    fn scan_usb_never_panics() {
        // On CI / containers there may be no USB bus; the call must just return.
        let _ = scan_usb();
    }
}
