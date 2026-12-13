//! Compare plain text and HTML formatting decisions with the live TypeScript tools.
#[path = "../src/internal_driver.rs"]
mod internal_driver;

use jait_gateway::tools::email_body_format::{
    assert_email_body_formatting, email_body_guidance, plain_email_body_guidance,
};
use serde_json::json;
use std::{fs, path::PathBuf};

#[test]
fn email_body_format_matches_reference_for_text_and_html_content_lines() {
    let cases = [
        (None, false),
        (Some("\u{feff}"), false),
        (Some("One\n\u{feff}"), false),
        (Some("One\n\u{85}"), false),
        (Some("One\rTwo\r\n\r\n"), false),
        (Some("One\\nTwo"), false),
        (Some("<p>One</p><p>&nbsp;</p>"), true),
        (Some("<p>One</p><p>&#160;</p>"), true),
        (Some("One&NewLine;Two"), true),
        (Some("One < 2<br>Two"), true),
        (Some("<p>One</p><!-- > <p>Hidden</p> -->"), true),
        (
            Some("<script>const text = '<script>';</script><p>One</p><p>Two</p>"),
            true,
        ),
        (Some("<script/><p>One</p><p>Two</p>"), true),
        (Some("<p>One</p><br><span>Two</span>"), true),
        (Some("<p>one<hr>two"), true),
        (Some("one</br>two"), true),
        (Some("<p>one<textarea></p><p>two</p></textarea>"), true),
        (Some("<p>one<title></p><p>two</p></title>"), true),
        (Some("<p>one<xmp></p><p>two</p></xmp>"), true),
        (Some("<p>one</p><!---><p>two</p>"), true),
        (Some("<p>one</p><!-- --!><p>two</p>"), true),
        (Some("<p>one</p><svg><script/><p>two</p></svg>"), true),
        (Some("<p>one</p><!-----><p>two</p>"), true),
        (Some("<h1>one<h3>two"), true),
        (Some("<p>one<aside>two"), true),
        (Some("<p><template>hidden</p>two<br>three"), true),
        (Some("<p>one<iframe></p><p>two</p></iframe>"), true),
        (Some("<p>one<plaintext></p><p>two</p>"), true),
        (Some("<head><title>hidden</title><body>one<br>two"), true),
        (
            Some("<svg><foreignObject><p>one</p><p>two</p></foreignObject></svg>"),
            true,
        ),
        (Some("<p>one</p><svg><![CDATA[two < three]]></svg>"), true),
        (
            Some("<p>one</p><svg><script href=foo/><p>two</p></svg>"),
            true,
        ),
        (Some("<p title=unquoted'attr>one</p>two"), true),
        (Some("<p title=\"1 > 0\">one</p>two"), true),
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/disposable")
        .join(format!("emailbody-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let input = cases
        .iter()
        .map(|(body, html)| json!({"body":body,"html":html}))
        .collect::<Vec<_>>();
    let result = internal_driver::call(
        &root,
        &dir,
        json!({"version":1,"calls":[{"op":"emailbody.format","cases":input}]}),
        &|| false,
    )
    .unwrap();
    let reference = result[0]["errors"].as_array().unwrap();
    assert_eq!(reference.len(), cases.len());
    for ((body, html), expected) in cases.into_iter().zip(reference) {
        let error = assert_email_body_formatting(body, html).err();
        assert_eq!(&json!(error), expected, "body: {body:?}, html: {html}");
    }
    assert_eq!(
        plain_email_body_guidance(),
        result[0]["plainEmailBodyGuidance"]
    );
    assert_eq!(email_body_guidance(), result[0]["emailBodyGuidance"]);
}
