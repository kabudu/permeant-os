use std::process::Command;

fn run(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn discovery_matches_build_and_keeps_old_entry_points() {
    let help = run(&["--help"]);
    let drills = run(&["drills"]);
    let doctor = run(&["doctor"]);
    if cfg!(all(feature = "ember", unix)) {
        assert!(help.contains("Agent Seeds - recover fixed-length, greedy text jobs"));
        assert!(doctor.lines().any(|l| l == "Agent Seeds service: included"));
        assert!(doctor.contains("two of three voters"));
    } else {
        assert!(doctor.contains("Agent Seeds service: requires"));
    }
    let info: serde_json::Value = serde_json::from_str(&run(&["doctor", "--json"])).unwrap();
    assert_eq!(info["offline"], true);
    assert_eq!(info["ember"], cfg!(feature = "ember"));
    assert_eq!(info["seed_service"], cfg!(all(feature = "ember", unix)));
    assert_eq!(help.contains("seed-publish"), info["seed_service"] == true);
    assert_eq!(drills.contains("ember-drill"), info["ember"] == true);
    assert!(!help.contains("seed-integrity-drill"));
    assert!(drills.contains("seed-integrity-drill"));
    assert_eq!(run(&["demo", "--help"]), run(&["starter-demo", "--help"]));
    assert!(run(&["--version"]).contains(env!("CARGO_PKG_VERSION")));
}
