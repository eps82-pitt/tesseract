mod common;
use base::js::{iso, now_ms, parse_date};
use common::*;
use config::limits::{Limits, Options, Sample, forecast, read_usage};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

const MINUTE: i64 = 60000;

fn start() -> i64 {
    parse_date("2026-12-21T12:00:00Z").unwrap()
}
fn options(home: &Path, clock: &Rc<Cell<i64>>) -> Options {
    let mut options = Options::new(home.into(), home.into(), env(home));
    let clock = clock.clone();
    options.now = Box::new(move || clock.get());
    options
}
fn ids(limits: &Value) -> Vec<Value> {
    limits["windows"].as_array().unwrap().iter().map(|w| w["id"].clone()).collect()
}

#[test]
fn newest_codex_session_tail_gives_both_windows_forecast_and_expiry() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let now = start();
        let clock = Rc::new(Cell::new(now));
        let folder = home.join(".codex/sessions/2026/12/21");
        std::fs::create_dir_all(&folder).unwrap();
        let event = |ago: i64, used: i64, id: &str| json!({ "timestamp": iso(now - ago * MINUTE), "type": "event_msg",
            "payload": { "type": "token_count", "rate_limits": { "limit_id": id,
                "primary": { "used_percent": used, "window_minutes": 300, "resets_at": (now + 30 * MINUTE) / 1000 },
                "secondary": { "used_percent": 41, "window_minutes": 10080, "resets_at": (now + 300 * MINUTE) / 1000 } } } }).to_string();
        std::fs::write(folder.join("old.jsonl"), event(0, 100, "codex")).unwrap();
        std::fs::File::options().write(true).open(folder.join("old.jsonl")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        let latest = [event(0, 99, "codex"), "x".repeat(540000), "noise".into(), event(12, 60, "codex"), event(7, 70, "codex"),
            event(2, 80, "codex"), event(1, 100, "other"), "{\"payload\":".into()].join("\n");
        std::fs::write(folder.join("latest.jsonl"), &latest).unwrap();
        let limits = Limits::new(options(home, &clock));
        limits.start().await;
        let codex = || limits.state()["codex"].clone();
        assert_eq!(codex()["readAt"], iso(now - 2 * MINUTE));
        assert_eq!(codex()["windows"], json!([
            { "id": "primary", "name": "5-hour limit", "usedPercent": 80, "resetsAt": iso(now + 30 * MINUTE),
              "forecast": { "runsOutAt": iso(now + 8 * MINUTE) } },
            { "id": "secondary", "name": "Weekly limit", "usedPercent": 41, "resetsAt": iso(now + 300 * MINUTE), "forecast": null }]));
        std::fs::write(folder.join("latest.jsonl"), latest + "\n" + &event(0, 84, "codex")).unwrap();
        clock.set(now + MINUTE);
        limits.poll().await;
        assert_eq!(codex()["windows"][0]["usedPercent"], 84);
        clock.set(now + 30 * MINUTE);
        limits.poll().await;
        assert_eq!(ids(&codex()), ["secondary"]);
        limits.close();
    });
}

#[test]
fn copilot_polls_every_15_minutes_with_a_window_and_failures_hide_old_data() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let clock = Rc::new(Cell::new(start()));
        let quota = json!({ "quota_reset_date": "2027-01-01", "quota": { "percent_remaining": 25, "entitlement": 300, "remaining": 75 } });
        let gh = tool(home, "gh", json!({ "text": quota.to_string() }));
        let visible = Rc::new(Cell::new(true));
        let refreshed = Rc::new(Cell::new(0));
        let mut o = options(home, &clock);
        o.github = Some(gh);
        let (window, count) = (visible.clone(), refreshed.clone());
        o.window_open = Box::new(move || window.get());
        o.enabled = Box::new(|agent| agent == "copilot");
        o.refresh = Box::new(move || count.set(count.get() + 1));
        let limits = Limits::new(o);
        limits.poll().await;
        // One from the poll and one from the answer.
        until(|| refreshed.get() == 2).await;
        assert_eq!(limits.state()["copilot"]["windows"], json!([{ "id": "monthly", "name": "Monthly credits",
            "usedPercent": 75, "resetsAt": "2027-01-01T00:00:00.000Z", "forecast": null }]));
        clock.set(start() + 14 * MINUTE);
        limits.poll().await;
        visible.set(false);
        clock.set(start() + 15 * MINUTE);
        limits.poll().await;
        assert_eq!(asked(home, "gh"), 1);
        visible.set(true);
        answer(home, "gh", json!({ "code": 1 }));
        let before = refreshed.get();
        limits.poll().await;
        until(|| refreshed.get() == before + 2).await;
        assert_eq!(asked(home, "gh"), 2);
        assert_eq!(limits.state()["copilot"]["windows"], json!([]));
        assert_eq!(limits.state()["copilot"]["note"], "Could not read Copilot credits with GitHub CLI.");
        // Readings older than eight days go, also monthly ones.
        clock.set(start() + 8 * 24 * 60 * MINUTE + 1);
        assert_eq!(Limits::new(options(home, &clock)).state()["copilot"]["windows"], json!([]));
        assert_eq!(std::fs::read_to_string(home.join("limits.json")).unwrap(), "{}");
    });
}

#[test]
fn claude_ignores_bad_data_caps_samples_persists_and_forgets_expired_windows() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let now = start();
    let clock = Rc::new(Cell::new(now));
    let limits = Limits::new(options(home, &clock));
    let reset = (now + 120 * MINUTE) / 1000;
    limits.claude(&json!({ "five_hour": { "utilization": "0", "resetsAt": reset }, "seven_day": { "utilization": 1.5, "resetsAt": reset } }), None);
    assert_eq!(limits.state()["claude"], json!({ "windows": [], "readAt": null, "note": "", "profile": "default" }));
    for i in 0..100 {
        limits.claude(&json!({ "five_hour": { "utilization": i as f64 / 100.0, "resetsAt": reset },
            "seven_day": { "utilization": 0, "resetsAt": reset + 5 } }), None);
        clock.set(clock.get() + MINUTE);
    }
    let saved = || base::store::read_json(&home.join("limits.json")).unwrap();
    assert_eq!(saved()["claude/default.five_hour"].as_array().unwrap().len(), 64);
    assert_eq!(saved()["claude/default.seven_day"].as_array().unwrap().len(), 64);
    let claude = limits.state()["claude"].clone();
    assert_eq!((&claude["windows"][0]["usedPercent"], &claude["windows"][1]["usedPercent"]), (&json!(99), &json!(0)));
    assert_eq!(Limits::new(options(home, &clock)).state()["claude"], claude);
    clock.set(clock.get() + 20 * MINUTE);
    assert_eq!(limits.state()["claude"]["windows"][0]["name"], "Weekly limit");
    limits.claude(&json!({ "five_hour": { "utilization": 0.1, "resetsAt": reset + 18000 } }), None);
    assert!(limits.state()["claude"]["windows"][0]["forecast"].is_null());
    assert_eq!(saved()["claude/default.five_hour"].as_array().unwrap().len(), 1);
}

#[test]
fn old_samples_move_to_default_codex_reads_the_chosen_profile_and_gemini_polls() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let (at, resets) = (now_ms(), now_ms() + 3600000);
        let clock = Rc::new(Cell::new(at));
        std::fs::write(home.join("limits.json"), json!({ "codex.primary": [{ "usedPercent": 10, "at": at, "resetsAt": resets, "minutes": 300 }] }).to_string()).unwrap();
        let dir = home.join("second");
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        std::fs::write(dir.join("sessions/test.jsonl"), json!({ "type": "event_msg", "timestamp": iso(at), "payload": { "type": "token_count",
            "rate_limits": { "primary": { "used_percent": 90, "resets_at": resets as f64 / 1000.0, "window_minutes": 300 } } } }).to_string()).unwrap();
        let selected = Rc::new(RefCell::new("default".to_string()));
        let polls = Rc::new(Cell::new(0));
        let mut o = options(home, &clock);
        let (chosen, count) = (selected.clone(), polls.clone());
        o.window_open = Box::new(|| true);
        o.enabled = Box::new(|agent| agent != "copilot");
        o.profile = Box::new(move |agent| if agent == "codex" { chosen.borrow().clone() } else { "default".into() });
        let codex_home = text(&dir);
        o.profile_env = Box::new(move |_, _| [("CODEX_HOME", codex_home.clone())].into_iter().collect());
        o.ask_gemini = Some(Box::new(move || {
            count.set(count.get() + 1);
            let output = json!({ "command": { "data": { "groups": [{ "buckets": [
                { "window": "5h", "remaining_fraction": 0.37, "reset_time": iso(resets) }] }] } } });
            Box::pin(async move { Some(output.to_string()) })
        }));
        let limits = Limits::new(o);
        assert_eq!(limits.state()["codex"]["windows"][0]["usedPercent"], 10);
        *selected.borrow_mut() = "second".into();
        limits.poll().await;
        assert_eq!(limits.state()["codex"]["windows"][0]["usedPercent"], 90);
        until(|| limits.state()["gemini"]["windows"][0]["usedPercent"] == 63).await;
        clock.set(at + 5 * MINUTE);
        limits.poll().await;
        assert_eq!(polls.get(), 2);
        let saved = base::store::read_json(&home.join("limits.json")).unwrap();
        let mut keys: Vec<&String> = saved.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["codex/default.primary", "codex/second.primary", "gemini/default.five_hour"]);
        limits.switched("gemini");
        assert_eq!(limits.state()["gemini"]["windows"], json!([]));
    });
}

#[test]
fn gemini_poll_in_flight_is_dropped_after_switch() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let (at, resets) = (now_ms(), now_ms() + 3600000);
        let clock = Rc::new(Cell::new(at));
        let (send, recv) = tokio::sync::oneshot::channel::<String>();
        let pending = Rc::new(RefCell::new(Some(recv)));
        let mut o = options(home, &clock);
        o.window_open = Box::new(|| true);
        o.enabled = Box::new(|agent| agent == "gemini");
        o.ask_gemini = Some(Box::new(move || {
            let rx = pending.borrow_mut().take();
            Box::pin(async move { rx?.await.ok() })
        }));
        let limits = Limits::new(o);
        limits.poll().await;
        limits.switched("gemini");
        let output = json!({ "command": { "data": { "groups": [{ "buckets": [
            { "window": "5h", "remaining_fraction": 0.25, "reset_time": iso(resets) }] }] } } });
        send.send(output.to_string()).unwrap();
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(limits.state()["gemini"]["windows"], json!([]));
    });
}

#[test]
fn grok_reports_its_plan_until_the_account_changes() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let at = now_ms();
        let clock = Rc::new(Cell::new(at));
        let days = Rc::new(Cell::new(7));
        let mut o = options(home, &clock);
        o.window_open = Box::new(|| true);
        o.enabled = Box::new(|agent| agent == "grok");
        let length = days.clone();
        o.ask_grok = Some(Box::new(move || {
            let end = at + 3600000;
            let output = json!({ "creditUsagePercent": 88.0, "currentPeriod": { "start": iso(end - length.get() * 1440 * MINUTE), "end": iso(end) } });
            Box::pin(async move { Some(output.to_string()) })
        }));
        let limits = Limits::new(o);
        assert_eq!(limits.state()["grok"]["note"], "");
        limits.poll().await;
        until(|| limits.state()["grok"]["windows"][0]["usedPercent"] == 88).await;
        assert_eq!(limits.state()["grok"]["windows"][0]["name"], "Weekly limit");
        days.set(30);
        limits.switched("grok");
        assert_eq!(limits.state()["grok"]["windows"], json!([]));
        limits.poll().await;
        until(|| limits.state()["grok"]["windows"][0]["name"] == "Monthly credits").await;
    });
}

#[test]
fn claude_usage_text_gives_both_limits_with_local_reset_times() {
    use chrono::{Local, TimeZone};
    let at = |y, m, d, h, min| Local.with_ymd_and_hms(y, m, d, h, min, 0).unwrap().timestamp();
    let now = at(2026, 12, 30, 17, 6) * 1000;
    let zone = "Some/Zone";
    let output = format!("Using your subscription\n\nCurrent session: 32% used · 4h 56m of 5h · resets Dec 30, 5:10pm ({zone})\n\
        Current week (all models): 18% used · day 3 of 7 · resets Jan 2, 3pm ({zone})\nCurrent week (Opus): 90% used · resets Jan 2, 3pm ({zone})");
    assert_eq!(read_usage(&output, now, zone), json!({
        "five_hour": { "utilization": 0.32, "resetsAt": at(2026, 12, 30, 17, 10) },
        "seven_day": { "utilization": 0.18, "resetsAt": at(2027, 1, 2, 15, 0) } }));
    assert_eq!(read_usage(&format!("Current session: 5% used · resets 1am ({zone})"), now, zone)["five_hour"]["resetsAt"], at(2026, 12, 31, 1, 0));
    assert_eq!(read_usage(&output, now, "Mars/Base"), json!({}));
    assert_eq!(read_usage("Not signed in", now, zone), json!({}));
    assert!(config::limits::local_zone().contains('/') || config::limits::local_zone() == "UTC");
}

#[test]
fn forecasts() {
    let now = start() as f64;
    let sample = |ago: i64, used: f64, reset: i64| Sample { at: now - (ago * MINUTE) as f64, used_percent: used,
        resets_at: now + (reset * MINUTE) as f64, minutes: None };
    let s = |ago, used| sample(ago, used, 120);
    assert_eq!(forecast(&[s(10, 40.0), s(5, 44.0), s(0, 50.0)], now), json!({ "runsOutAt": "2026-12-21T12:50:00.000Z" }));
    for end in [40.0, 39.0] {
        assert!(forecast(&[s(20, 40.0), s(10, 40.0), s(0, end)], now).is_null());
    }
    let pair = [s(10, 40.0), s(0, 60.0)];
    let few: [&[Sample]; 5] = [&[], &pair, &[s(61, 30.0), pair[0], pair[1]], &[pair[0], pair[1], s(0, 60.0)],
        &[s(9, 40.0), s(5, 50.0), s(0, 60.0)]];
    for samples in few {
        assert!(forecast(samples, now).is_null());
    }
    assert!(forecast(&[sample(20, 10.0, -15), s(10, 20.0), s(0, 30.0)], now).is_null());
    for reset in [49, 50] {
        let samples = [sample(10, 40.0, reset), sample(5, 45.0, reset), sample(0, 50.0, reset)];
        assert_eq!(forecast(&samples, now), json!({ "lasts": true }));
    }
}
