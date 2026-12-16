use super::{
    PlanTools, ToolExecutionContext, ToolResult,
    action::{Action, State},
    bad_input, changed, success,
};
use crate::runtime::plan_integration::{IntegrationError, IntegrationReview};
use serde_json::json;
use std::{path::Path, sync::Arc};

pub(super) fn unavailable() -> ToolResult {
    ToolResult::message(
        false,
        "Workflow integration requires an owned gateway-local Git checkout inside the project.",
    )
}
pub(super) fn failure(error: IntegrationError) -> ToolResult {
    match error {
        IntegrationError::Unavailable => unavailable(),
        IntegrationError::Busy => ToolResult::message(false, "Workflow integration is busy."),
        IntegrationError::Conflict(reason) => ToolResult::message(false, reason),
        IntegrationError::Git => {
            ToolResult::message(false, "Git could not inspect or update the workflow.")
        }
    }
}
fn checkout(state: &State) -> Result<&Path, ToolResult> {
    state.visible["repository"]["path"]
        .as_str()
        .map(Path::new)
        .ok_or_else(unavailable)
}

impl PlanTools {
    pub(super) async fn git_review(
        &self,
        action: &Action,
        state: &State,
        ctx: &ToolExecutionContext,
    ) -> Result<Option<IntegrationReview>, ToolResult> {
        let (Action::Apply { run, .. } | Action::Cleanup { run, .. }) = action else {
            return Ok(None);
        };
        let path = checkout(state)?;
        let view = self
            .routes
            .integration
            .review(run, path)
            .await
            .map_err(failure)?;
        if ctx.cancellation.is_cancelled() {
            return Err(changed());
        }
        if matches!(action, Action::Apply { .. }) && !view.view.exists {
            return Err(ToolResult::message(false, "Review branch does not exist."));
        }
        Ok(Some(view))
    }

    pub(super) async fn execute_git(
        &self,
        tool: &str,
        ctx: &ToolExecutionContext,
        action: Arc<Action>,
        expected: Arc<State>,
        review: Arc<IntegrationReview>,
    ) -> Result<ToolResult, ToolResult> {
        let integration = &self.routes.integration;
        let _guard = integration.mutation().map_err(failure)?;
        if self.inspect(tool, ctx, action.clone()).await? != *expected {
            return Err(changed());
        }
        if self.git_review(&action, &expected, ctx).await?.as_ref() != Some(review.as_ref()) {
            return Err(changed());
        }
        if self.inspect(tool, ctx, action.clone()).await? != *expected
            || ctx.cancellation.is_cancelled()
        {
            return Err(changed());
        }
        let path = checkout(&expected)?;
        match action.as_ref() {
            Action::Apply { run, cleanup, .. } => {
                let view = integration
                    .apply_bound(run, path, *cleanup, Some(&review), &ctx.cancellation)
                    .await
                    .map_err(failure)?;
                Ok(success("Review branch applied", json!(view)))
            }
            Action::Cleanup { run, delete } => {
                let view = integration
                    .cleanup_bound(run, path, *delete, Some(&review), &ctx.cancellation)
                    .await
                    .map_err(failure)?;
                Ok(success("Run worktrees cleaned up", json!(view)))
            }
            _ => Err(bad_input()),
        }
    }
}
