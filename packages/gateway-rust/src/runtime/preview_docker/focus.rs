use super::*;

const EDITABLE_FOCUS: &str = r#"function editableFocus(expectedUrl) {
  if (location.href !== expectedUrl) return false;
  let el = document.activeElement;
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
  if (!el || el.disabled || el.readOnly) return false;
  if (el.tagName === 'TEXTAREA') return true;
  if (el.tagName === 'INPUT') return !['button', 'submit', 'reset', 'checkbox', 'radio', 'file', 'image', 'range', 'color', 'hidden'].includes(el.type.toLowerCase());
  return el.isContentEditable === true;
}"#;

impl PreviewCdpPipe {
    pub(super) async fn read_editable_focus(
        &mut self,
        origin: &url::Origin,
        authority: &dyn PreviewBrowserAuthority,
    ) -> Result<bool, HostError> {
        authority.authorize_capture().await?;
        let session = self.attach_page().await?;
        let Some((before, url, context)) = self.inspection_context(origin, &session).await? else {
            return Ok(false);
        };
        authority.authorize_capture().await?;
        let result = self
            .request(browser_command(
                Some(&session),
                runtime::CallFunctionOn {
                    function_declaration: EDITABLE_FOCUS,
                    execution_context_id: Some(context),
                    arguments: Some(&[runtime::CallArgument {
                        value: Some(json!(url)),
                        unserializable_value: None,
                        object_id: None,
                    }]),
                    return_by_value: Some(true),
                    user_gesture: None,
                    silent: Some(true),
                    await_promise: None,
                    object_id: None,
                },
            ))
            .await?;
        let after = self.main_frame(&session).await?;
        authority.authorize_capture().await?;
        Ok(result["result"]["value"].as_bool() == Some(true)
            && ["id", "loaderId", "url", "urlFragment"]
                .iter()
                .all(|&key| before[key] == after[key]))
    }
}
