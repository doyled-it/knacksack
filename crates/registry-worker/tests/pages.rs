use registry_worker::{
    pages::{PAGE_HEADERS, StatusData, render},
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
    use registry_worker::pages::{IndexStatus, render_at_origin};
    let now = "2026-12-22T06:00:01Z".parse().unwrap();
    let data = StatusData {
        kill_switch: Some(true),
        invalid_kill_switch: true,
        index_status: IndexStatus::Unavailable,
        last_resign_ok_at: Some("2026-12-21T04:00:00Z".parse().unwrap()),
        last_backup_ok_at: Some("2026-12-22T04:00:00Z".parse().unwrap()),
        last_hourly_ok_at: Some("2026-12-22T05:17:00Z".parse().unwrap()),
        last_cron_failure: Some("index_busy".into()),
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
