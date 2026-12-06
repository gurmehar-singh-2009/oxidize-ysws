// This module isn't wired into any route yet; it holds an early copy of the
// "run Rust" playground helper that now lives in `home.rs`. Kept for reference,
// but nothing constructs these types, so silence the dead-code lint rather than
// fail `clippy -D warnings`.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct Req<'a> {
    channel: &'a str,
    mode: &'a str,
    edition: &'a str,
    #[serde(rename = "crateType")]
    crate_type: &'a str,
    tests: bool,
    code: &'a str,
    backtrace: bool,
}

#[derive(Deserialize)]
struct Res {
    success: bool,
    stdout: String,
    stderr: String,
}

async fn run_rust(code: &str) -> Result<String, String> {
    let body = Req {
        channel: "nightly", // nightly _shoundn't_ break stable code USUALLY, if someone complains i'll fix.
        mode: "debug",
        edition: "2021",
        crate_type: "bin",
        tests: false,
        code,
        backtrace: false,
    };

    let res: Res = gloo_net::http::Request::post("https://play.rust-lang.org/execute")
        .json(&body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| format!("couldn't reach the rust playground: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    if res.success {
        Ok(res.stdout)
    } else {
        Err(res.stderr)
    }
}
