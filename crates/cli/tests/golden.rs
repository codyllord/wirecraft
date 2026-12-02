//! The example projects, end to end, against recorded results. A change here means the
//! engine, mesher or deck writer now answers differently. Needs scripts/build-necpp.sh.

use model::Antenna;
use std::path::PathBuf;
use std::process::Command;

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

struct Golden {
    file: &'static str,
    freq_mhz: f64,
    r_ohm: f64,
    x_ohm: f64,
    far_field: f64,
    gain_dbi: f64,
    impedance_converges: bool,
}

fn assert_matches(g: Golden) {
    let text = std::fs::read_to_string(example(g.file)).unwrap();
    let antenna = Antenna::from_toml(&text).unwrap();
    let c = nec::converge(&nec::default_engine(), &antenna, g.freq_mhz).unwrap();
    let r = &c.fine;
    let close = |got: f64, want: f64, tolerance: f64| {
        assert!(
            (got - want).abs() <= tolerance,
            "{}: got {got}, recorded {want}",
            g.file
        );
    };
    let z_tolerance = 0.01 * g.r_ohm.hypot(g.x_ohm);
    close(r.feed.r_ohm, g.r_ohm, z_tolerance);
    close(r.feed.x_ohm, g.x_ohm, z_tolerance);
    close(r.far_field_fraction().unwrap(), g.far_field, 0.005);
    close(r.peak().unwrap().gain_dbi, g.gain_dbi, 0.05);
    assert_eq!(c.impedance_ok(), g.impedance_converges, "{}", g.file);
    assert!(c.pattern_ok(), "{}", g.file);
}

#[test]
fn dipole_20m() {
    assert_matches(Golden {
        file: "dipole-20m.toml",
        freq_mhz: 14.1,
        r_ohm: 71.8,
        x_ohm: -12.5,
        far_field: 0.741,
        gain_dbi: 7.03,
        impedance_converges: true,
    });
}

#[test]
fn efhw_40m_pattern_converges_but_impedance_does_not() {
    assert_matches(Golden {
        file: "efhw-40m.toml",
        freq_mhz: 7.074,
        r_ohm: 3617.1,
        x_ohm: 953.6,
        far_field: 0.278,
        gain_dbi: 2.48,
        impedance_converges: false,
    });
}

fn exit_code(args: &[&str]) -> Option<i32> {
    Command::new(env!("CARGO_BIN_EXE_wirecraft"))
        .args(args)
        .output()
        .unwrap()
        .status
        .code()
}

#[test]
fn exit_codes() {
    let dipole = example("dipole-20m.toml");
    let dipole = dipole.to_str().unwrap();
    assert_eq!(exit_code(&["deck", dipole, "--freq", "14.2"]), Some(0));
    assert_eq!(exit_code(&["deck", dipole]), Some(2));
    assert_eq!(
        exit_code(&["deck", "no-such.toml", "--freq", "14"]),
        Some(1)
    );
    assert_eq!(exit_code(&["deck", dipole, "--freq=-1"]), Some(1));
    let backwards = [
        "sweep", dipole, "--start", "15", "--stop", "14", "--step", "0.1",
    ];
    assert_eq!(exit_code(&backwards), Some(2));
    let no_power = ["run", dipole, "--freq", "14", "--power", "0"];
    assert_eq!(exit_code(&no_power), Some(2));
    // a deck we write can be read back
    let deck = Command::new(env!("CARGO_BIN_EXE_wirecraft"))
        .args(["deck", dipole, "--freq", "14.2"])
        .output()
        .unwrap()
        .stdout;
    let copy = std::env::temp_dir().join(format!("antenna-cli-{}.nec", std::process::id()));
    std::fs::write(&copy, deck).unwrap();
    let path = copy.to_str().unwrap();
    assert_eq!(exit_code(&["run", path, "--freq", "14.2"]), Some(0));
    std::fs::remove_file(&copy).unwrap();
    let engine = "--engine=/no/such/engine";
    assert_eq!(exit_code(&["run", dipole, "--freq", "14", engine]), Some(1));
}
