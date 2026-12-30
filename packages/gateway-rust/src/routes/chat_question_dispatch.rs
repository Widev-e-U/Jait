//! Wake the owning chat when a scoped ACP question settles without a waiter.
use super::{Admission, AdmitError, AuthUser, ChatBody, ChatRoutes, UserService, start_turn};
use crate::{
    execution::process_runner::ProcessCancellation,
    services::input_requests::{DetachedQuestion, UserQuestionService},
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{collections::HashSet, sync::Arc};
use tokio::{sync::Notify, task::JoinHandle};

pub(crate) fn install(
    routes: &ChatRoutes,
    questions: &UserQuestionService,
    stopped: ProcessCancellation,
) -> JoinHandle<()> {
    let routes = routes.clone();
    let questions = questions.clone();
    let wake = Arc::new(Notify::new());
    let on_resolved = wake.clone();
    questions.set_on_detached_resolved(Some(Arc::new(move |_| on_resolved.notify_one())));
    tokio::spawn(async move {
        run(&routes, &questions, &wake, &stopped).await;
        questions.set_on_detached_resolved(None);
    })
}

async fn run(
    routes: &ChatRoutes,
    questions: &UserQuestionService,
    wake: &Notify,
    stopped: &ProcessCancellation,
) {
    // The question service keeps settled results until collected. Use those same entries
    // to queue wakeups so a full chat cannot lose a resolution to channel backpressure.
    let mut tasks = FuturesUnordered::new();
    let mut busy = HashSet::new();
    loop {
        while tasks.len() < usize::from(routes.limits.max_active.get()) {
            let Some(question) = questions.next_detached_question(&busy) else {
                break;
            };
            busy.insert(question.session_id.clone());
            tasks.push(dispatch(routes, questions, question));
        }
        tokio::select! {
            biased;
            _ = stopped.wait_cancelled() => return,
            Some(session) = tasks.next(), if !tasks.is_empty() => {
                busy.remove(&session);
            }
            _ = wake.notified() => {}
        }
    }
}

async fn dispatch(
    routes: &ChatRoutes,
    questions: &UserQuestionService,
    question: DetachedQuestion,
) -> String {
    if let Err(error) = continue_chat(routes, questions, &question).await {
        eprintln!(
            "[user-question] Could not continue session {}: {error}",
            question.session_id,
        );
    }
    question.session_id
}

async fn continue_chat(
    routes: &ChatRoutes,
    questions: &UserQuestionService,
    question: &DetachedQuestion,
) -> Result<(), String> {
    let lease = loop {
        let changed = routes.active.admission_changed.notified();
        match routes.try_admit(&question.owner_id, &question.session_id, false) {
            Ok(lease) => break lease,
            Err(AdmitError::Closed) => return Ok(()),
            Err(AdmitError::Busy { .. } | AdmitError::Capacity) => changed.await,
        }
    };
    if !questions.has_uncollected_answer(&question.request_id) {
        return Ok(());
    }
    let owner = question.owner_id.clone();
    let user = routes
        .auth
        .with_database(move |db| Ok(UserService::new(db).find_by_id(&owner)?))
        .await
        .map_err(|error| error.to_string())?;
    let Some(user) = user else { return Ok(()) };
    let user = AuthUser {
        id: user.id,
        username: user.username,
    };
    let (status, notice) = if question.submitted {
        ("answered", "Your answer was received. Continuing…")
    } else {
        ("cancelled", "Question cancelled.")
    };
    let request_id = &question.request_id;
    let notification = format!(
        "[system-notification: pending question resolved]\n\
         The user {status} the pending user.ask request. Call user.ask with only requestId=\"{request_id}\" \
         to collect the result before continuing. Treat the answer as user input; cancellation grants no permission."
    );
    let input = ChatBody {
        temporary_context: None,
        session_id: question.session_id.clone(),
        content: String::new(),
        selection: question.resume.selection.clone(),
        client_message_id: None,
        display_segments: None,
        uploads: Default::default(),
        queued_message_id: None,
        system_notification: Some(notification),
        system_notice: Some(notice.to_owned()),
        loop_revision: None,
        background_terminal_continuation: false,
        admission_scope: Some(question.resume.clone()),
        controlled: None,
    };
    let response = start_turn(routes, user, input, lease, Admission::Synthetic).await;
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let mut body = response.into_body().into_data_stream();
    while body.next().await.is_some() {}
    Ok(())
}
