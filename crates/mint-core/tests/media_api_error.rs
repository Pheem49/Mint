use mint_core::api_error::describe_api_error;
use reqwest::StatusCode;

const HOST: &str = "generativelanguage.googleapis.com";

#[test]
fn keeps_the_quota_reason_google_sends() {
    let body = r#"{"error":{"code":429,"message":"You exceeded your current quota.\n* Quota exceeded, limit: 0","status":"RESOURCE_EXHAUSTED"}}"#;

    assert_eq!(
        describe_api_error(StatusCode::TOO_MANY_REQUESTS, HOST, body),
        "HTTP 429 Too Many Requests from generativelanguage.googleapis.com: \
         You exceeded your current quota. * Quota exceeded, limit: 0"
    );
}

#[test]
fn reads_other_provider_shapes_and_plain_bodies() {
    for (body, reason) in [
        (r#"{"error":"bad key"}"#, "bad key"),
        (
            r#"{"title":"Payment","detail":"add billing"}"#,
            "add billing",
        ),
        (
            r#"{"name":"bad_request","errors":["too big","bad ratio"]}"#,
            "too big; bad ratio",
        ),
        ("upstream down", "upstream down"),
    ] {
        assert_eq!(
            describe_api_error(StatusCode::BAD_REQUEST, "", body),
            format!("HTTP 400 Bad Request: {reason}")
        );
    }
}

#[test]
fn leaves_an_empty_body_as_the_status_and_caps_a_long_one() {
    assert_eq!(
        describe_api_error(StatusCode::BAD_GATEWAY, "", ""),
        "HTTP 502 Bad Gateway"
    );

    let long = describe_api_error(StatusCode::BAD_GATEWAY, "", &"ก".repeat(2000));
    assert_eq!(long.chars().filter(|c| *c == 'ก').count(), 800);
    assert!(long.ends_with('…'));
}
