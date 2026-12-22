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
