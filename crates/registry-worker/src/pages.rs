use std::fmt::Write;

use knacksack_index::registry::Timestamp;
use serde_json::{Value, json};

use crate::cron_status::{CronFailure, CronJob};

const DAY: u64 = 86_400;
const HOUR: i64 = 3_600;
const RESIGN_OVERDUE: i64 = 26 * HOUR;

pub const PAGE_HEADERS: [(&str, &str); 4] = [
    (
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("cache-control", "public, max-age=60"),
];

#[derive(Default, PartialEq, Eq)]
pub enum IndexStatus {
    #[default]
    Unknown,
    Empty,
    Available,
    Unavailable,
}

#[derive(Default)]
pub struct StatusData {
    pub serial: Option<u64>,
    pub generated_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub key_ids: Option<Vec<String>>,
    pub keys_expiry: Option<Timestamp>,
    pub frozen: Option<bool>,
    pub writer_started_at: Option<Timestamp>,
    pub last_consistency: Option<String>,
    pub corrupt_records: Option<usize>,
    pub jwks_age_secs: Option<u64>,
    pub kill_switch: Option<bool>,
    pub invalid_kill_switch: bool,
    pub index_status: IndexStatus,
    pub last_resign_ok_at: Option<Timestamp>,
    pub last_backup_ok_at: Option<Timestamp>,
    pub last_hourly_ok_at: Option<Timestamp>,
    pub last_daily_ok_at: Option<Timestamp>,
    pub last_cron_failure: Option<CronFailure>,
}

pub struct PageResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: [(&'static str, &'static str); 4],
    pub body: String,
}

use crate::router::Page;

pub fn render(page: Page, contact_domain: &str, now: Timestamp, data: &StatusData) -> PageResponse {
    render_at_origin(page, contact_domain, "https://example.org", now, data)
}

pub fn render_at_origin(
    page: Page,
    contact_domain: &str,
    origin: &str,
    now: Timestamp,
    data: &StatusData,
) -> PageResponse {
    let (content_type, body) = match page {
        Page::Home => ("text/html; charset=utf-8", home(contact_domain)),
        Page::Status => ("text/html; charset=utf-8", status(data, now)),
        Page::Security => (
            "text/plain; charset=utf-8",
            security(contact_domain, origin, now),
        ),
        Page::Robots => (
            "text/plain; charset=utf-8",
            "User-agent: *\nDisallow: /v1/\n".into(),
        ),
    };
    PageResponse {
        status: 200,
        content_type,
        headers: PAGE_HEADERS,
        body,
    }
}

pub(crate) fn valid_contact_domain(domain: &str) -> bool {
    domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

pub fn configured_contact_domain(domain: &str, environment: &str) -> bool {
    valid_contact_domain(domain)
        && !(environment == "production" && domain.eq_ignore_ascii_case("example.org"))
}

fn home(domain: &str) -> String {
    let domain = escape(domain);
    document(
        "Knacksack registry",
        &format!(
            r#"<p class="intro">The Knacksack registry is a signed index of agent skills and plugins. Knacksack uses it to find versions and verify package records.</p>
<ul class="links"><li><a href="/status">Registry status</a></li><li><a href="/v1/keys.json">Signing keys</a></li></ul>
<section><h2>Report a problem</h2>
<dl><div><dt>Malware or abuse</dt><dd><a href="mailto:abuse@{domain}">abuse@{domain}</a></dd></div>
<div><dt>Security vulnerabilities</dt><dd><a href="mailto:security@{domain}">security@{domain}</a></dd></div></dl>
<p>We acknowledge reports within 24 hours. We yank malware within 24 hours of a credible report.</p></section>"#
        ),
    )
}

fn status(data: &StatusData, now: Timestamp) -> String {
    let keys = data.key_ids.as_ref().map(|keys| {
        if keys.is_empty() {
            "none".into()
        } else {
            keys.join(", ")
        }
    });
    let expiry = data.keys_expiry.map(|expiry| {
        let remaining = expiry.unix_seconds() - now.unix_seconds();
        if remaining <= 0 {
            format!("{expiry} (expired)")
        } else {
            let days = remaining / DAY as i64;
            if days == 1 {
                format!("{expiry} (1 day left)")
            } else {
                format!("{expiry} ({days} days left)")
            }
        }
    });
    let resign = data.last_resign_ok_at.map(|time| {
        let elapsed = now.unix_seconds() - time.unix_seconds();
        let age = elapsed.max(0) / HOUR;
        let overdue = if elapsed > RESIGN_OVERDUE {
            ", overdue"
        } else {
            ""
        };
        format!("{time} ({age} h ago{overdue})")
    });
    let paused = data
        .kill_switch
        .map(|paused| match (paused, data.invalid_kill_switch) {
            (true, true) => "on (invalid value)",
            (true, false) => "on",
            (false, _) => "off",
        });
    let health = match attention_reason(data, now) {
        Some(reason) => format!("Needs attention: {reason}"),
        None => match data.index_status {
            IndexStatus::Empty => "Index empty".into(),
            IndexStatus::Available if data.frozen == Some(false) => "Healthy".into(),
            _ => "Status unknown".into(),
        },
    };
    let cron_failure = current_cron_failure(data).map_or_else(
        || {
            if data.frozen.is_some() {
                "none"
            } else {
                "unknown"
            }
            .into()
        },
        |failure| {
            let age_minutes = (now.unix_seconds() - failure.at.unix_seconds()).max(0) / 60;
            format!(
                "{}: {} at {} ({age_minutes} min ago)",
                failure.job, failure.kind, failure.at
            )
        },
    );
    let rows = [
        (
            "Index",
            match data.index_status {
                IndexStatus::Unknown => "unknown",
                IndexStatus::Empty => "empty",
                IndexStatus::Available => "available",
                IndexStatus::Unavailable => "unavailable",
            }
            .into(),
        ),
        ("Kill switch", display(paused)),
        ("Last successful resign", display(resign)),
        ("Last successful backup", display(data.last_backup_ok_at)),
        (
            "Last successful hourly run",
            display(data.last_hourly_ok_at),
        ),
        ("Last cron failure", cron_failure),
        ("Serial", display(data.serial)),
        ("Generated at", display(data.generated_at)),
        ("Expires at", display(data.expires_at)),
        ("Signing key IDs", display(keys)),
        ("Signing keys expire", display(expiry)),
        (
            "Writer frozen",
            display(data.frozen.map(|value| if value { "yes" } else { "no" })),
        ),
        (
            "Last consistency check",
            display(data.last_consistency.as_deref()),
        ),
        ("Corrupt state records", display(data.corrupt_records)),
        (
            "OIDC key cache age",
            data.jwks_age_secs.map_or_else(
                || "unknown (not yet refreshed)".into(),
                |age| format!("{age} seconds"),
            ),
        ),
    ];
    let mut body = format!("<p><strong>{health}</strong></p><dl>");
    for (label, value) in rows {
        let value = escape(&value);
        let _ = write!(body, "<div><dt>{label}</dt><dd>{value}</dd></div>");
    }
    body.push_str("</dl>");
    document("Registry status", &body)
}

pub fn render_health(
    deployment_id: &str,
    data: &StatusData,
    now: Timestamp,
) -> Option<(u16, Value)> {
    let frozen = data.frozen?;
    let paused = data.kill_switch?;
    let reason = attention_reason(data, now);
    let attention = reason.is_some();
    Some((
        if attention { 503 } else { 200 },
        json!({
            "deployment_id": deployment_id,
            "frozen": frozen,
            "paused": paused,
            "status": if attention { "attention" } else { "ok" },
            "reason": reason,
            "last_cron_failure": current_cron_failure(data),
            "resign_age_hours": data.last_resign_ok_at.map(|at| age_hours(now, at)),
        }),
    ))
}

fn age_hours(now: Timestamp, at: Timestamp) -> i64 {
    (now.unix_seconds() - at.unix_seconds()).max(0) / 3600
}

fn attention_reason(data: &StatusData, now: Timestamp) -> Option<&'static str> {
    let seconds_since = |at: Timestamp| now.unix_seconds() - at.unix_seconds();
    let past_cron_grace = data
        .generated_at
        .is_some_and(|at| seconds_since(at) > 2 * HOUR);
    if data.frozen.is_none() {
        Some("writer status unavailable")
    } else if data
        .last_resign_ok_at
        .is_some_and(|at| seconds_since(at) > RESIGN_OVERDUE)
    {
        Some("resign overdue")
    } else if past_cron_grace && data.last_hourly_ok_at.is_none() {
        Some("hourly job has not run")
    } else if past_cron_grace && data.last_daily_ok_at.is_none() {
        Some("daily job has not run")
    } else if past_cron_grace && data.last_resign_ok_at.is_none() {
        Some("resign overdue")
    } else if data
        .last_hourly_ok_at
        .is_some_and(|at| seconds_since(at) > 2 * HOUR)
    {
        Some("hourly maintenance overdue")
    } else if data.kill_switch == Some(true) {
        Some(if data.invalid_kill_switch {
            "kill switch on (invalid value)"
        } else {
            "kill switch on"
        })
    } else if data.jwks_age_secs.is_some_and(|age| age > DAY) {
        Some("OIDC keys stale")
    } else if data.jwks_age_secs.is_none()
        && data
            .writer_started_at
            .is_some_and(|at| seconds_since(at) > HOUR)
    {
        Some("OIDC keys not refreshed")
    } else if data.frozen == Some(true) {
        Some("writer frozen")
    } else if data.corrupt_records.is_some_and(|count| count > 0) {
        Some("corrupt state records")
    } else if data.expires_at.is_some_and(|expiry| now >= expiry) {
        Some("index metadata expired")
    } else if data.keys_expiry.is_some_and(|expiry| now >= expiry) {
        Some("signing keys expired")
    } else if let Some(failure) = current_cron_failure(data) {
        Some(match failure.job {
            CronJob::Daily => "daily job failed",
            CronJob::Hourly => "hourly job failed",
        })
    } else if data.index_status == IndexStatus::Unavailable {
        Some("index unavailable")
    } else {
        None
    }
}

fn current_cron_failure(data: &StatusData) -> Option<&CronFailure> {
    data.last_cron_failure.as_ref().filter(|failure| {
        let success = match failure.job {
            CronJob::Daily => data.last_daily_ok_at,
            CronJob::Hourly => data.last_hourly_ok_at,
        };
        !success.is_some_and(|at| failure.cleared_by(failure.job, at))
    })
}

fn display(value: Option<impl std::fmt::Display>) -> String {
    value.map_or_else(|| "unknown".into(), |value| value.to_string())
}

fn security(domain: &str, origin: &str, now: Timestamp) -> String {
    // Keep unvalidated input out of the line-oriented format.
    let domain = if valid_contact_domain(domain) {
        domain
    } else {
        "example.org"
    };
    let origin = if crate::github::valid_endpoint(origin, "https://", true) {
        origin
    } else {
        "https://example.org"
    };
    let expiry = now.checked_add_seconds(180 * DAY).unwrap_or(now);
    format!(
        "Contact: mailto:security@{domain}\nContact: mailto:abuse@{domain}\nExpires: {expiry}\nPolicy: {origin}/status\nCanonical: {origin}/.well-known/security.txt\nPreferred-Languages: en\n# We acknowledge reports within 24 hours.\n# We yank malware within 24 hours of a credible report.\n"
    )
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn document(title: &str, body: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title><style>{STYLE}</style></head>
<body><header><a href="/">Knacksack</a><nav aria-label="Registry"><a href="/status">Status</a></nav></header>
<main><h1>{title}</h1>{body}</main>
<footer><a href="/.well-known/security.txt">Security policy</a></footer></body>
</html>"#
    )
}

// WCAG contrast against the page background (text, muted text, links and focus):
// light #f7f8f4 with #202b26 (13.72), #4f5d54 (6.51), #155b41 (7.56).
// dark  #161f1b with #e4ece6 (14.00), #adc0b4 (8.81), #90dfb4 (10.75).
const STYLE: &str = r#"
:root { color-scheme: light dark; --paper:#f7f8f4; --ink:#202b26; --muted:#4f5d54; --link:#155b41; }
@media (prefers-color-scheme: dark) {
  :root { --paper:#161f1b; --ink:#e4ece6; --muted:#adc0b4; --link:#90dfb4; }
}
* { box-sizing:border-box; }
body { margin:0; background:var(--paper); color:var(--ink); font:1rem/1.6 system-ui,sans-serif;
  overflow-wrap:anywhere; }
header, main, footer { width:min(100% - 2rem, 46rem); margin-inline:auto; }
header { display:flex; flex-wrap:wrap; justify-content:space-between; gap:0 1rem;
  border-block-end:1px solid var(--muted); }
header a, footer a { display:inline-block; padding-block:.65rem; }
header > a { font-weight:700; }
main { padding-block:clamp(1.5rem, 5vw, 4rem); }
h1, h2 { line-height:1.15; margin:0 0 1rem; letter-spacing:-.025em; }
h1 { font-size:clamp(2rem, 6vw, 3.5rem); max-width:20ch; }
h2 { font-size:1.5rem; }
p { margin-block:1rem; max-width:63ch; }
.intro { font-size:1.125rem; max-width:53ch; }
a { color:var(--link); text-underline-offset:.18em; }
a:hover { text-decoration-thickness:.15em; }
a:focus-visible { outline:2px solid var(--link); outline-offset:3px; }
.links { display:flex; flex-wrap:wrap; gap:.35rem 1.25rem; margin-block:1.25rem 2.5rem;
  padding:0; list-style:none; }
.links a { display:inline-block; padding-block:.25rem; }
dl { margin:0; border-block-end:1px solid var(--muted); }
dl div { display:grid; grid-template-columns:minmax(0, 2fr) minmax(0, 3fr); gap:.25rem 1rem;
  border-block-start:1px solid var(--muted); padding:.65rem 0; }
dt { color:var(--muted); font-weight:600; }
dd { margin:0; font-variant-numeric:tabular-nums; }
footer { color:var(--muted); border-block-start:1px solid var(--muted); }
@media (max-width:29rem) { dl div { grid-template-columns:1fr; } }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_refuses_the_placeholder_contact() {
        assert!(!configured_contact_domain("EXAMPLE.org", "production"));
        assert!(configured_contact_domain("example.org", "staging"));
        assert!(!configured_contact_domain("example.org/bad", "staging"));
        assert!(configured_contact_domain(
            "registry.example.org",
            "production"
        ));
    }

    #[test]
    fn every_theme_pair_passes_wcag_aa() {
        fn luminance(rgb: &str) -> f64 {
            [0.2126, 0.7152, 0.0722]
                .into_iter()
                .enumerate()
                .map(|(i, weight)| {
                    let channel =
                        f64::from(u8::from_str_radix(&rgb[i * 2..i * 2 + 2], 16).unwrap()) / 255.0;
                    weight
                        * if channel <= 0.04045 {
                            channel / 12.92
                        } else {
                            ((channel + 0.055) / 1.055).powf(2.4)
                        }
                })
                .sum()
        }

        let colors: Vec<_> = STYLE.split(":#").skip(1).map(|field| &field[..6]).collect();
        assert_eq!(colors.len(), 8);
        for palette in colors.as_chunks::<4>().0 {
            let background = luminance(palette[0]);
            for color in &palette[1..] {
                let foreground = luminance(color);
                let ratio =
                    (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05);
                assert!(
                    ratio >= 4.5,
                    "#{color} against #{} has {ratio:.2}:1",
                    palette[0]
                );
            }
        }
    }
}
