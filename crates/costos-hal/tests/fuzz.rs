//! Fuzzing the 1-Wire readers (`costos-fuzz`): what the kernel's
//! `w1_therm` driver writes is outside input as far as CoSTOS is
//! concerned. A loose wire, a clone chip or a bus glitch gives half lines,
//! wrong CRCs, odd hex; the reader must answer "no reading", never panic
//! (a panic would stop the control loop, ARCHITECTURE 6.1).

#![allow(clippy::unwrap_used)]

use costos_hal::ds18b20;

/// The `w1_slave` file and the genuine-or-clone check on what it gave.
#[test]
fn fuzz_w1_slave() {
    let seeds: [&[u8]; 3] = [
        b"72 01 4b 46 7f ff 0e 10 57 : crc=57 YES\n72 01 4b 46 7f ff 0e 10 57 t=23125\n",
        b"50 05 4b 46 7f ff 0c 10 1c : crc=1c YES\n50 05 4b 46 7f ff 0c 10 1c t=85000\n",
        b"ff ff ff ff ff ff ff ff ff : crc=c9 NO\nff ff ff ff ff ff ff ff ff t=-62\n",
    ];
    costos_fuzz::run("w1_slave", &seeds, 20_000, |b| {
        let text = String::from_utf8_lossy(b);
        let pad = ds18b20::parse_w1_slave(&text);
        // The check runs with and without a scratchpad, as the scan does.
        let _ = ds18b20::check("28-0123456789ab", pad.as_ref());
        pad.is_some()
    });
}

/// A sensor's kernel name (`28-…`): from a directory listing, so any
/// string; the ROM parse and the check must cope.
#[test]
fn fuzz_rom_name() {
    let seeds: [&[u8]; 3] = [b"28-0123456789ab", b"28-3c01d6070a5d", b"10-000802b5c3d1"];
    costos_fuzz::run("rom_name", &seeds, 20_000, |b| {
        let name = String::from_utf8_lossy(b);
        let _ = ds18b20::check(&name, None);
        ds18b20::rom_bytes(&name).is_some()
    });
}
