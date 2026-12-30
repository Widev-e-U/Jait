//! Test the provider boundary with an in-memory Graph transport.
use super::{
    fixture,
    outlook::{DraftApproval, OutlookClient},
    transport::Request,
};
use serde_json::{Value, json};

fn body(request: &Request) -> Value {
    serde_json::from_str(request.body.as_deref().unwrap()).unwrap()
}

#[tokio::test]
async fn outlook_cursors_are_confined_to_the_exact_origin_and_mail_collection() {
    let next = "https://graph.microsoft.com/v1.0/me/mailFolders/a%2Fb/childFolders?$skip=4";
    let (http, calls) = fixture(vec![
        json!({"value":[{"id":"f","parentFolderId":"a/b","displayName":"Inbox","childFolderCount":3,"unreadItemCount":2,"totalItemCount":9}],"@odata.nextLink":next}),
        json!({"value":[]}),
    ]);
    let client = OutlookClient::new(http);
    let list = client
        .operation(
            "token",
            "email_folders",
            &json!({"parentFolderId":"a/b"}),
            None,
        )
        .await
        .unwrap();
    assert_eq!(list["nextCursor"], next);
    assert_eq!(
        list["folders"][0],
        json!({"id":"f","name":"Inbox","parentFolderId":"a/b","childFolderCount":3,"totalCount":9,"unreadCount":2})
    );
    client
        .operation(
            "token",
            "email_folders",
            &json!({"parentFolderId":"a/b","cursor":next}),
            None,
        )
        .await
        .unwrap();
    for cursor in [
        "https://not-graph.example/v1.0/me/mailFolders",
        "https://user@graph.microsoft.com/v1.0/me/mailFolders",
        "https://graph.microsoft.com/v1.0/me/messages",
        "https://graph.microsoft.com/v1.0/me/mailFolders#x",
        "http://graph.microsoft.com/v1.0/me/mailFolders",
        "https://graph.microsoft.com:8443/v1.0/me/mailFolders",
        next,
    ] {
        assert!(
            client
                .operation("token", "email_folders", &json!({"cursor":cursor}), None)
                .await
                .is_err()
        );
    }
    assert!(
        client
            .operation(
                "token",
                "email_folder_delete",
                &json!({"folderId":".."}),
                None
            )
            .await
            .is_err()
    );
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].url, next);
}
#[tokio::test]
async fn outlook_transfer_stops_at_first_unconfirmed_id_and_preserves_partial_result() {
    let (http, calls) = fixture(vec![
        json!({"id":"new","parentFolderId":"inbox"}),
        json!({}),
    ]);
    let client = OutlookClient::new(http);
    let result = client
        .operation(
            "token",
            "email_message_transfer_many",
            &json!({"ids":["a/b","?","c"],"action":"move","destinationId":"inbox"}),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        result["transferred"],
        json!([{"id":"new","folderId":"inbox","sourceId":"a/b"}])
    );
    assert_eq!(result["unconfirmedId"], "?");
    assert_eq!(result["remainingIds"], json!(["c"]));
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].url.ends_with("/me/messages/a%2Fb/move"));
    assert!(calls[1].url.ends_with("/me/messages/%3F/move"));
    assert_eq!(body(&calls[0]), json!({"destinationId":"inbox"}));
}
#[tokio::test]
async fn outlook_draft_update_applies_enabled_signature_inside_html_body() {
    let patch = json!({
        "html":true,
        "body":"<html><body><p>Hello,</p><p>Here is the site plan.</p></body></html>",
        "includeSignature":true
    });
    let mut account: super::contracts::EmailAccount = serde_json::from_value(json!({
        "id":"a","provider":"outlook","email":"owner@example.com","displayName":"Owner",
        "status":"connected","createdAt":"","updatedAt":"","signature":"<Team>\nExample"
    }))
    .unwrap();
    let prepared =
        super::service::EmailService::draft_patch_with_signature(&account, &patch).unwrap();
    let (http, calls) = fixture(vec![json!({"isDraft":true}), json!({"id":"d"})]);
    let result = OutlookClient::new(http)
        .operation(
            "token",
            "email_draft_update",
            &json!({"id":"d","patch":prepared}),
            None,
        )
        .await
        .unwrap();
    assert_eq!(result["messageId"], "d");
    assert_eq!(
        body(&calls.lock().unwrap()[1]),
        json!({"body":{
            "contentType":"HTML",
            "content":"<html><body><p>Hello,</p><p>Here is the site plan.</p><br><br>-- <br>&lt;Team&gt;<br>Example</body></html>"
        }})
    );
    account.signature_enabled = Some(false);
    assert!(
        super::service::EmailService::draft_patch_with_signature(&account, &patch)
            .unwrap_err()
            .to_string()
            .contains("no enabled Jait signature")
    );
}

#[tokio::test]
async fn outlook_state_and_conversation_drafts_keep_original_message_and_supplied_fields() {
    let draft = json!({"id":"d","conversationId":"thread"});
    let (http, calls) = fixture(vec![
        json!({"id":"source","isRead":false,"flag":{"flagStatus":"flagged"}}),
        draft.clone(),
        draft.clone(),
        json!({"isDraft":true}),
        draft,
        json!({"isDraft":false}),
        json!({"isDraft":true}),
        json!({}),
    ]);
    let client = OutlookClient::new(http);
    let run = |name: &'static str, args| {
        let client = client.clone();
        async move { client.operation("token", name, &args, None).await }
    };
    let state = run(
        "email_message_state",
        json!({"id":"source","isRead":false,"flagStatus":"flagged"}),
    )
    .await
    .unwrap();
    assert_eq!(
        state,
        json!({"id":"source","unread":true,"flagStatus":"flagged"})
    );
    let reply = run(
        "email_conversation_draft",
        json!({"id":"source","action":"replyAll"}),
    )
    .await
    .unwrap();
    assert_eq!(
        reply,
        json!({"messageId":"d","threadId":"thread","folder":"drafts"})
    );
    run(
        "email_conversation_draft",
        json!({"id":"source","action":"forward","to":"to@example.com","comment":"hello\nmessage"}),
    )
    .await
    .unwrap();
    run(
        "email_draft_update",
        json!({"id":"d","patch":{"cc":"","body":"one<br>two","html":true}}),
    )
    .await
    .unwrap();
    assert!(
        run(
            "email_draft_attachment_remove",
            json!({"id":"sent","attachmentId":"bad"})
        )
        .await
        .is_err()
    );
    run(
        "email_draft_attachment_remove",
        json!({"id":"d","attachmentId":"a/b"}),
    )
    .await
    .unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(
        body(&calls[0]),
        json!({"isRead":false,"flag":{"flagStatus":"flagged"}})
    );
    assert!(calls[1].url.ends_with("/messages/source/createReplyAll"));
    assert!(calls[1].body.is_none());
    assert_eq!(
        body(&calls[2]),
        json!({"comment":"hello\nmessage","toRecipients":[{"emailAddress":{"address":"to@example.com"}}]})
    );
    assert_eq!(
        body(&calls[4]),
        json!({"body":{"contentType":"HTML","content":"one<br>two"},"ccRecipients":[]})
    );
    assert!(calls[7].url.ends_with("/d/attachments/a%2Fb"));
    assert_eq!(calls[7].method, "DELETE");
}

#[tokio::test]
async fn outlook_draft_send_is_bound_to_the_message_version_and_recipients() {
    let draft = json!({"id":"d","changeKey":"v1","isDraft":true,"subject":"review","hasAttachments":true,
        "toRecipients":[{"emailAddress":{"address":"first@example.org"}}]});
    let files = json!({"value":[{"id":"f","name":"test.txt","size":8,"@odata.type":"#microsoft.graph.fileAttachment","contentBytes":"hidden"}]});
    let mut changed = draft.clone();
    changed["toRecipients"][0]["emailAddress"]["address"] = json!("second@example.org");
    let (http, calls) = fixture(vec![
        draft.clone(),
        files.clone(),
        changed,
        files.clone(),
        draft,
        files,
        json!({}),
    ]);
    let client = OutlookClient::new(http);
    let args = json!({"id":"d"});
    assert!(
        client
            .operation("token", "email_draft_send", &args, None)
            .await
            .is_err()
    );
    let review = client.draft_review("token", "d").await.unwrap();
    assert_eq!(review["attachments"][0]["kind"], "fileAttachment");
    assert!(!review.to_string().contains("hidden"));
    assert!(
        client
            .operation(
                "token",
                "email_draft_send",
                &args,
                Some(DraftApproval {
                    snapshot: &review,
                    authorize: Box::pin(async { panic!("changed draft reached dispatch") })
                })
            )
            .await
            .is_err()
    );
    assert_eq!(calls.lock().unwrap().len(), 4);
    client
        .operation(
            "token",
            "email_draft_send",
            &args,
            Some(DraftApproval {
                snapshot: &review,
                authorize: Box::pin(async { true }),
            }),
        )
        .await
        .unwrap();
    let calls = calls.lock().unwrap();
    assert!(calls[..6].iter().all(|r| r.method == "GET"));
    assert_eq!(calls[6].method, "POST");
    assert!(calls[6].url.ends_with("/messages/d/send"));
}

#[tokio::test]
async fn outlook_folder_and_rule_writes_have_the_expected_graph_methods() {
    let f = json!({"id":"new","displayName":"Mail"});
    let (http, calls) = fixture(vec![
        f.clone(),
        f.clone(),
        f.clone(),
        f,
        json!({}),
        json!({"value":[]}),
        json!({"id":"new"}),
        json!({"id":"new"}),
        json!({}),
    ]);
    let client = OutlookClient::new(http);
    let root = "/me/mailFolders";
    for (name, args, method, path) in [
        (
            "email_folder_create",
            json!({"name":"Mail","parentFolderId":"p"}),
            "POST",
            "/p/childFolders",
        ),
        (
            "email_folder_rename",
            json!({"name":"Mail","folderId":"old"}),
            "PATCH",
            "/old",
        ),
        (
            "email_folder_copy",
            json!({"folderId":"old","destinationId":"inbox"}),
            "POST",
            "/old/copy",
        ),
        (
            "email_folder_move",
            json!({"folderId":"old","destinationId":"inbox"}),
            "POST",
            "/old/move",
        ),
        (
            "email_folder_delete",
            json!({"folderId":"old"}),
            "DELETE",
            "/old",
        ),
        ("email_rules", json!({}), "GET", "/inbox/messageRules"),
        (
            "email_rule_create",
            json!({"rule":{"displayName":"Mail","isEnabled":true}}),
            "POST",
            "/inbox/messageRules",
        ),
        (
            "email_rule_update",
            json!({"ruleId":"a/b","patch":{"isEnabled":false}}),
            "PATCH",
            "/inbox/messageRules/a%2Fb",
        ),
        (
            "email_rule_delete",
            json!({"ruleId":"id"}),
            "DELETE",
            "/inbox/messageRules/id",
        ),
    ] {
        client.operation("token", name, &args, None).await.unwrap();
        let calls = calls.lock().unwrap();
        let last = calls.last().unwrap();
        assert_eq!(last.method, method);
        assert!(last.url.ends_with(&format!("{root}{path}")));
    }
    let calls = calls.lock().unwrap();
    assert_eq!(body(&calls[0]), json!({"displayName":"Mail"}));
    assert_eq!(body(&calls[7]), json!({"isEnabled":false}));
}

#[tokio::test]
async fn outlook_draft_send_checks_permission_after_the_last_attachment_page() {
    let draft = json!({"id":"d","changeKey":"v1","isDraft":true,"hasAttachments":true,
        "toRecipients":[{"emailAddress":{"address":"first@example.org"}}]});
    let first = json!({"value":[{"id":"a","name":"one.txt"}],
        "@odata.nextLink":"https://graph.microsoft.com/v1.0/me/messages/d/attachments?$skip=1"});
    let last = json!({"value":[{"id":"b","name":"two.txt"}]});
    let (http, calls) = fixture(vec![
        draft.clone(),
        first.clone(),
        last.clone(),
        draft.clone(),
        first.clone(),
        json!({"value":[{"id":"other"}]}),
        draft.clone(),
        first.clone(),
        last.clone(),
        draft,
        first,
        last,
    ]);
    let client = OutlookClient::new(http);
    let args = json!({"id":"d"});
    let snapshot = client.draft_review("token", "d").await.unwrap();
    assert_eq!(snapshot["attachments"].as_array().unwrap().len(), 2);
    for changed in [true, false] {
        let approval = DraftApproval {
            snapshot: &snapshot,
            authorize: Box::pin(async {
                assert!(!changed, "stale attachment reached the dispatch check");
                let requests = calls.lock().unwrap();
                assert_eq!(requests.len(), 9);
                assert!(
                    requests
                        .last()
                        .unwrap()
                        .url
                        .ends_with("/attachments?$skip=1")
                );
                false
            }),
        };
        let error = client
            .operation("token", "email_draft_send", &args, Some(approval))
            .await
            .unwrap_err();
        if changed {
            assert!(error.contains("draft changed"));
        } else {
            assert_eq!(
                error,
                "Outlook send approval is no longer valid. Review the current draft before sending."
            );
        }
    }
    assert!(calls.lock().unwrap().iter().all(|r| r.method == "GET"));
    let approval = DraftApproval {
        snapshot: &snapshot,
        authorize: Box::pin(std::future::pending()),
    };
    let mut pending =
        Box::pin(client.operation("token", "email_draft_send", &args, Some(approval)));
    assert!(futures_util::poll!(&mut pending).is_pending());
    drop(pending);
    let requests = calls.lock().unwrap();
    assert_eq!(requests.len(), 12);
    assert!(requests.iter().all(|r| r.method == "GET"));
}

#[tokio::test]
async fn outlook_draft_send_does_not_repeat_an_uncertain_submission() {
    let draft =
        json!({"id":"d","changeKey":"v1","isDraft":true,"subject":"Review","hasAttachments":false});
    let (http, calls) = fixture(vec![draft.clone(), draft]);
    let writes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = writes.clone();
    let client = OutlookClient::new(std::sync::Arc::new(move |request| {
        if request.method == "POST" {
            assert!(request.url.ends_with("/messages/d/send"));
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Box::pin(async { Err("transport unavailable".into()) });
        }
        http(request)
    }));
    let snapshot = client.draft_review("token", "d").await.unwrap();
    let approval = DraftApproval {
        snapshot: &snapshot,
        authorize: Box::pin(async { true }),
    };
    let result = client
        .operation(
            "token",
            "email_draft_send",
            &json!({"id":"d"}),
            Some(approval),
        )
        .await;
    assert!(result.is_err());
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(calls.lock().unwrap().len(), 2);
}
