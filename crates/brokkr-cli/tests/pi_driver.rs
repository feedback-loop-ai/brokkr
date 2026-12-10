use std::io::Write;
use std::process::Stdio;

use serde_json::{json, Value};

use crate::driver_dispatch::start_message;
use crate::qoder_driver::{root, write_mode};

#[test]
fn pi_driver_uses_the_binary_override_and_refuses_exit_zero_provider_errors() {
    let (_temp, root) = root();
    let fake = root.join("fake-pi");
    write_mode(
        &fake,
        br#"#!/bin/sh
set -eu
cat > prompt
[ -r "${21}" ]
printf '{"result":"complete","total_cost_usd":0}' > result-pi.json
cat recording.ndjson
exit "$(cat recording.exit)"
"#,
        0o755,
    );
    let ready = include_str!("../../../docs/evidence/adapters/pi-cli-1-9/tool-less-turn.ndjson");
    let refused = include_str!("../../../docs/evidence/adapters/pi-cli-1-9/bad-key.ndjson");
    let ready_exit = include_str!("../../../docs/evidence/adapters/pi-cli-1-9/tool-less-turn.exit");
    let refused_exit = include_str!("../../../docs/evidence/adapters/pi-cli-1-9/bad-key.exit");
    for (recording, exit, expected) in [
        (ready, ready_exit, "succeeded"),
        (refused, refused_exit, "failed"),
    ] {
        std::fs::write(root.join("recording.ndjson"), recording).unwrap();
        std::fs::write(root.join("recording.exit"), exit).unwrap();
        let mut driver =
            crate::built::brokkr(["driver", "pi", "--", "--model", "deepseek/deepseek-flash"])
                .env("BROKKR_PI_BIN", &fake)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
        driver
            .stdin
            .take()
            .unwrap()
            .write_all(&start_message(&root, "pi"))
            .unwrap();
        let out = driver.wait_with_output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = std::str::from_utf8(&out.stdout).unwrap();
        let messages: Vec<Value> = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let result = messages
            .iter()
            .find(|msg| msg["type"] == "result")
            .unwrap_or_else(|| panic!("{stdout}"));
        assert_eq!(result["status"], expected, "{result}");
        assert!(std::fs::read_to_string(root.join("prompt"))
            .unwrap()
            .contains("# role"));
        if expected == "failed" {
            assert!(result["error"]
                .as_str()
                .unwrap()
                .contains("Authentication Fails"));
            assert_eq!(result["result"], Value::Null);
        } else {
            assert_eq!(result["result"]["model"], "deepseek/deepseek-flash");
            assert_eq!(result["result"]["input_tokens"], 431);
            assert_eq!(result["result"].get("total_cost_usd"), None);
            assert_eq!(
                result["result"]["transcript"],
                json!({"kind":"none","locator":"","home":""})
            );
        }
    }
}
