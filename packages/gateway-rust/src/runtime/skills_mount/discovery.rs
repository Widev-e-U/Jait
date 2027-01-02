//! On-demand lookup uses the same live registry and scoped reader as turn preparation.
//! No path, owner, worker or list of permitted IDs comes from model input.
use super::{
    AuthState, LiveSkills, ProcessCancellation, ProjectSourceRestrictions, ScopedSkillFileReader,
    TurnSkills, WorkerSkillScope, check_turn_profile, parse_frontmatter, thread_router,
};
use crate::{
    integrations::skills::SkillView,
    security::consent_executor::ToolExecutionContext,
    tools::skill_discovery::{read_tool, search_tool},
};
use serde_json::{Value, json};

#[derive(PartialEq, Eq)]
struct Scope {
    sources: ProjectSourceRestrictions,
    thread: Option<String>,
    pins: Option<Vec<String>>,
    persona: Option<String>,
    owner_installation: bool,
}

impl Scope {
    async fn read(auth: &AuthState, ctx: &ToolExecutionContext, worker: bool) -> Option<Self> {
        let owner = ctx.user_id.clone();
        let session = ctx.session_id.clone();
        auth.with_read_database(move |db| {
            let actor = super::super::chat_tools::execution_actor(db, &owner, &session)?;
            let thread = actor.as_ref().and_then(|a| a.thread.clone());
            let persona = actor.and_then(|a| a.persona);
            let pins = if let Some(id) = &thread {
                WorkerSkillScope::read(db, &owner, &session, id)?.pins
            } else {
                if worker || session.starts_with("thread-run-") {
                    return Err("Missing execution thread".into());
                }
                check_turn_profile(db, &owner, persona.as_deref())?;
                None
            };
            Ok(Self {
                sources: ProjectSourceRestrictions::load(db, &owner)?,
                thread,
                pins,
                persona,
                owner_installation: super::UserService::new(db).is_owner(&owner)?,
            })
        })
        .await
        .ok()
    }

    fn lookup(
        &self,
        live: &mut LiveSkills,
        reader: &ScopedSkillFileReader,
        cancellation: &ProcessCancellation,
        name: &str,
        input: &Value,
    ) -> Option<Value> {
        let mut installed = live.installed(&self.sources, cancellation).ok()?;
        // A non-owner can read bundled workflows only. A worker also has to
        // respect its pins and the trusted origin of each core workflow.
        installed.retain(|skill| {
            let must_be_bundled = !self.owner_installation
                || (self.thread.is_some() && thread_router::is_core_skill(&skill.id));
            !skill.disable_model_invocation
                && self
                    .pins
                    .as_ref()
                    .is_none_or(|pins| pins.contains(&skill.id))
                && (!must_be_bundled || live.is_bundled(skill))
        });
        if cancellation.is_cancelled() {
            return None;
        }
        let visible = SkillView(&installed);
        match name {
            "skills.search" => {
                let query = input["query"].as_str()?.trim();
                if query.is_empty() || query.len() > 2048 {
                    return None;
                }
                let mut out = search_tool(&visible, query, input["limit"].as_f64());
                // Search can be granted independently of the read operation.
                out.message = format!(
                    "{} matching installed skills.",
                    out.data.as_ref()?.matches.len()
                );
                Some(json!(out))
            }
            "skills.read" => {
                let id = input["id"].as_str()?;
                let out = read_tool(&visible, id, reader);
                if let Some(data) = &out.data {
                    // A file can become manual-only during the rescan interval.
                    let current = parse_frontmatter(&data.content).ok()?;
                    if current.disable_model_invocation
                        || current.name.is_none()
                        || current.description.is_none()
                    {
                        return None;
                    }
                }
                Some(json!(out))
            }
            _ => None,
        }
    }
}

impl TurnSkills {
    pub(in crate::runtime) async fn query(
        &self,
        auth: &AuthState,
        ctx: &ToolExecutionContext,
        worker: bool,
        name: &str,
        input: Value,
    ) -> Option<Value> {
        let scope = Scope::read(auth, ctx, worker).await?;
        let live = self.live.clone();
        let reader = self.reader.with_sources(scope.sources.clone());
        let cancel = ctx.cancellation.clone();
        let name = name.to_owned();
        let (before, result) = tokio::task::spawn_blocking(move || {
            let result = scope.lookup(&mut *live.lock().ok()?, &reader, &cancel, &name, &input)?;
            Some((scope, result))
        })
        .await
        .ok()??;
        (Scope::read(auth, ctx, worker).await? == before).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::worker_skill_tests::registry;
    use super::*;

    #[test]
    fn search_and_read_agree_on_pins_manual_only_and_live_disablement() {
        let (mut live, reader) = registry();
        let cancel = ProcessCancellation::default();
        let mut scope = Scope {
            sources: ProjectSourceRestrictions::default(),
            thread: Some("worker".into()),
            pins: Some(vec!["machines".into()]),
            persona: None,
            owner_installation: false,
        };
        let read = |scope: &Scope, live: &mut LiveSkills, id: &str| {
            scope
                .lookup(live, &reader, &cancel, "skills.read", &json!({"id":id}))
                .unwrap()["ok"]
                == true
        };
        let search = |scope: &Scope, live: &mut LiveSkills| {
            scope
                .lookup(
                    live,
                    &reader,
                    &cancel,
                    "skills.search",
                    &json!({"query":"Wake-on-LAN"}),
                )
                .unwrap()["data"]["matches"]
                .clone()
        };
        assert_eq!(search(&scope, &mut live)[0]["id"], "machines");
        assert!(read(&scope, &mut live, "machines"));
        assert!(!read(&scope, &mut live, "email"));
        assert!(!read(&scope, &mut live, "../machines"));
        scope.pins = Some(vec![]);
        assert_eq!(search(&scope, &mut live), json!([]));
        assert!(!read(&scope, &mut live, "machines"));
        scope.pins = Some(vec!["machines".into()]);
        live.enabled.insert("machines".into(), false);
        assert_eq!(search(&scope, &mut live), json!([]));
        assert!(!read(&scope, &mut live, "machines"));
        // A rescan during disablement can cache false. The newest override wins.
        live.cached_skills
            .iter_mut()
            .find(|s| s.id == "machines")
            .unwrap()
            .enabled = false;
        live.enabled.insert("machines".into(), true);
        assert!(read(&scope, &mut live, "machines"));
        assert_eq!(search(&scope, &mut live)[0]["id"], "machines");
        live.cached_skills
            .iter_mut()
            .find(|s| s.id == "machines")
            .unwrap()
            .disable_model_invocation = true;
        assert_eq!(search(&scope, &mut live), json!([]));
        assert!(!read(&scope, &mut live, "machines"));
    }
}
