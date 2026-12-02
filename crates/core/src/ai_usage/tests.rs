use super::*;

fn account(provider: Provider, label: &str) -> Account {
    Account::new(provider, label, "", "")
}

fn window(
    used: f64,
    starts_at: Option<i64>,
    resets_at: Option<i64>,
    minutes: Option<i64>,
) -> Window {
    let mut window = Window::from_used("w", "W", used, resets_at).lasting(minutes);
    window.starts_at = starts_at;
    window
}

#[test]
fn a_new_account_trims_its_fields_and_drops_a_profile_its_cli_cannot_use() {
    let claude = Account::new(
        Provider::Claude,
        "  ",
        " /opt/cli/claude ",
        " ~/.claude-two ",
    );
    assert_eq!(claude.label, "Claude Code");
    assert_eq!(claude.binary.as_deref(), Some("/opt/cli/claude"));
    assert_eq!(claude.profile.as_deref(), Some("~/.claude-two"));
    assert!(!claude.pinned);
    let agy = Account::new(Provider::Antigravity, "Work", "", "/somewhere");
    assert_eq!((agy.binary, agy.profile), (None, None));
    assert_ne!(claude.id, agy.id);
}

#[test]
fn pinned_accounts_come_first_in_the_order_they_were_added() {
    let mut accounts: Vec<Account> = ["a", "b", "c", "d"]
        .iter()
        .map(|label| account(Provider::Codex, label))
        .collect();
    accounts[1].pinned = true;
    accounts[3].pinned = true;
    let labels: Vec<&str> = ordered(&accounts)
        .iter()
        .map(|account| account.label.as_str())
        .collect();
    assert_eq!(labels, ["b", "d", "a", "c"]);
}

#[test]
fn pace_compares_use_with_time_gone() {
    let day = 86_400;
    // Two days into a seven-day window: about 28.6% of the time has gone.
    let now = 2 * day;
    let reset = Some(7 * day);
    let week = Some(10_080);
    assert_eq!(pace(&window(30.0, None, reset, week), now), Pace::Steady);
    assert_eq!(
        pace(&window(50.0, None, reset, week), now),
        Pace::Ahead {
            runs_out_at: 4 * day
        }
    );
    assert_eq!(
        pace(&window(50.0, Some(0), reset, None), now),
        Pace::Ahead {
            runs_out_at: 4 * day
        }
    );
    assert_eq!(
        pace(&window(100.0, None, reset, week), now),
        Pace::Exhausted
    );
    assert_eq!(pace(&window(50.0, None, None, week), now), Pace::Unknown);
    assert_eq!(pace(&window(50.0, None, reset, None), now), Pace::Unknown);
    assert_eq!(
        pace(&window(50.0, None, reset, week), 8 * day),
        Pace::Unknown
    );
    assert_eq!(pace(&window(50.0, None, reset, week), 0), Pace::Steady);
}

#[test]
fn extreme_times_and_lengths_never_overflow() {
    let huge = window(50.0, None, Some(i64::MAX), Some(i64::MAX));
    assert_eq!(pace(&huge, 0), Pace::Unknown);
    let early = window(50.0, Some(i64::MIN), Some(i64::MAX), None);
    assert_eq!(pace(&early, 0), Pace::Unknown);
    assert_eq!(
        pace(&window(50.0, None, Some(i64::MIN + 1), Some(1)), i64::MIN),
        Pace::Unknown
    );
    assert_eq!(countdown(i64::MAX), "106751991167300d 15h");
    let accounts = vec![account(Provider::Claude, "a")];
    let mut cache = Cache::default();
    cache.record(accounts[0].id, Err(Error::Other("x".into())), i64::MIN);
    assert_eq!(cache.due(&accounts, i64::MAX), [accounts[0].id]);
}

#[test]
fn a_used_up_window_that_has_reset_reads_as_unknown() {
    let spent = window(100.0, None, Some(1_000), Some(300));
    assert_eq!(pace(&spent, 999), Pace::Exhausted);
    assert_eq!(pace(&spent, 1_000), Pace::Unknown);
}

#[test]
fn countdown_reads_in_the_largest_two_units() {
    let cases = [
        (-5, "now"),
        (0, "now"),
        (1, "1m"),
        (59 * 60, "59m"),
        (3_600, "1h 0m"),
        (3 * 3_600 + 5 * 60, "3h 5m"),
        (2 * 86_400 + 4 * 3_600, "2d 4h"),
    ];
    for (seconds, want) in cases {
        assert_eq!(countdown(seconds), want, "{seconds}s");
    }
}

#[test]
fn a_failed_check_keeps_the_last_report_and_due_skips_fresh_checks() {
    let accounts = vec![
        account(Provider::Claude, "a"),
        account(Provider::Codex, "b"),
    ];
    let (a, b) = (accounts[0].id, accounts[1].id);
    let report = Report {
        binary_path: "/bin/claude".into(),
        observed_at: 100,
        plan: Some("max".into()),
        windows: vec![window(10.0, None, Some(1_000), Some(300))],
    };
    let mut cache = Cache::default();
    cache.record(a, Ok(report.clone()), 100);
    cache.record(a, Err(Error::Timeout("slow".into())), 200);
    let entry = &cache.entries[&a];
    assert_eq!(entry.report.as_ref(), Some(&report));
    assert_eq!(entry.error.as_deref(), Some("slow"));
    assert_eq!(entry.checked_at, 200);
    assert_eq!(cache.due(&accounts, 200 + MIN_REFRESH_SECS - 1), [b]);
    assert_eq!(cache.due(&accounts, 200 + MIN_REFRESH_SECS), [a, b]);
    cache.record(a, Ok(report.clone()), 300);
    assert_eq!(cache.entries[&a].error, None);
    cache.retain(&accounts[1..]);
    assert!(cache.entries.is_empty());
}

#[test]
fn the_store_round_trips_and_sets_an_unreadable_account_list_aside() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let store = Store::new(folder.path().join("data"));
    assert_eq!(store.load_accounts().expect("nothing saved yet"), []);
    assert_eq!(store.load_cache(), Cache::default());

    let mut accounts = vec![
        account(Provider::Claude, "Work"),
        account(Provider::Grok, ""),
    ];
    accounts[1].pinned = true;
    store.save_accounts(&accounts).expect("saves");
    assert_eq!(store.load_accounts().expect("loads"), accounts);
    let mut cache = Cache::default();
    cache.record(accounts[0].id, Err(Error::Missing("gone".into())), 7);
    store.save_cache(&cache).expect("saves");
    assert_eq!(store.load_cache(), cache);

    let path = folder.path().join("data/ai-usage-accounts.json");
    std::fs::write(&path, "{ not json").expect("writes");
    let error = store.load_accounts().expect_err("an invalid list fails");
    assert!(matches!(error, StoreError::Invalid { .. }), "{error}");
    assert!(!path.exists());
    let moved = folder.path().join("data/ai-usage-accounts.json.invalid");
    assert_eq!(std::fs::read_to_string(moved).expect("kept"), "{ not json");
    assert_eq!(store.load_accounts().expect("starts over"), []);

    std::fs::write(folder.path().join("data/ai-usage-cache.json"), "[]").expect("writes");
    assert_eq!(store.load_cache(), Cache::default());
}

#[test]
fn search_folders_add_installer_folders_once() {
    let home = Path::new("/home/someone");
    let dirs = search_dirs(Some("/usr/bin:/usr/local/bin".into()), Some(home));
    let want: Vec<PathBuf> = [
        "/usr/bin",
        "/usr/local/bin",
        "/home/someone/.local/bin",
        "/home/someone/.bun/bin",
        "/home/someone/.npm-global/bin",
        "/opt/homebrew/bin",
    ]
    .map(PathBuf::from)
    .into();
    assert_eq!(dirs, want);
    assert_eq!(
        expand_home("~/.claude-two", Some(home)),
        PathBuf::from("/home/someone/.claude-two")
    );
}

#[cfg(unix)]
mod cli {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("writes");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[test]
    fn fetch_reads_each_cli_and_reports_its_failures() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let dirs = [dir.path(), Path::new("/bin"), Path::new("/usr/bin")].map(Path::to_owned);
        script(
            dir.path(),
            "agy",
            "printf 'Gemini Models\\tWeekly Limit Remaining\\t92%%\\t2026-12-06T15:25:30Z\\n'",
        );
        script(
            dir.path(),
            "claude",
            r#"read a; read b; printf '{"type":"control_response","response":{"subtype":"success","request_id":"2","response":{"rate_limits_available":true,"subscription_type":"%s","rate_limits":{"five_hour":{"utilization":40,"resets_at":"2026-12-01T05:00:00Z"}}}}}\n' "$CLAUDE_CONFIG_DIR"; exec sleep 5"#,
        );
        script(
            dir.path(),
            "codex",
            "read a; read b; read c; echo 'not json'; echo '{\"id\":2,\"result\":{}}'",
        );
        let now = 1_000;

        let agy = fetch(
            &account(Provider::Antigravity, "A"),
            &dirs,
            None,
            TIMEOUT,
            now,
        )
        .expect("agy answers");
        assert_eq!(agy.windows[0].remaining_percent, 92.0);
        assert_eq!(agy.observed_at, now);

        let mut claude = Account::new(Provider::Claude, "C", "", "/profiles/two");
        let report = fetch(&claude, &dirs, None, TIMEOUT, now).expect("claude answers");
        assert_eq!(report.plan.as_deref(), Some("/profiles/two"));
        assert_eq!(report.windows[0].period_type, "five_hour");
        assert_eq!(report.windows[0].minutes, Some(300));

        claude.binary = Some("claude-missing".into());
        let missing = fetch(&claude, &dirs, None, TIMEOUT, now);
        assert!(matches!(missing, Err(Error::Missing(_))), "{missing:?}");

        let codex = fetch(&account(Provider::Codex, "X"), &dirs, None, TIMEOUT, now);
        assert!(matches!(codex, Err(Error::Target(_))), "{codex:?}");

        script(dir.path(), "grok", "read a; read b; exec sleep 30");
        let grok = fetch(
            &account(Provider::Grok, "G"),
            &dirs,
            None,
            Duration::from_millis(300),
            now,
        );
        assert!(matches!(grok, Err(Error::Timeout(_))), "{grok:?}");
    }

    #[test]
    fn resolve_needs_an_executable_file() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "").expect("writes");
        let dirs = [dir.path().to_owned()];
        assert!(matches!(resolve("plain", &dirs), Err(Error::Missing(_))));
        assert!(matches!(resolve(" ", &dirs), Err(Error::Missing(_))));
        assert!(matches!(
            resolve(&plain.display().to_string(), &dirs),
            Err(Error::Missing(_))
        ));
        script(dir.path(), "run", "true");
        assert_eq!(
            resolve("run", &dirs).expect("found"),
            dir.path().join("run")
        );
    }
}
