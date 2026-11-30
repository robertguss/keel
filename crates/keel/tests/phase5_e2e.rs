use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn phase5_completions_describe_and_install_scripts_work() {
    let dir = tempdir().unwrap();

    for (shell, expected_snippet) in [
        ("bash", "complete -o default -F _keel_completions keel"),
        ("zsh", "#compdef keel"),
        ("fish", "complete -c keel"),
        ("powershell", "Register-ArgumentCompleter"),
    ] {
        let out = cargo_bin_cmd!("keel")
            .args(["completions", shell])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let script = String::from_utf8(out).unwrap();
        assert!(
            script.contains(expected_snippet),
            "expected `{expected_snippet}` in {shell} completions"
        );
        for hub in [
            "init", "inspect", "diff", "check", "twin", "fuzz", "report", "pr-gate", "query",
            "train", "explore",
        ] {
            assert!(
                script.contains(hub),
                "expected hub command `{hub}` in {shell} completions"
            );
        }
        if shell == "bash" {
            let bash_file = dir.path().join("keel.bash");
            std::fs::write(&bash_file, &script).unwrap();
            assert!(
                Command::new("bash")
                    .args(["-n", bash_file.to_str().unwrap()])
                    .status()
                    .unwrap()
                    .success(),
                "generated bash completion script must pass `bash -n`"
            );
        }
    }

    cargo_bin_cmd!("keel")
        .args(["completions", "invalid-shell", "--format", "agent"])
        .assert()
        .code(2);

    let desc_out = cargo_bin_cmd!("keel")
        .args(["describe", "completions", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let desc_json: Value = serde_json::from_slice(&desc_out).unwrap();
    assert_eq!(desc_json["name"], "completions");
}
