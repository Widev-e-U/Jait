use super::*;
use crate::services::calendar::Response;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn pages(pages: Vec<Value>) -> (Transport, Arc<AtomicUsize>) {
    let visits = Arc::new(AtomicUsize::new(0));
    let observed = visits.clone();
    (
        Arc::new(move |req| {
            let index = observed.fetch_add(1, Ordering::SeqCst);
            let page = pages.get(index).expect("Unexpected page request").clone();
            Box::pin(async move {
                assert_eq!(req.headers["Authorization"], "Bearer example");
                assert_eq!(req.headers["Prefer"], "outlook.timezone=\"UTC\"");
                assert_eq!(req.method, "GET");
                assert!(
                    req.url
                        .starts_with("https://graph.microsoft.com/v1.0/me/calendarView?")
                );
                Ok(Response {
                    status: 200,
                    data: Ok(page),
                })
            })
        }),
        visits,
    )
}

#[tokio::test]
async fn calendar_pages_preserve_event_identity_search_and_utc_dates() {
    let next = format!("{GRAPH}/calendarView?$skiptoken=page2");
    let (api, calls) = pages(vec![
        json!({"value":[{"isCancelled":true},{"id":"irrelevant","subject":"Other"}],"@odata.nextLink":next}),
        json!({"value":[{"id":"a","subject":"Hello","bodyPreview":"Test","location":{"displayName":"Boardroom"},"start":{"dateTime":"2028-01-03T02:37:05.9876543"},"end":{"dateTime":"2028-01-03T04:37:05+01:00"},"organizer":{"emailAddress":{"name":"Sam"}},"attendees":[{"emailAddress":{"address":"test@example.test"}}],"webLink":"https://outlook.office.com/calendar"},
            {"id":"b","subject":"Boardroom","isAllDay":true,"start":{"dateTime":"2028-01-04T00:00:00.0000000"},"end":{"dateTime":"2028-01-05T00:00:00.0000000"}}],"@odata.nextLink":next}),
    ]);
    let events = microsoft_events(
        &api,
        "example",
        "2028-01-01",
        "2028-01-10",
        2,
        Some("\u{feff}BOARDROOM \u{feff}"),
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(events[0]["calendarId"], "primary");
    assert_eq!(events[0]["calendarName"], "Microsoft Teams");
    assert_eq!(events[0]["start"], "2028-01-03T02:37:05.987Z");
    assert_eq!(events[0]["end"], "2028-01-03T03:37:05.000Z");
    assert_eq!(events[0]["attendees"], json!(["test@example.test"]));
    assert_eq!(events[0]["organizer"], "Sam");
    assert_eq!(events[1]["start"], "2028-01-04");
    assert_eq!(events[1]["end"], "2028-01-05");
}

#[tokio::test]
async fn calendar_pages_do_not_forward_credentials_to_a_different_collection() {
    for target in [
        "https://graph.microsoft.com/v1.0/me/messages?$top=1",
        "https://graph.microsoft.com/v1.0/me/calendar?$top=1",
        "https://graph.microsoft.com/v1.0/me/calendarView/../messages?$top=1",
        "https://graph.microsoft.com.invalid.example/v1.0/me/calendarView?$top=1",
        "https://graph.microsoft.com/v1.0/me/calendarView?a=x#fragment",
    ] {
        let (api, calls) = pages(vec![json!({"value":[],"@odata.nextLink":target})]);
        assert!(
            microsoft_events(&api, "example", "a", "b", 1, None)
                .await
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
    let (api, calls) = pages(vec![
        json!({"value":[{"id":"event","start":{"dateTime":"invalid"}}]}),
    ]);
    assert!(
        microsoft_events(&api, "example", "a", "b", 0, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(
        microsoft_events(&api, "example", "a", "b", 1, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn authorization_requires_a_refresh_token_and_reports_provider_rejection() {
    let app = CalendarOAuthCredentials {
        client_id: "client".into(),
        client_secret: "fixture".into(),
    };
    let clock: Clock = Arc::new(|| 1000);
    for (status, error) in [
        (200, "Microsoft did not grant ongoing calendar access."),
        (
            401,
            "Microsoft calendar authorization failed. Sign in again in Messenger.",
        ),
    ] {
        let http: Transport = Arc::new(move |request| {
            Box::pin(async move {
                assert_eq!(request.url, format!("{AUTHORITY}/token"));
                assert!(
                    request
                        .body
                        .unwrap()
                        .contains("grant_type=authorization_code")
                );
                Ok(Response {
                    status,
                    data: Ok(json!({"access_token":"fixture-access","expires_in":120})),
                })
            })
        });
        let result = microsoft_tokens(
            &http,
            &clock,
            &app,
            MicrosoftTokenGrant::AuthorizationCode {
                code: "fixture-code",
                redirect_uri: "https://example.test/return",
                code_verifier: "fixture-verifier",
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), error);
    }
}

#[tokio::test]
async fn refresh_reuses_only_the_previous_refresh_token() {
    let app = CalendarOAuthCredentials {
        client_id: "client".into(),
        client_secret: "fixture".into(),
    };
    let clock: Clock = Arc::new(|| 1000);
    for (response, expires_at) in [
        (
            json!({"access_token":"new","expires_in":120}),
            Some(121_000.0),
        ),
        (
            json!({"access_token":"new","expires_in":" 120 "}),
            Some(121_000.0),
        ),
        (json!({"access_token":"new"}), None),
        (json!({"access_token":"new","expires_in":"unknown"}), None),
    ] {
        let http: Transport = Arc::new(move |req| {
            let response = response.clone();
            Box::pin(async move {
                assert_eq!(req.method, "POST");
                assert_eq!(
                    req.url,
                    "https://login.microsoftonline.com/common/oauth2/v2.0/token"
                );
                assert!(
                    req.body
                        .unwrap()
                        .contains("grant_type=refresh_token&refresh_token=prior")
                );
                Ok(Response {
                    status: 200,
                    data: Ok(response),
                })
            })
        });
        let next = microsoft_tokens(
            &http,
            &clock,
            &app,
            MicrosoftTokenGrant::RefreshToken {
                refresh_token: "prior",
            },
        )
        .await
        .unwrap();
        assert_eq!(next["refreshToken"], "prior");
        assert_eq!(next["accessToken"], "new");
        assert_eq!(next.get("expiresAt"), Some(&json!(expires_at)));
    }
}
