// Compare synthetic values only. Never pass actual tool arguments to a child.
use super::*;
use std::process::Command;

const REFERENCE: &str = r#"
        import {isSensitiveUtcpInputKey as sensitive, redactSensitiveInputForAudit as redact} from './src/tools/input-redaction.ts';
        import {assertNoPlaintextUtcpCredentials as check} from './src/tools/utcp-vault.ts';
        const keys = [
          'auth', 'authorization', 'proxyAuthorization', 'proxy_authorization', 'PROXY-AUTHORIZATION',
          'password','nestedSecret','x.apiKey','prefixApiKey','API_KEY','ApiKey','apiKey','apikey','access-token',
          'authToken','accessToken','refreshToken','id_token','clientSecret','cookie','token','jobId',
          'x-auth-value','X-Custom-Key','X-Token-Id','x-key-id','x_cookie_id','key',
          'password_id','secretId','my-ID-token','client-secret-id','foo-id','id','secret_name',
          'authentications','apitoken','refresh_token_hint','end-token\n','Äuth','key_name'
        ];
        const accepted = value => { try { check(value); return true; } catch { return false; } };
        const fields = Object.fromEntries(keys.map(k=>[k,'fixture']));
        const input = {fields, headers:[fields,[fields]], nested:[{headers:fields, example:{token:fields}}]};
        let deep = 'end';
        for(let i=0;i<34;i++) deep = {safe:'ordinary', child:deep};
        input.deep=deep;
        const cases=keys.map(k=>[k,sensitive(k),sensitive(k,true),
             accepted({[k]:'fixture'}),accepted({headers:[{[k]:'fixture'}]})]);
        console.log(JSON.stringify({cases,input,audit:redact(input)}));
    "#;

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn utcp_classifier_and_audit_copy_match_typescript_with_headers_and_depth_limits() {
    let output = Command::new("bun")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gateway"))
        .args(["-e", REFERENCE])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let cases = result["cases"].as_array().unwrap();
    assert!(cases.len() >= 40);
    for case in cases {
        let key = case[0].as_str().unwrap();
        for header in [false, true] {
            let sensitive = utcp_input_field(key, header).1;
            assert_eq!(
                case[1 + usize::from(header)],
                sensitive,
                "{key} header={header}"
            );
            assert_eq!(
                case[3 + usize::from(header)],
                !sensitive,
                "stored {key} header={header}"
            );
        }
    }
    let input = ToolInput::new(&result["input"]);
    assert_eq!(redacted_input(&input).value(), result["audit"]);
    assert_eq!(input.value(), result["input"]);
}

#[test]
fn compact_proxy_authorization_is_also_protected_with_prefixes() {
    for key in [
        "PROXYAUTHORIZATION",
        "prefix_proxyauthorization",
        "X-proxyauthorization",
    ] {
        assert!(utcp_input_field(key, false).1);
        let input = ToolInput::new(&json!({(key):"fixture"}));
        assert_eq!(redacted_input(&input).value()[key], "[redacted]");
        assert_eq!(input.value()[key], "fixture");
    }
}
