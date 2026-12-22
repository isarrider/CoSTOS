//! The real HAT on a Raspberry Pi (Linux).
//!
//! | Part | Through | Why |
//! |---|---|---|
//! | GPIO lines | the GPIO character device (`gpiocdev`, uAPI v2), lines found by their names `GPIOn` | works the same on the Pi 3/4 (`gpiochip0`) and the Pi 5 (RP1); the deprecated sysfs GPIO interface isn't used |
//! | Edge timestamps | kernel timestamps (`CLOCK_MONOTONIC`, taken in the interrupt) | the S1 decoder needs the edge's time, not the time the program got round to reading it |
//! | PWM | `/sys/class/pwm/pwmchipN/pwmM` | the hardware PWM keeps running between control seconds; needs the `pwm` overlay (HAT-1wire 6) |
//! | 1-Wire | the kernel's `w1-gpio` + `w1_therm` in `/sys/bus/w1/devices`, with the bulk conversion (`therm_bulk_read`) | two buses converted at once in 750 ms; the kernel handles timing, CRC and retries |
//!
//! Everything here needs the user to be allowed to use the GPIO chip and
//! the PWM (group `gpio` on Raspberry Pi OS; in Docker the devices and
//! `/sys` passed through, ARCHITECTURE 9).

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use costos_core::Duty;
use costos_pt1000::edges::Edge;
use gpiocdev::Request;
use gpiocdev::line::{EdgeDetection, EdgeKind, EventClock, Offset, Value};

use crate::io::{
    Capture, EdgeInput, HatLines, Input, OneWire, OneWireError, Output, PwmOut, S1Lines,
};
use crate::pins;

/// Name the lines are requested under (shown by `gpioinfo`).
const CONSUMER: &str = "costos";

/// Where the PWM and the 1-Wire buses are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxConfig {
    /// The PWM chip directory, e.g. `/sys/class/pwm/pwmchip0`.
    pub pwm_chip: PathBuf,
    /// The channel on it carrying GPIO 18 (Pi 3/4: 0; Pi 5 RP1: 2).
    pub pwm_channel: u32,
    /// The 1-Wire devices directory (`/sys/bus/w1/devices`).
    pub w1_devices: PathBuf,
}

impl LinuxConfig {
    /// Finds the PWM for GPIO 18 on this Pi: on a Pi 5 the RP1 PWM (the
    /// chip with 4 channels, channel 2), otherwise `pwmchip0` channel 0.
    pub fn detect() -> io::Result<Self> {
        let model = fs::read_to_string("/proc/device-tree/model").unwrap_or_default();
        let (pwm_chip, pwm_channel) = if model.contains("Raspberry Pi 5") {
            (find_pwm_chip(Path::new("/sys/class/pwm"), 4)?, 2)
        } else {
            (PathBuf::from("/sys/class/pwm/pwmchip0"), 0)
        };
        Ok(Self {
            pwm_chip,
            pwm_channel,
            w1_devices: PathBuf::from("/sys/bus/w1/devices"),
        })
    }
}

/// The first `pwmchipN` under `class` with `npwm` channels.
fn find_pwm_chip(class: &Path, npwm: u32) -> io::Result<PathBuf> {
    let mut chips: Vec<PathBuf> = fs::read_dir(class)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pwmchip"))
        })
        .collect();
    chips.sort();
    chips
        .into_iter()
        .find(|p| {
            fs::read_to_string(p.join("npwm"))
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                == Some(npwm)
        })
        .ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                format!(
                    "no PWM chip with {npwm} channels in {} (is the pwm overlay enabled? HAT-1wire 6)",
                    class.display()
                ),
            )
        })
}

/// Opens every line of the HAT.
pub fn open(cfg: &LinuxConfig) -> io::Result<HatLines> {
    let out = |g: u32| -> io::Result<Box<dyn Output>> { Ok(Box::new(GpioOut::open(g)?)) };
    Ok(HatLines {
        s1: S1Lines {
            select: [
                out(pins::PT_SEL)?,
                out(pins::REF_LO_SEL)?,
                out(pins::REF_MID_SEL)?,
                out(pins::REF_HI_SEL)?,
            ],
            duty: Box::new(GpioEdges::open(pins::DUTY_IN)?),
        },
        heartbeat: out(pins::WD_HB)?,
        wd_readback: Box::new(GpioIn::open(pins::WD_RB)?),
        pwm: Box::new(SysfsPwm::open(&cfg.pwm_chip, cfg.pwm_channel)?),
        // Rev B (D33 there: R31 10 kΩ) reads the terminal through a
        // divider: not inverted. `open_inverted` stays for the transistor
        // readback of the H3 design (HAT-development 10.3).
        pwm_readback: Box::new(GpioEdges::open(pins::RB1)?),
        relay: out(pins::REL1)?,
        onewire: Box::new(SysfsOneWire::new(&cfg.w1_devices)),
    })
}

fn gpio_err(gpio: u32, e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("GPIO {gpio}: {e}"))
}

/// Finds a GPIO line by its name (`GPIO27`). Not found is either the
/// wrong machine or a container without the GPIO chips: the message says
/// how to fix the latter, as it is what someone who forgot
/// `--privileged` sees first (found testing the image, 21 Dec 2026).
fn find(gpio: u32) -> io::Result<gpiocdev::FoundLine> {
    gpiocdev::find_named_line(&pins::line_name(gpio)).ok_or_else(|| {
        io::Error::new(
            ErrorKind::NotFound,
            format!(
                "line GPIO{gpio} not found: not a Raspberry Pi, or no access to \
                 /dev/gpiochip* (in Docker: run with --privileged, or pass the \
                 GPIO chips with --device; docs/bring-up.md, sections 6 and 7)"
            ),
        )
    })
}

/// An output line.
struct GpioOut {
    req: Request,
    offset: Offset,
    gpio: u32,
}

impl GpioOut {
    fn open(gpio: u32) -> io::Result<Self> {
        let line = find(gpio)?;
        let req = Request::builder()
            .with_found_line(&line)
            .with_consumer(CONSUMER)
            // Start low: every output of the HAT is "off" when low.
            .as_output(Value::Inactive)
            .request()
            .map_err(|e| gpio_err(gpio, e))?;
        Ok(Self {
            req,
            offset: line.info.offset,
            gpio,
        })
    }
}

impl Output for GpioOut {
    fn set(&mut self, high: bool) -> io::Result<()> {
        let v = if high { Value::Active } else { Value::Inactive };
        self.req
            .set_value(self.offset, v)
            .map(|_| ())
            .map_err(|e| gpio_err(self.gpio, e))
    }
}

/// An input line.
struct GpioIn {
    req: Request,
    offset: Offset,
    gpio: u32,
}

impl GpioIn {
    fn open(gpio: u32) -> io::Result<Self> {
        let line = find(gpio)?;
        let req = Request::builder()
            .with_found_line(&line)
            .with_consumer(CONSUMER)
            .as_input()
            .request()
            .map_err(|e| gpio_err(gpio, e))?;
        Ok(Self {
            req,
            offset: line.info.offset,
            gpio,
        })
    }
}

impl Input for GpioIn {
    fn get(&mut self) -> io::Result<bool> {
        self.req
            .value(self.offset)
            .map(|v| v == Value::Active)
            .map_err(|e| gpio_err(self.gpio, e))
    }
}

/// An input with edge events and kernel timestamps.
struct GpioEdges {
    req: Request,
    offset: Offset,
    gpio: u32,
}

impl GpioEdges {
    fn open(gpio: u32) -> io::Result<Self> {
        Self::open_with(gpio, false)
    }

    /// An input whose pin is low when the signal is high: the kernel
    /// inverts the level and the edges (`active_low`), so the decoding
    /// sees the signal itself. D33's PWM readback (Q21 pulls GPIO 6 low
    /// while the terminal is above about 2.1 V).
    #[allow(dead_code)] // the H3 design's transistor readback; rev B uses a divider
    fn open_inverted(gpio: u32) -> io::Result<Self> {
        Self::open_with(gpio, true)
    }

    fn open_with(gpio: u32, inverted: bool) -> io::Result<Self> {
        let line = find(gpio)?;
        let mut b = Request::builder();
        b.with_found_line(&line)
            .with_consumer(CONSUMER)
            .as_input()
            .with_edge_detection(EdgeDetection::BothEdges)
            .with_event_clock(EventClock::Monotonic);
        if inverted {
            b.as_active_low();
        }
        let req = b.request().map_err(|e| gpio_err(gpio, e))?;
        Ok(Self {
            req,
            offset: line.info.offset,
            gpio,
        })
    }
}

impl EdgeInput for GpioEdges {
    fn capture(&mut self, window: Duration) -> io::Result<Capture> {
        let err = |e| gpio_err(self.gpio, e);
        // Edges queued before the window belong to the previous selection.
        while self.req.has_edge_event().map_err(err)? {
            self.req.read_edge_event().map_err(err)?;
        }
        let mut edges = Vec::with_capacity(128);
        let t0 = Instant::now();
        loop {
            let left = window.saturating_sub(t0.elapsed());
            if left.is_zero() {
                break;
            }
            if self.req.wait_edge_event(left).map_err(err)? {
                let ev = self.req.read_edge_event().map_err(err)?;
                edges.push(Edge {
                    t_ns: ev.timestamp_ns,
                    rising: ev.kind == EdgeKind::Rising,
                });
            }
        }
        let level_high = self.req.value(self.offset).map_err(err)? == Value::Active;
        Ok(Capture { edges, level_high })
    }
}

/// Hardware PWM through sysfs.
struct SysfsPwm {
    dir: PathBuf,
    period_ns: u64,
    enabled: bool,
}

fn write(path: &Path, value: &str) -> io::Result<()> {
    fs::write(path, value).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

impl SysfsPwm {
    /// Exports the channel if needed and waits for udev to make it usable.
    fn open(chip: &Path, channel: u32) -> io::Result<Self> {
        let dir = chip.join(format!("pwm{channel}"));
        if !dir.exists() {
            write(&chip.join("export"), &channel.to_string())?;
        }
        let t0 = Instant::now();
        while !dir.join("enable").exists() && t0.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        let period_ns = fs::read_to_string(dir.join("period"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        Ok(Self {
            dir,
            period_ns,
            enabled: false,
        })
    }
}

impl PwmOut for SysfsPwm {
    fn set(&mut self, freq_hz: u32, duty: Duty) -> io::Result<()> {
        let period = 1_000_000_000_u64
            .checked_div(u64::from(freq_hz))
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "PWM frequency 0"))?;
        if period != self.period_ns {
            // The duty must never exceed the period: zero it first.
            write(&self.dir.join("duty_cycle"), "0")?;
            write(&self.dir.join("period"), &period.to_string())?;
            self.period_ns = period;
        }
        let on = period.saturating_mul(u64::from(duty.percent())) / 100;
        write(&self.dir.join("duty_cycle"), &on.to_string())?;
        if !self.enabled {
            write(&self.dir.join("enable"), "1")?;
            self.enabled = true;
        }
        Ok(())
    }
}

/// The kernel's 1-Wire buses.
struct SysfsOneWire {
    base: PathBuf,
}

/// Family codes of the temperature sensors `w1_therm` handles.
const THERM_FAMILIES: [&str; 5] = ["10", "22", "28", "3b", "42"];

impl SysfsOneWire {
    fn new(base: &Path) -> Self {
        Self {
            base: base.to_path_buf(),
        }
    }

    fn entries(&self) -> io::Result<Vec<String>> {
        let mut v: Vec<String> = fs::read_dir(&self.base)?
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        v.sort();
        Ok(v)
    }
}

impl OneWire for SysfsOneWire {
    fn devices(&mut self) -> io::Result<Vec<String>> {
        Ok(self
            .entries()?
            .into_iter()
            .filter(|n| {
                crate::onewire::is_rom_id(n)
                    && n.get(..2)
                        .is_some_and(|f| THERM_FAMILIES.contains(&f.to_ascii_lowercase().as_str()))
            })
            .collect())
    }

    fn start_conversion(&mut self) -> io::Result<bool> {
        let masters: Vec<PathBuf> = self
            .entries()?
            .into_iter()
            .filter(|n| n.starts_with("w1_bus_master"))
            .map(|n| self.base.join(n).join("therm_bulk_read"))
            .filter(|p| p.exists())
            .collect();
        if masters.is_empty() {
            return Ok(false);
        }
        for m in &masters {
            write(m, "trigger\n")?;
        }
        Ok(true)
    }

    fn read_millicelsius(&mut self, rom: &str) -> Result<i32, OneWireError> {
        match fs::read_to_string(self.base.join(rom).join("temperature")) {
            Ok(s) => s
                .trim()
                .parse()
                .map_err(|_| OneWireError::Io(format!("unreadable value {s:?}"))),
            Err(e) if e.kind() == ErrorKind::NotFound => Err(OneWireError::Missing),
            Err(e) => Err(OneWireError::Io(e.to_string())),
        }
    }

    fn scratchpad(&mut self, rom: &str) -> Result<[u8; 9], OneWireError> {
        // w1_therm's `w1_slave`: the scratchpad as hex with the kernel's CRC
        // verdict, then the temperature. Reading it converts (≈ 750 ms).
        match fs::read_to_string(self.base.join(rom).join("w1_slave")) {
            Ok(s) => crate::ds18b20::parse_w1_slave(&s).ok_or_else(|| {
                OneWireError::Io(format!("scratchpad unreadable or CRC wrong: {s:?}"))
            }),
            Err(e) if e.kind() == ErrorKind::NotFound => Err(OneWireError::Missing),
            Err(e) => Err(OneWireError::Io(e.to_string())),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costos-hal-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The w1 sysfs layout: devices listed, bulk trigger written to every
    /// bus master, values and missing sensors.
    #[test]
    fn onewire_sysfs() {
        let base = tmp("w1");
        for m in ["w1_bus_master1", "w1_bus_master2"] {
            fs::create_dir_all(base.join(m)).unwrap();
            fs::write(base.join(m).join("therm_bulk_read"), "").unwrap();
        }
        fs::create_dir_all(base.join("28-0123456789ab")).unwrap();
        fs::write(base.join("28-0123456789ab/temperature"), "45250\n").unwrap();
        fs::create_dir_all(base.join("00-notasensor00")).unwrap();
        let mut w1 = SysfsOneWire::new(&base);
        assert_eq!(w1.devices().unwrap(), vec!["28-0123456789ab"]);
        assert!(w1.start_conversion().unwrap());
        assert_eq!(
            fs::read_to_string(base.join("w1_bus_master2/therm_bulk_read")).unwrap(),
            "trigger\n"
        );
        assert_eq!(w1.read_millicelsius("28-0123456789ab"), Ok(45_250));
        // Below 0 °C (ARCHITECTURE 6.1 rule 15): the kernel's w1_therm
        // sign-extends the chip's 16-bit value and writes it as signed
        // text; read as anything unsigned, −10.125 °C would become about
        // +4,000 °C. A frozen store-room pipe must read as cold.
        fs::write(base.join("28-0123456789ab/temperature"), "-10125\n").unwrap();
        assert_eq!(w1.read_millicelsius("28-0123456789ab"), Ok(-10_125));
        fs::write(base.join("28-0123456789ab/temperature"), "45250\n").unwrap();
        // The scratchpad from w1_slave, CRC checked; a wrong CRC is an error.
        let sp = [0xd4, 0x02, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10];
        let crc = crate::ds18b20::crc8(&sp);
        let line = format!("d4 02 4b 46 7f ff 0c 10 {crc:02x}");
        fs::write(
            base.join("28-0123456789ab/w1_slave"),
            format!("{line} : crc={crc:02x} YES\n{line} t=45250\n"),
        )
        .unwrap();
        assert_eq!(w1.scratchpad("28-0123456789ab").unwrap()[..8], sp);
        fs::write(base.join("28-0123456789ab/w1_slave"), "d4 02 : crc=00 NO\n").unwrap();
        assert!(matches!(
            w1.scratchpad("28-0123456789ab"),
            Err(OneWireError::Io(_))
        ));
        assert_eq!(w1.scratchpad("28-aaaaaaaaaaaa"), Err(OneWireError::Missing));
        assert_eq!(
            w1.read_millicelsius("28-aaaaaaaaaaaa"),
            Err(OneWireError::Missing)
        );
        // Without bulk support: no trigger, every read converts itself.
        fs::remove_file(base.join("w1_bus_master1/therm_bulk_read")).unwrap();
        fs::remove_file(base.join("w1_bus_master2/therm_bulk_read")).unwrap();
        assert!(!w1.start_conversion().unwrap());
        fs::remove_dir_all(&base).unwrap();
    }

    /// Only well-formed ROM IDs of the temperature families are sensors:
    /// a valid ID of another family (00) and a `28-` name that isn't an
    /// ID are not. An unreadable value (here: a directory where the file
    /// should be) is an I/O error, not a missing sensor.
    #[test]
    fn onewire_sysfs_filters_and_errors() {
        let base = tmp("w1-filter");
        for d in [
            "28-0123456789ab",
            "00-0123456789ab",
            "28-zz",
            "3b-0000000000aa",
        ] {
            fs::create_dir_all(base.join(d)).unwrap();
        }
        let mut w1 = SysfsOneWire::new(&base);
        assert_eq!(
            w1.devices().unwrap(),
            vec!["28-0123456789ab", "3b-0000000000aa"]
        );
        fs::create_dir_all(base.join("28-0123456789ab/temperature")).unwrap();
        fs::create_dir_all(base.join("28-0123456789ab/w1_slave")).unwrap();
        assert!(matches!(
            w1.read_millicelsius("28-0123456789ab"),
            Err(OneWireError::Io(_))
        ));
        assert!(matches!(
            w1.scratchpad("28-0123456789ab"),
            Err(OneWireError::Io(_))
        ));
        fs::remove_dir_all(&base).unwrap();
    }

    /// An exported channel isn't exported again and opens at once; an
    /// unexported one is exported and waited for until udev has made it
    /// usable (its `enable` exists), within the 2 s allowed.
    #[test]
    fn pwm_export_and_wait() {
        let chip = tmp("pwm-export");
        let ch = chip.join("pwm2");
        fs::create_dir_all(&ch).unwrap();
        for f in ["enable", "period", "duty_cycle"] {
            fs::write(ch.join(f), "0").unwrap();
        }
        let t0 = Instant::now();
        drop(SysfsPwm::open(&chip, 2).unwrap());
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        assert!(!chip.join("export").exists(), "already exported");

        fs::remove_dir_all(&ch).unwrap();
        let ch2 = ch.clone();
        // "udev": the channel's files appear 100 ms after the export.
        let udev = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            fs::create_dir_all(&ch2).unwrap();
            for f in ["period", "duty_cycle", "enable"] {
                fs::write(ch2.join(f), "0").unwrap();
            }
        });
        let t0 = Instant::now();
        drop(SysfsPwm::open(&chip, 2).unwrap());
        assert!(ch.join("enable").exists(), "waited for udev");
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t0.elapsed()
        );
        assert_eq!(fs::read_to_string(chip.join("export")).unwrap(), "2");
        udev.join().unwrap();
        fs::remove_dir_all(&chip).unwrap();
    }

    /// The PWM sysfs layout: export, period, duty, enable, in the order the
    /// kernel needs (duty never above the period).
    #[test]
    fn pwm_sysfs() {
        let chip = tmp("pwm");
        let ch = chip.join("pwm2");
        fs::create_dir_all(&ch).unwrap();
        for f in ["enable", "period", "duty_cycle"] {
            fs::write(ch.join(f), "0").unwrap();
        }
        let mut pwm = SysfsPwm::open(&chip, 2).unwrap();
        pwm.set(500, Duty::new(30).unwrap()).unwrap();
        let rd = |f: &str| fs::read_to_string(ch.join(f)).unwrap();
        assert_eq!(rd("period"), "2000000");
        assert_eq!(rd("duty_cycle"), "600000");
        assert_eq!(rd("enable"), "1");
        pwm.set(500, Duty::FULL).unwrap();
        assert_eq!(rd("duty_cycle"), "2000000");
        assert!(pwm.set(0, Duty::OFF).is_err());
        fs::remove_dir_all(&chip).unwrap();
    }

    #[test]
    fn finds_the_pi5_pwm_chip() {
        let class = tmp("pwmclass");
        for (n, npwm) in [("pwmchip0", "2"), ("pwmchip2", "4")] {
            fs::create_dir_all(class.join(n)).unwrap();
            fs::write(class.join(n).join("npwm"), npwm).unwrap();
        }
        assert_eq!(find_pwm_chip(&class, 4).unwrap(), class.join("pwmchip2"));
        assert!(find_pwm_chip(&class, 8).is_err());
        fs::remove_dir_all(&class).unwrap();
    }
}

/// The GPIO lines against the **kernel's own simulated GPIO chip**
/// (`gpio-sim`, Linux 5.17 and later): real character device, real
/// interrupts and timestamps, only the wires are simulated. This is the
/// part of the file no other test can reach (ARCHITECTURE 8.8).
///
/// Needs root and the kernel module, so the test is `#[ignore]`d; CI runs
/// it in the job "GPIO on the kernel's simulator":
///
/// ```sh
/// sudo modprobe gpio-sim
/// sudo -E env "PATH=$PATH" cargo test -p costos-hal gpio_sim -- --ignored
/// ```
#[cfg(test)]
mod gpio_sim_tests {
    use super::*;

    /// A simulated chip with the Pi's 28 header lines, `GPIO0` … `GPIO27`.
    /// It lives in configfs and disappears on drop.
    struct SimChip {
        config: PathBuf,
        lines: PathBuf,
    }

    impl SimChip {
        fn new() -> Self {
            let config = PathBuf::from(format!(
                "/sys/kernel/config/gpio-sim/costos-{}",
                std::process::id()
            ));
            let bank = config.join("bank0");
            fs::create_dir_all(&bank).expect("gpio-sim loaded, configfs mounted, root?");
            fs::write(bank.join("num_lines"), "28").unwrap();
            for n in 0..28 {
                let line = bank.join(format!("line{n}"));
                fs::create_dir(&line).unwrap();
                fs::write(line.join("name"), format!("GPIO{n}")).unwrap();
            }
            fs::write(config.join("live"), "1").unwrap();
            let read = |p: PathBuf| fs::read_to_string(p).unwrap().trim().to_owned();
            let lines = Path::new("/sys/devices/platform")
                .join(read(config.join("dev_name")))
                .join(read(bank.join("chip_name")));
            // udev makes /dev/gpiochipN a moment later.
            let dev = Path::new("/dev").join(read(bank.join("chip_name")));
            let t0 = Instant::now();
            while !dev.exists() && t0.elapsed() < Duration::from_secs(5) {
                thread::sleep(Duration::from_millis(20));
            }
            Self { config, lines }
        }

        /// What an output line drives.
        fn level(&self, gpio: u32) -> bool {
            let f = self.lines.join(format!("sim_gpio{gpio}/value"));
            fs::read_to_string(f).unwrap().trim() == "1"
        }

        /// The outside world pulls an input line up or down.
        fn pull(&self, gpio: u32, up: bool) {
            pull(&self.lines, gpio, up);
        }
    }

    fn pull(lines: &Path, gpio: u32, up: bool) {
        let v = if up { "pull-up" } else { "pull-down" };
        fs::write(lines.join(format!("sim_gpio{gpio}/pull")), v).unwrap();
    }

    impl Drop for SimChip {
        fn drop(&mut self) {
            let _ = fs::write(self.config.join("live"), "0");
            for n in 0..28 {
                let _ = fs::remove_dir(self.config.join(format!("bank0/line{n}")));
            }
            let _ = fs::remove_dir(self.config.join("bank0"));
            let _ = fs::remove_dir(&self.config);
        }
    }

    /// One test for everything: the lines are found by name, so two chips
    /// with the same names at a time would be ambiguous.
    #[test]
    #[ignore = "needs root and the gpio-sim kernel module (CI runs it)"]
    fn gpio_sim_every_line_of_the_hat() {
        let chip = SimChip::new();

        // Outputs: low from the moment they are opened (every HAT output
        // is off when low), then as set.
        let mut out = GpioOut::open(pins::REL1).unwrap();
        assert!(!chip.level(pins::REL1));
        out.set(true).unwrap();
        assert!(chip.level(pins::REL1));
        out.set(false).unwrap();
        assert!(!chip.level(pins::REL1));
        // A line is held by one program only: a second open says which.
        let e = GpioOut::open(pins::REL1).err().unwrap().to_string();
        assert!(e.contains(&format!("GPIO {}", pins::REL1)), "{e}");
        drop(out);

        // A line the machine doesn't have.
        let e = find(99).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);

        // Inputs follow the outside.
        let mut input = GpioIn::open(pins::WD_RB).unwrap();
        for up in [true, false, true] {
            chip.pull(pins::WD_RB, up);
            assert_eq!(input.get().unwrap(), up);
        }
        drop(input);

        // Edges: both directions, in order, with the kernel's time.
        let mut edges = GpioEdges::open(pins::DUTY_IN).unwrap();
        // Queued before the window: they belong to the sensor selected
        // before and must not be counted.
        chip.pull(pins::DUTY_IN, true);
        chip.pull(pins::DUTY_IN, false);
        thread::sleep(Duration::from_millis(20));
        let lines = chip.lines.clone();
        let wave = thread::spawn(move || {
            // 30 periods of 10 ms, 3 ms high.
            thread::sleep(Duration::from_millis(50));
            for _ in 0..30 {
                pull(&lines, pins::DUTY_IN, true);
                thread::sleep(Duration::from_millis(3));
                pull(&lines, pins::DUTY_IN, false);
                thread::sleep(Duration::from_millis(7));
            }
        });
        let c = edges.capture(Duration::from_millis(900)).unwrap();
        wave.join().unwrap();
        assert_eq!(c.edges.len(), 60, "{c:?}");
        assert!(!c.level_high);
        for (k, e) in c.edges.iter().enumerate() {
            assert_eq!(e.rising, k % 2 == 0, "edge {k}");
        }
        for w in c.edges.windows(2) {
            let (a, b) = (w.first().unwrap(), w.last().unwrap());
            // The sleeps are lower bounds; a busy runner stretches them.
            let want: u64 = if a.rising { 3_000_000 } else { 7_000_000 };
            let dt = b.t_ns.saturating_sub(a.t_ns);
            assert!(dt > want / 10 * 9, "{dt} ns after {a:?}");
        }
        // No edges: the level tells stuck high from stuck low.
        for up in [true, false] {
            chip.pull(pins::DUTY_IN, up);
            thread::sleep(Duration::from_millis(5));
            let c = edges.capture(Duration::from_millis(20)).unwrap();
            assert_eq!((c.edges.len(), c.level_high), (0, up));
        }
        drop(edges);

        // Inverted by the kernel: a low pin is a high signal, and its
        // falling edge a rising one.
        chip.pull(pins::RB1, true);
        let mut inv = GpioEdges::open_inverted(pins::RB1).unwrap();
        let lines = chip.lines.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            pull(&lines, pins::RB1, false);
        });
        let c = inv.capture(Duration::from_millis(300)).unwrap();
        t.join().unwrap();
        assert_eq!(c.edges.len(), 1);
        assert!(c.edges.iter().all(|e| e.rising) && c.level_high);
        drop(inv);

        // The whole HAT at once, each output on its own pin.
        let pwm = std::env::temp_dir().join(format!("costos-gpiosim-{}", std::process::id()));
        fs::create_dir_all(pwm.join("pwm0")).unwrap();
        for f in ["enable", "period", "duty_cycle"] {
            fs::write(pwm.join("pwm0").join(f), "0").unwrap();
        }
        let mut hat = open(&LinuxConfig {
            pwm_chip: pwm.clone(),
            pwm_channel: 0,
            w1_devices: pwm.clone(),
        })
        .unwrap();
        let outputs = [
            pins::PT_SEL,
            pins::REF_LO_SEL,
            pins::REF_MID_SEL,
            pins::REF_HI_SEL,
            pins::WD_HB,
            pins::REL1,
        ];
        let on = |chip: &SimChip| -> Vec<u32> {
            outputs.iter().copied().filter(|g| chip.level(*g)).collect()
        };
        assert!(on(&chip).is_empty(), "everything low after opening");
        let mut each: Vec<&mut Box<dyn Output>> = hat.s1.select.iter_mut().collect();
        each.push(&mut hat.heartbeat);
        each.push(&mut hat.relay);
        for (line, gpio) in each.into_iter().zip(outputs) {
            line.set(true).unwrap();
            assert_eq!(on(&chip), [gpio]);
            line.set(false).unwrap();
        }
        drop(hat);
        fs::remove_dir_all(pwm).unwrap();
    }
}
