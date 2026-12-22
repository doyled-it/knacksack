use registry_worker::{
    cron_status::{CronFailure, CronJob},
    pages::{IndexStatus, PAGE_HEADERS, StatusData, render},
    router::Page,
};

#[test]
fn pages_have_security_headers_and_escape_dynamic_html() {
    let now = "2026-12-22T00:00:00Z".parse().unwrap();
    let data = StatusData {
        key_ids: Some(vec!["<script>\"'&".into()]),
        frozen: Some(true),
        last_consistency: Some("a<b".into()),
        ..Default::default()
    };
    for page in [Page::Home, Page::Status, Page::Security, Page::Robots] {
        let response = render(page, "example.org", now, &data);
        assert_eq!(response.status, 200);
        assert_eq!(response.headers, PAGE_HEADERS);
        assert!(response.headers.contains(&("content-security-policy", "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")));
        assert!(
            response
                .headers
                .contains(&("x-content-type-options", "nosniff"))
        );
        assert!(
            response
                .headers
                .contains(&("referrer-policy", "no-referrer"))
        );
        assert!(
            response
                .headers
                .contains(&("cache-control", "public, max-age=60"))
        );
        if matches!(page, Page::Home | Page::Status) {
            assert_eq!(response.content_type, "text/html; charset=utf-8");
            assert!(response.body.contains("<html lang=\"en\">"));
            assert!(response.body.contains("prefers-color-scheme"));
        }
    }
    let home = render(Page::Home, "<script>\"'&.org", now, &data).body;
    assert!(home.contains("abuse@&lt;script&gt;&quot;&#39;&amp;.org"));
    assert!(!home.contains("<script>"));
    let status = render(Page::Status, "example.org", now, &data).body;
    for text in ["&lt;script&gt;&quot;&#39;&amp;", "a&lt;b", "yes", "unknown"] {
        assert!(status.contains(text));
    }
    assert!(!status.contains("<script>"));
    let security = render(Page::Security, "example.org", now, &data).body;
    assert!(security.contains("Expires: 2027-06-20T00:00:00Z\n"));
    assert!(security.contains("Contact: mailto:security@example.org\n"));
}

#[test]
fn status_displays_paused_configuration_and_overdue_maintenance() {
    use registry_worker::pages::render_at_origin;
    let now = "2026-12-22T06:00:01Z".parse().unwrap();
    let data = StatusData {
        kill_switch: Some(true),
        invalid_kill_switch: true,
        index_status: IndexStatus::Unavailable,
        last_resign_ok_at: Some("2026-12-21T04:00:00Z".parse().unwrap()),
        last_backup_ok_at: Some("2026-12-22T04:00:00Z".parse().unwrap()),
        last_hourly_ok_at: Some("2026-12-22T05:17:00Z".parse().unwrap()),
        last_cron_failure: Some(CronFailure {
            job: CronJob::Daily,
            kind: "index_busy".into(),
            at: now,
        }),
        ..Default::default()
    };
    let status = render_at_origin(
        Page::Status,
        "example.org",
        "https://status.example.org",
        now,
        &data,
    )
    .body;
    for text in [
        "on (invalid value)",
        "overdue",
        "index_busy",
        "unavailable",
        "2026-12-22T04:00:00Z",
        "2026-12-22T05:17:00Z",
    ] {
        assert!(status.contains(text), "{text}");
    }
    let text = render_at_origin(
        Page::Security,
        "example.org",
        "https://status.example.org",
        now,
        &data,
    )
    .body;
    assert!(text.contains("Policy: https://status.example.org/status\n"));
    assert!(text.contains("Canonical: https://status.example.org/.well-known/security.txt\n"));
}

fn time(value: &str) -> knacksack_index::registry::Timestamp {
    value.parse().unwrap()
}

fn healthy() -> StatusData {
    StatusData {
        index_status: IndexStatus::Available,
        generated_at: Some(time("2026-12-22T05:00:00Z")),
        expires_at: Some(time("2026-12-24T05:00:00Z")),
        last_resign_ok_at: Some(time("2026-12-22T04:00:00Z")),
        last_daily_ok_at: Some(time("2026-12-22T04:00:00Z")),
        last_hourly_ok_at: Some(time("2026-12-22T05:17:00Z")),
        kill_switch: Some(false),
        jwks_age_secs: Some(30),
        frozen: Some(false),
        corrupt_records: Some(0),
        ..Default::default()
    }
}

fn headline(data: &StatusData) -> String {
    let page = render(
        Page::Status,
        "example.org",
        time("2026-12-22T06:00:00Z"),
        data,
    );
    page.body
        .split_once("<strong>")
        .unwrap()
        .1
        .split_once("</strong>")
        .unwrap()
        .0
        .into()
}

#[test]
fn status_reports_the_first_current_problem() {
    type Case = (&'static str, fn(&mut StatusData));
    let cases: [Case; 11] = [
        ("resign overdue", |data| {
            data.generated_at = Some(time("2026-12-22T03:59:59Z"));
            data.last_resign_ok_at = None;
        }),
        ("resign overdue", |data| {
            data.last_resign_ok_at = Some(time("2026-12-21T03:00:00Z"))
        }),
        ("resign overdue", |data| {
            data.last_resign_ok_at = Some(time("2026-12-10T06:00:00Z"))
        }),
        ("hourly maintenance overdue", |data| {
            data.last_hourly_ok_at = Some(time("2026-12-22T03:59:59Z"))
        }),
        ("kill switch on (invalid value)", |data| {
            data.kill_switch = Some(true);
            data.invalid_kill_switch = true;
        }),
        ("kill switch on", |data| data.kill_switch = Some(true)),
        ("OIDC keys stale", |data| data.jwks_age_secs = Some(86_401)),
        ("writer frozen", |data| data.frozen = Some(true)),
        ("corrupt state records", |data| {
            data.corrupt_records = Some(1)
        }),
        ("index metadata expired", |data| {
            data.expires_at = Some(time("2026-12-22T06:00:00Z"))
        }),
        ("index unavailable", |data| {
            data.index_status = IndexStatus::Unavailable
        }),
    ];
    for (reason, change) in cases {
        let mut data = healthy();
        assert_eq!(headline(&data), "Healthy");
        change(&mut data);
        assert_eq!(headline(&data), format!("Needs attention: {reason}"));
    }

    let data = StatusData {
        last_resign_ok_at: Some(time("2026-12-21T04:00:00Z")),
        last_hourly_ok_at: Some(time("2026-12-22T04:00:00Z")),
        jwks_age_secs: Some(86_400),
        ..healthy()
    };
    assert_eq!(headline(&data), "Healthy");
    assert_eq!(
        headline(&StatusData {
            last_resign_ok_at: Some(time("2026-12-21T05:00:00Z")),
            ..healthy()
        }),
        "Healthy"
    );
}

#[test]
fn writer_unavailability_does_not_look_like_overdue_maintenance() {
    let data = StatusData {
        index_status: IndexStatus::Available,
        generated_at: Some(time("2026-12-21T00:00:00Z")),
        ..Default::default()
    };
    assert_eq!(
        headline(&data),
        "Needs attention: writer status unavailable"
    );
}

#[test]
fn missing_cron_successes_get_two_hours_of_grace() {
    let mut data = StatusData {
        generated_at: Some(time("2026-12-22T04:00:00Z")),
        last_resign_ok_at: None,
        last_hourly_ok_at: None,
        last_daily_ok_at: None,
        ..healthy()
    };
    assert_eq!(headline(&data), "Healthy");
    data.generated_at = Some(time("2026-12-22T03:59:59Z"));
    assert_eq!(headline(&data), "Needs attention: hourly job has not run");
    data.last_resign_ok_at = Some(time("2026-12-22T03:59:59Z"));
    assert_eq!(headline(&data), "Needs attention: hourly job has not run");
    data.last_hourly_ok_at = Some(time("2026-12-22T05:17:00Z"));
    assert_eq!(headline(&data), "Needs attention: daily job has not run");
    data.last_daily_ok_at = Some(time("2026-12-22T04:00:00Z"));
    assert_eq!(headline(&data), "Healthy");
}

#[test]
fn status_flags_expired_signing_keys_even_while_meta_is_current() {
    let mut data = healthy();
    data.keys_expiry = Some(time("2026-12-22T06:00:01Z"));
    assert_eq!(headline(&data), "Healthy");
    data.keys_expiry = Some(time("2026-12-22T06:00:00Z"));
    assert_eq!(headline(&data), "Needs attention: signing keys expired");
}

#[test]
fn unknown_oidc_cache_age_gets_one_hour_of_writer_uptime() {
    let mut data = StatusData {
        writer_started_at: Some(time("2026-12-22T05:00:00Z")),
        jwks_age_secs: None,
        ..healthy()
    };
    assert_eq!(headline(&data), "Healthy");
    data.writer_started_at = Some(time("2026-12-22T04:59:59Z"));
    assert_eq!(headline(&data), "Needs attention: OIDC keys not refreshed");
    data.jwks_age_secs = Some(30);
    assert_eq!(headline(&data), "Healthy");
}

#[test]
fn status_distinguishes_current_failures_from_recovered_jobs() {
    let mut data = healthy();
    for (job, reason) in [(CronJob::Daily, "daily"), (CronJob::Hourly, "hourly")] {
        data.last_cron_failure = Some(CronFailure {
            job,
            kind: "index_busy".into(),
            at: time("2026-12-22T05:30:00Z"),
        });
        assert_eq!(
            headline(&data),
            format!("Needs attention: {reason} job failed")
        );
        let page = render(
            Page::Status,
            "example.org",
            time("2026-12-22T06:00:00Z"),
            &data,
        );
        assert!(page.body.contains(&format!(
            "{reason}: index_busy at 2026-12-22T05:30:00Z (30 min ago)"
        )));
        match job {
            CronJob::Daily => data.last_daily_ok_at = Some(time("2026-12-22T05:30:00Z")),
            CronJob::Hourly => data.last_hourly_ok_at = Some(time("2026-12-22T05:30:00Z")),
        }
        assert_eq!(headline(&data), "Healthy");
    }
}

#[test]
fn status_keeps_missing_data_unknown() {
    let mut data = StatusData::default();
    assert_eq!(
        headline(&data),
        "Needs attention: writer status unavailable"
    );
    data.index_status = IndexStatus::Empty;
    let page = render(
        Page::Status,
        "example.org",
        time("2026-12-22T06:00:00Z"),
        &data,
    );
    assert!(
        page.body
            .contains("OIDC key cache age</dt><dd>unknown (not yet refreshed)")
    );
    assert!(page.body.contains("Last cron failure</dt><dd>unknown</dd>"));
    data.frozen = Some(false);
    assert_eq!(headline(&data), "Index empty");
    let page = render(
        Page::Status,
        "example.org",
        time("2026-12-22T06:00:00Z"),
        &data,
    );
    assert!(page.body.contains("Last cron failure</dt><dd>none</dd>"));
}

#[test]
fn health_json_matches_the_status_headline_and_reports_pause() {
    use registry_worker::pages::render_health;
    use serde_json::json;

    let now = time("2026-12-22T06:00:00Z");
    let mut data = healthy();
    assert_eq!(
        render_health("staging", &data, now).unwrap(),
        (
            200,
            json!({
                "deployment_id": "staging",
                "frozen": false,
                "paused": false,
                "status": "ok",
                "reason": null,
                "last_cron_failure": null,
                "resign_age_hours": 2,
            })
        )
    );

    data.kill_switch = Some(true);
    data.invalid_kill_switch = true;
    let (status, body) = render_health("staging", &data, now).unwrap();
    assert_eq!(status, 503);
    assert_eq!(body["paused"], true);
    assert_eq!(body["status"], "attention");
    assert_eq!(body["reason"], "kill switch on (invalid value)");
    assert_eq!(
        headline(&data),
        format!("Needs attention: {}", body["reason"].as_str().unwrap())
    );

    data.frozen = Some(true);
    let (status, body) = render_health("staging", &data, now).unwrap();
    assert_eq!(status, 503);
    assert_eq!(body["frozen"], true);
    assert_eq!(body["reason"], "kill switch on (invalid value)");

    assert!(render_health("staging", &StatusData::default(), now).is_none());
}

#[test]
fn health_clears_a_failure_after_only_its_own_jobs_success() {
    use registry_worker::pages::render_health;
    use serde_json::json;

    let now = time("2026-12-22T06:00:00Z");
    let mut data = healthy();
    data.last_cron_failure = Some(CronFailure {
        job: CronJob::Daily,
        kind: "index_busy".into(),
        at: time("2026-12-22T05:00:00Z"),
    });

    let (status, body) = render_health("staging", &data, now).unwrap();
    assert_eq!(status, 503);
    assert_eq!(body["reason"], "daily job failed");
    assert_eq!(
        body["last_cron_failure"],
        json!({
            "job": "daily", "kind": "index_busy", "at": "2026-12-22T05:00:00Z"
        })
    );

    data.last_daily_ok_at = Some(time("2026-12-22T05:00:00Z"));
    let (status, body) = render_health("staging", &data, now).unwrap();
    assert_eq!(status, 200);
    assert_eq!(body["reason"], json!(null));
    assert_eq!(body["last_cron_failure"], json!(null));
}

#[test]
fn health_reports_a_frozen_writer_with_no_other_problem() {
    let now = time("2026-12-22T06:00:00Z");
    let mut data = healthy();
    data.frozen = Some(true);
    let (status, body) = registry_worker::pages::render_health("production", &data, now).unwrap();
    assert_eq!(status, 503);
    assert_eq!(body["deployment_id"], "production");
    assert_eq!(body["frozen"], true);
    assert_eq!(body["reason"], "writer frozen");
}
