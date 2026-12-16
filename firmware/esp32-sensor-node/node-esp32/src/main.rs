//! ESP32-S3 binding for the AeroPulse-NG sensor node.
//!
//! STATUS: **UNVERIFIED.** Written against the esp-hal 1.x API from documentation; it has not been
//! compiled, flashed or run. All behaviour that matters (framing, NMEA validation, heartbeat
//! honesty, watchdog policy, back-pressure) lives in `aeropulse-node-core` and IS tested on the host.
//! Expect to fix API details (peripheral names, builder methods) on the first build.
//!
//! Pin plan (change to match the board; verify against the pinout of the exact dev kit):
//!   GNSS UART1: RX=GPIO18, TX=GPIO17 (9600 default on many u-blox modules; configure the module to
//!               115200 + NMEA GGA/RMC/GSA/HDT at 1 Hz-5 Hz, then set GNSS_BAUD below)
//!   PPS input : GPIO4 (rising edge)
//!   I2C IMU   : SDA=GPIO8, SCL=GPIO9
//!   Host link : the S3's native USB (appears as /dev/ttyACM0 on the Pi)
//! Wi-Fi and Bluetooth are never initialised in this firmware.
#![no_std]
#![no_main]

use aeropulse_node_core::app::{Board, Node};
use esp_backtrace as _;
use esp_hal::{
    gpio::{Input, InputConfig, Pull},
    main,
    time::Instant,
    uart::{Config as UartConfig, Uart},
    usb_serial_jtag::UsbSerialJtag,
};

const GNSS_BAUD: u32 = 9_600;
const NODE_ID: u8 = 1;

struct Hw<'d> {
    gnss: Uart<'d, esp_hal::Blocking>,
    usb: UsbSerialJtag<'d, esp_hal::Blocking>,
    pps: Input<'d>,
    pps_prev: bool,
    boot: Instant,
}

impl<'d> Board for Hw<'d> {
    fn millis(&mut self) -> u32 {
        (self.boot.elapsed().as_millis() & 0xFFFF_FFFF) as u32
    }
    fn micros(&mut self) -> u32 {
        (self.boot.elapsed().as_micros() & 0xFFFF_FFFF) as u32
    }
    fn gnss_read(&mut self) -> Option<u8> {
        let mut b = [0u8; 1];
        match self.gnss.read_buffered(&mut b) {
            Ok(1) => Some(b[0]),
            _ => None,
        }
    }
    fn pps_edge(&mut self) -> bool {
        // Polled edge detection: fine at 1 Hz; replace with a GPIO interrupt + timestamp capture
        // for sub-millisecond PPS timing if the Pi will use it for time discipline.
        let now = self.pps.is_high();
        let edge = now && !self.pps_prev;
        self.pps_prev = now;
        edge
    }
    fn imu_read(&mut self) -> Option<([f32; 3], [f32; 3], f32)> {
        // No IMU driver yet: the sensor part has not been chosen. Returning None makes the
        // heartbeat report imu_ok = false, so the Pi never trusts a compass that does not exist.
        None
    }
    fn host_write(&mut self, frame: &[u8]) -> bool {
        // Non-blocking: if the host is not reading, drop the frame instead of stalling the loop.
        self.usb.write(frame).is_ok()
    }
    fn feed_watchdog(&mut self) {
        // TODO(first build): enable the main-system watchdog (TIMG0 MWDT) with a ~2 s timeout and feed it here.
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let gnss = Uart::new(p.UART1, UartConfig::default().with_baudrate(GNSS_BAUD))
        .expect("uart config")
        .with_rx(p.GPIO18)
        .with_tx(p.GPIO17);
    let usb = UsbSerialJtag::new(p.USB_DEVICE);
    let pps = Input::new(p.GPIO4, InputConfig::default().with_pull(Pull::Down));
    let hw = Hw { gnss, usb, pps, pps_prev: false, boot: Instant::now() };
    let mut node = Node::new(hw, NODE_ID);
    loop {
        node.step();
    }
}
