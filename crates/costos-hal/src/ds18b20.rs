//! Is a DS18B20 genuine, or a clone? Told from harmless reads only.
//!
//! Most DS18B20 probes sold online carry clones of very different quality
//! (offsets of several kelvin, noise, no parasitic power, a stuck power-on
//! value). Chris Petrich surveyed them and documented how to recognise the
//! families: <https://github.com/cpetrich/counterfeit_DS18B20>. This module
//! applies the part of that work that needs **no undocumented function
//! codes** (sending those "may render it permanently useless", the survey
//! warns): the ROM code, which the kernel shows as the device's name, and
//! the 9-byte scratchpad, which the kernel's `w1_slave` file shows anyway.
//!
//! | Check | Genuine (family A1) | Clone hints |
//! |---|---|---|
//! | Family code (ROM byte 0) | `0x28` | anything else is no DS18B20 (`0x10` DS18S20, `0x22` DS1822, `0x3b` MAX31850 …) |
//! | ROM bytes 5 and 6 (the two before the CRC) | both `00`: the kernel's name starts `28-0000` | anything else: a clone. `28-…-00-00-00` (bytes 4–6 zero) also fits the A3 clone made to pass this test |
//! | ROM byte 1 | — | `0xFF` with byte 2 `0x64`: family C; `0xFF`: B2 (7Q-Tek); `0xAA`: B1 (GXCAS) |
//! | Scratchpad byte 5 / byte 7 (reserved) | `0xFF` / `0x10` | byte 7 `0x66`: family D (noisy, errors up to 3 K, no parasitic power) |
//! | Scratchpad byte 6 (reserved) after a conversion | `0x10` minus the low nibble of byte 0, so byte 0 + byte 6 ends in nibble 0 | stuck at `0x0C`: B1/B2/F; `0x20` minus the nibble: G |
//!
//! The verdict is deliberately cautious: **Clone** when a test fails,
//! **Suspect** when the ROM is one a clone imitates (or the scratchpad
//! couldn't be read), and **Likely genuine** only when everything checked
//! matches family A1. Harmless reads can't prove a sensor genuine (the A3
//! clone copies the ROM pattern and the scratchpad rules); buying from an
//! authorised distributor (DigiKey, Mouser, TME …) is what does.
//!
//! The alarm registers (bytes 2/3) are user-writable, so their values are
//! only a hint in the notes, never a verdict.

use std::fmt;

/// The verdict on one sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    /// Everything checked matches the genuine part (family A1).
    LikelyGenuine,
    /// Passes the tests, but in a way a known clone imitates, or the
    /// scratchpad couldn't be checked.
    Suspect,
    /// Fails a test: a clone (the family, if recognised, in the notes).
    Clone,
    /// Not a DS18B20 at all (another 1-Wire family).
    NotDs18b20,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LikelyGenuine => "likely genuine",
            Self::Suspect => "suspect",
            Self::Clone => "clone",
            Self::NotDs18b20 => "not a DS18B20",
        })
    }
}

/// The result: verdict, the recognised clone family if any, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// The verdict.
    pub verdict: Verdict,
    /// The clone family of the survey (`"D"`, `"B2"` …), if recognised.
    pub family: Option<&'static str>,
    /// The reasons, and what the family is known for.
    pub notes: Vec<String>,
}

/// What the survey found for a family, in short.
fn known_for(family: &str) -> &'static str {
    match family {
        "A2" => "offset −3.5 to −1.8 K, no 85 °C power-up value in parasitic mode",
        "A3" => "made to pass the ROM test; behaves close to the genuine part",
        "B1" => "offset about −0.15 K; its ROM can be changed by software",
        "B2" => "offset about −0.5 K typical",
        "B1/B2/F" => {
            "byte 6 stuck: one of B1 (offset about −0.15 K), B2 (about −0.5 K) or F (no conversion polling, no EEPROM)"
        }
        "C" => "12-bit only, EEPROM good for about 8 writes",
        "D" => "very noisy, errors up to 3 K, doesn't work in parasitic mode",
        "G" => "offset about −0.2 K; can hold the bus low after an interrupted conversion",
        _ => "behaviour not documented",
    }
}

/// The ROM bytes 0–6 from the kernel's device name `28-0123456789ab`.
///
/// The kernel prints the family byte, a dash, then the 48-bit serial (ROM
/// bytes 1–6) as one number, most significant first: so the name's first
/// two hex digits after the dash are ROM byte 6, the last two ROM byte 1.
/// The CRC (byte 7) isn't in the name.
#[must_use]
pub fn rom_bytes(name: &str) -> Option<[u8; 7]> {
    let (fam, serial) = name.split_once('-')?;
    if fam.len() != 2 || serial.len() != 12 {
        return None;
    }
    let mut rom = [0_u8; 7];
    *rom.first_mut()? = u8::from_str_radix(fam, 16).ok()?;
    for (i, slot) in rom.iter_mut().skip(1).enumerate() {
        // ROM byte i+1 is the pair counted from the right.
        let end = serial.len().checked_sub(i.checked_mul(2)?)?;
        let start = end.checked_sub(2)?;
        *slot = u8::from_str_radix(serial.get(start..end)?, 16).ok()?;
    }
    Some(rom)
}

/// Dallas/Maxim 1-Wire CRC-8 (polynomial x⁸ + x⁵ + x⁴ + 1, reflected).
#[must_use]
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0_u8;
    for &byte in data {
        let mut b = byte;
        for _ in 0..8 {
            let mix = (crc ^ b) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8C;
            }
            b >>= 1;
        }
    }
    crc
}

/// The 9 scratchpad bytes from the kernel's `w1_slave` file, if its first
/// line reads correctly and the CRC (byte 8) matches:
///
/// ```text
/// 72 01 4b 46 7f ff 0e 10 57 : crc=57 YES
/// 72 01 4b 46 7f ff 0e 10 57 t=23125
/// ```
#[must_use]
pub fn parse_w1_slave(text: &str) -> Option<[u8; 9]> {
    let first = text.lines().next()?;
    let hex = first.split(':').next()?;
    let mut out = [0_u8; 9];
    let mut n = 0_usize;
    for tok in hex.split_whitespace() {
        let slot = out.get_mut(n)?;
        *slot = u8::from_str_radix(tok, 16).ok()?;
        n = n.checked_add(1)?;
    }
    if n != 9 {
        return None;
    }
    let (data, crc) = out.split_at(8);
    (crc.first().copied() == Some(crc8(data))).then_some(out)
}

/// Checks one sensor: its kernel name and, if it could be read, its
/// scratchpad (module docs).
#[must_use]
pub fn check(name: &str, scratchpad: Option<&[u8; 9]>) -> Check {
    let mut notes = Vec::new();
    let Some(rom) = rom_bytes(name) else {
        return Check {
            verdict: Verdict::NotDs18b20,
            family: None,
            notes: vec![format!("{name} is no 1-Wire ROM ID")],
        };
    };
    let [fam, b1, b2, _b3, b4, b5, b6] = rom;
    if fam != 0x28 {
        return Check {
            verdict: Verdict::NotDs18b20,
            family: None,
            notes: vec![format!("family code {fam:02x}, a DS18B20 has 28")],
        };
    }
    let mut verdict = Verdict::LikelyGenuine;
    let mut family: Option<&'static str> = None;
    let mut clone = |f: Option<&'static str>, why: String, notes: &mut Vec<String>| {
        verdict = Verdict::Clone;
        if family.is_none() {
            family = f;
        }
        notes.push(why);
    };

    // ROM: the two bytes before the CRC are 00 on the genuine part.
    if b5 != 0 || b6 != 0 {
        let f = match (b1, b2) {
            (0xFF, 0x64) => Some("C"),
            (0xFF, _) => Some("B2"),
            (0xAA, _) => Some("B1"),
            _ => None,
        };
        clone(
            f,
            "ROM: the two bytes before the CRC aren't 00 (the name doesn't start 28-0000)".into(),
            &mut notes,
        );
    }
    let a3_pattern = b4 == 0 && b5 == 0 && b6 == 0;

    match scratchpad {
        None => notes.push("scratchpad not read: only the ROM checked".into()),
        Some(sp) => {
            let [t_lsb, t_msb, th, tl, cfg, r5, r6, r7, _crc] = *sp;
            let power_up = t_lsb == 0x50 && t_msb == 0x05 && r6 == 0x0C;
            if r7 == 0x66 {
                clone(
                    Some("D"),
                    "scratchpad byte 7 is 66 (genuine: 10)".into(),
                    &mut notes,
                );
            } else if r7 != 0x10 {
                clone(
                    None,
                    format!("scratchpad byte 7 is {r7:02x} (genuine: 10)"),
                    &mut notes,
                );
            }
            if r5 != 0xFF {
                clone(
                    None,
                    format!("scratchpad byte 5 is {r5:02x} (genuine: ff)"),
                    &mut notes,
                );
            }
            if power_up {
                notes.push("power-up value (85 °C): byte 6 can't be checked yet".into());
            } else if t_lsb.wrapping_add(r6) & 0x0F != 0 {
                let f = (r6 == 0x0C).then_some("B1/B2/F");
                clone(
                    f,
                    format!(
                        "scratchpad byte 6 is {r6:02x}, doesn't follow byte 0 ({t_lsb:02x}) as on the genuine part"
                    ),
                    &mut notes,
                );
            } else if r6 > 0x10 {
                clone(
                    Some("G"),
                    format!("scratchpad byte 6 is {r6:02x} (0x20 minus the nibble: family G)"),
                    &mut notes,
                );
            }
            if cfg & 0x9F != 0x1F {
                notes.push(format!("configuration byte {cfg:02x} is unusual"));
            }
            // User-writable: a hint only.
            match (th, tl) {
                (0x55, 0x00) => {
                    notes.push("alarm bytes 55/00: the default of several clones".into())
                }
                (0x55, 0xAA) => {
                    notes.push("alarm bytes 55/aa: the default of clone families G/H".into())
                }
                _ => {}
            }
        }
    }

    if verdict == Verdict::LikelyGenuine && (a3_pattern || scratchpad.is_none()) {
        verdict = Verdict::Suspect;
        if a3_pattern {
            family = Some("A3");
            notes.push(
                "ROM 28-…-00-00-00: the genuine part can look so, but so does the A3 clone made to pass this test"
                    .into(),
            );
        }
    }
    if let Some(f) = family {
        notes.push(format!("family {f}: {}", known_for(f)));
    }
    Check {
        verdict,
        family,
        notes,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A scratchpad with a valid CRC.
    fn sp(bytes: [u8; 8]) -> [u8; 9] {
        let mut out = [0; 9];
        out[..8].copy_from_slice(&bytes);
        out[8] = crc8(&bytes);
        out
    }

    #[test]
    fn rom_bytes_from_the_kernel_name() {
        // ROM 28-2b-9c-2a-07-00-00 (bytes 1..6), printed most significant first.
        assert_eq!(
            rom_bytes("28-0000072a9c2b").unwrap(),
            [0x28, 0x2b, 0x9c, 0x2a, 0x07, 0x00, 0x00]
        );
        assert!(rom_bytes("28-123").is_none());
        assert!(rom_bytes("w1_bus_master1").is_none());
    }

    #[test]
    fn crc_and_w1_slave() {
        // The datasheet's example ROM: CRC over 02 1C B8 01 00 00 00 is A2.
        assert_eq!(crc8(&[0x02, 0x1C, 0xB8, 0x01, 0x00, 0x00, 0x00]), 0xA2);
        let good = sp([0x72, 0x01, 0x4b, 0x46, 0x7f, 0xff, 0x0e, 0x10]);
        let line: Vec<String> = good.iter().map(|b| format!("{b:02x}")).collect();
        let text = format!(
            "{} : crc={:02x} YES\n{} t=23125\n",
            line.join(" "),
            good[8],
            line.join(" ")
        );
        assert_eq!(parse_w1_slave(&text), Some(good));
        let bad = text.replacen("72", "73", 1);
        assert_eq!(parse_w1_slave(&bad), None, "CRC mismatch");
        assert_eq!(parse_w1_slave("garbage"), None);
    }

    /// A genuine A1: ROM 00-00, byte 5 ff, byte 7 10, byte 0 + byte 6
    /// ends in 0 (23.125 °C: 0x172, byte 0 = 72, byte 6 = 0e).
    #[test]
    fn genuine() {
        let s = sp([0x72, 0x01, 0x4b, 0x46, 0x7f, 0xff, 0x0e, 0x10]);
        let c = check("28-0000072a9c2b", Some(&s));
        assert_eq!(c.verdict, Verdict::LikelyGenuine, "{c:?}");
        assert_eq!(c.family, None);
        // Without the scratchpad: only suspect.
        assert_eq!(check("28-0000072a9c2b", None).verdict, Verdict::Suspect);
        // Bytes 4-6 zero: the pattern the A3 clone imitates.
        let c = check("28-0000002a9c2b", Some(&s));
        assert_eq!((c.verdict, c.family), (Verdict::Suspect, Some("A3")));
    }

    /// Clones by ROM and by scratchpad.
    #[test]
    fn clones() {
        let s = sp([0x72, 0x01, 0x4b, 0x46, 0x7f, 0xff, 0x0e, 0x10]);
        // ROM fails the 00-00 test; byte 1 ff: B2 (7Q-Tek).
        let c = check("28-3c01d6070cff", Some(&s));
        assert_eq!((c.verdict, c.family), (Verdict::Clone, Some("B2")));
        assert!(c.notes.iter().any(|n| n.contains("−0.5 K")));
        // ff 64: family C.
        assert_eq!(check("28-1234567864ff", None).family, Some("C"));
        // Family D by byte 7.
        let d = sp([0x72, 0x01, 0x4b, 0x46, 0x7f, 0x0c, 0x01, 0x66]);
        let c = check("28-0000072a9c2b", Some(&d));
        assert_eq!((c.verdict, c.family), (Verdict::Clone, Some("D")));
        assert!(c.notes.iter().any(|n| n.contains("noisy")));
        // Byte 6 stuck at 0c after a real conversion.
        let stuck = sp([0x72, 0x01, 0x55, 0x00, 0x7f, 0xff, 0x0c, 0x10]);
        let c = check("28-0000072a9c2b", Some(&stuck));
        assert_eq!((c.verdict, c.family), (Verdict::Clone, Some("B1/B2/F")));
        assert!(c.notes.iter().any(|n| n.contains("55/00")));
        // Family G: 0x20 minus the nibble.
        let g = sp([0x72, 0x01, 0x55, 0xaa, 0x7f, 0xff, 0x1e, 0x10]);
        assert_eq!(check("28-0000072a9c2b", Some(&g)).family, Some("G"));
        // Not a DS18B20.
        assert_eq!(check("10-000802b4a1c3", None).verdict, Verdict::NotDs18b20);
    }

    /// The power-up value (85 °C, byte 6 0c) isn't held against a sensor.
    #[test]
    fn power_up_value_is_no_verdict() {
        let p = sp([0x50, 0x05, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10]);
        let c = check("28-0000072a9c2b", Some(&p));
        assert_eq!(c.verdict, Verdict::LikelyGenuine, "{c:?}");
        assert!(c.notes.iter().any(|n| n.contains("power-up")));
    }

    /// Only the full power-up value (0550 with byte 6 at 0c) is exempt:
    /// byte 0 = 50 at another temperature (0150, 21 °C) with byte 6 stuck
    /// at 0c is the B1/B2/F clone again.
    #[test]
    fn power_up_needs_all_three_bytes() {
        let p = sp([0x50, 0x01, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10]);
        let c = check("28-0000072a9c2b", Some(&p));
        assert_eq!(
            (c.verdict, c.family),
            (Verdict::Clone, Some("B1/B2/F")),
            "{c:?}"
        );
    }

    /// Byte 6 at exactly 0x10 with byte 0 ending in nibble 0 is what the
    /// genuine part shows (0x10 − 0), not family G (which needs more).
    #[test]
    fn byte6_of_0x10_is_genuine() {
        let s = sp([0x70, 0x01, 0x4b, 0x46, 0x7f, 0xff, 0x10, 0x10]);
        let c = check("28-0000072a9c2b", Some(&s));
        assert_eq!(c.verdict, Verdict::LikelyGenuine, "{c:?}");
    }

    /// Either ROM byte 5 or byte 6 non-zero fails the ROM test (the name
    /// doesn't start 28-0000), and byte 1 aa names family B1.
    #[test]
    fn rom_test_each_byte_alone() {
        // Name: byte 6 first, then byte 5: 00 ff → byte 5 = ff only.
        assert_eq!(check("28-00ff072a9c2b", None).verdict, Verdict::Clone);
        // ff 00 → byte 6 = ff only.
        assert_eq!(check("28-ff00072a9c2b", None).verdict, Verdict::Clone);
        let c = check("28-01020304a5aa", None);
        assert_eq!((c.verdict, c.family), (Verdict::Clone, Some("B1")));
        assert!(c.notes.iter().any(|n| n.contains("−0.15 K")));
    }

    /// A family code of the wrong length is no ROM ID, even when the rest
    /// is right.
    #[test]
    fn rom_bytes_needs_two_digit_family() {
        assert!(rom_bytes("2-0000072a9c2b").is_none());
        assert!(rom_bytes("028-0000072a9c2b").is_none());
        assert_eq!(check("2-0000072a9c2b", None).verdict, Verdict::NotDs18b20);
    }

    /// The configuration byte is only a note: 7f (12 bit) and 1f (9 bit)
    /// are usual, 00 is not. The alarm bytes 55/aa are noted as the G/H
    /// default.
    #[test]
    fn notes_for_config_and_alarm_bytes() {
        let odd = sp([0x72, 0x01, 0x55, 0xaa, 0x00, 0xff, 0x0e, 0x10]);
        let c = check("28-0000072a9c2b", Some(&odd));
        assert_eq!(c.verdict, Verdict::LikelyGenuine, "{c:?}");
        assert!(c.notes.iter().any(|n| n.contains("configuration byte 00")));
        assert!(c.notes.iter().any(|n| n.contains("55/aa")));
        for cfg in [0x7f, 0x1f] {
            let ok = sp([0x72, 0x01, 0x4b, 0x46, cfg, 0xff, 0x0e, 0x10]);
            let c = check("28-0000072a9c2b", Some(&ok));
            assert!(
                !c.notes.iter().any(|n| n.contains("configuration")),
                "{cfg:02x}"
            );
        }
    }

    /// The verdict reads as shown in the bring-up report, and every family
    /// has its own line of what the survey found.
    #[test]
    fn wording() {
        assert_eq!(Verdict::LikelyGenuine.to_string(), "likely genuine");
        assert_eq!(Verdict::Suspect.to_string(), "suspect");
        assert_eq!(Verdict::Clone.to_string(), "clone");
        assert_eq!(Verdict::NotDs18b20.to_string(), "not a DS18B20");
        let families = ["A2", "A3", "B1", "B2", "B1/B2/F", "C", "D", "G"];
        let mut seen = std::collections::HashSet::new();
        for f in families {
            let k = known_for(f);
            assert_ne!(k, known_for("unknown"), "{f}");
            assert!(seen.insert(k), "{f} shares its text");
        }
    }
}
