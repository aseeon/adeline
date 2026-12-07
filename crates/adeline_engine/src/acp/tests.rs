//! Tests of the ACP worker against a scripted agent: forks, options, retries,
//! permissions and logins.

use super::*;
use adeline_core::conversation::Selections;
use std::sync::Mutex;

fn config() -> ExecutionConfig {
    ExecutionConfig {
        name: "Josh".into(),
        harness: harness::OMP.into(),
        command: "omp.exe".into(),
        arguments: vec!["acp".into()],
        selections: Selections {
            model: "openai-codex/gpt-6-sol".into(),
            effort: "high".into(),
            ..Default::default()
        },
        directory: std::env::current_dir().expect("cwd"),
        ..Default::default()
    }
}

type Sent = Arc<Mutex<Vec<Outgoing>>>;

fn worker() -> (Worker, async_channel::Receiver<Event>, Sent) {
    let (events, received) = async_channel::unbounded();
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut worker = Worker::new(
        "conversation-1".into(),
        config(),
        Some("session-1".into()),
        events,
        sender,
        receiver,
    );
    let sent = Sent::default();
    worker.connection = Connection::Up(Link::Test(Arc::clone(&sent)), Setup::Ready);
    worker.features = Some(Features {
        known: true,
        ..Default::default()
    });
    worker.turn = 1;
    (worker, received, sent)
}

fn events(received: &async_channel::Receiver<Event>) -> Vec<EventKind> {
    std::iter::from_fn(|| received.try_recv().ok().map(|event| event.kind)).collect()
}

fn methods(sent: &Sent) -> Vec<&'static str> {
    sent.lock()
        .unwrap()
        .drain(..)
        .map(|outgoing| match outgoing {
            Outgoing::Initialize(_) => "initialize",
            Outgoing::New(_) => "session/new",
            Outgoing::Load(_) => "session/load",
            Outgoing::Resume(_) => "session/resume",
            Outgoing::Fork(_) => "session/fork",
            Outgoing::SetConfig(_) => "session/set_config_option",
            Outgoing::SetMode(_) => "session/set_mode",
            Outgoing::Prompt(_) => "session/prompt",
            Outgoing::Steer(_) => "_session/steering",
            Outgoing::Close(_) => "session/close",
            Outgoing::Authenticate(_) => "authenticate",
            Outgoing::Logout(_) => "logout",
        })
        .collect()
}

fn options(value: Value) -> Vec<wire::SessionConfigOption> {
    serde_json::from_value(value).expect("config options")
}

fn turn(retries: u32) -> Turn {
    let mut turn = Turn::new(vec![Part::Text("original user request".into())], retries);
    turn.step = Step::Prompting(1);
    turn
}

fn error(code: i32, message: &str) -> sdk::Error {
    sdk::Error::new(code, message)
}

#[test]
fn forks_use_the_native_fork_and_fall_back_to_the_text_copy() {
    for native_works in [true, false] {
        let (mut worker, received, sent) = worker();
        worker.session = AgentSession::New;
        worker.set_setup(Setup::Initialized);
        worker.config.selections = Selections::default();
        worker.features.as_mut().unwrap().fork = true;
        worker.command(Command::Fork {
            session: Some("source".into()),
            context: "user: one".into(),
        });
        worker.active = Some(Turn::new(vec![Part::Text("two".into())], 0));
        worker.setup_session();
        let id = worker.next_request;
        if native_works {
            worker.reply(
                id,
                Ok(Reply::Session(SessionReply {
                    session_id: Some("forked".into()),
                    ..Default::default()
                })),
            );
        } else {
            worker.reply(id, Err(error(-32601, "no")));
            let id = worker.next_request;
            worker.reply(
                id,
                Ok(Reply::Session(SessionReply {
                    session_id: Some("new".into()),
                    ..Default::default()
                })),
            );
        }
        let prompt = text_of(&worker.active.as_ref().unwrap().prompt);
        let copied = events(&received)
            .iter()
            .any(|event| matches!(event, EventKind::TextCopy));
        if native_works {
            assert_eq!(methods(&sent), ["session/fork", "session/prompt"]);
            assert_eq!(prompt, "two");
            assert!(!copied);
        } else {
            assert_eq!(
                methods(&sent),
                ["session/fork", "session/new", "session/prompt"]
            );
            assert!(prompt.contains("user: one") && prompt.ends_with("two"));
            assert!(copied);
        }
        assert!(worker.fork.is_none());
    }
}

#[test]
fn effort_offered_only_after_the_model_is_set_is_still_applied() {
    let (mut worker, received, sent) = worker();
    worker.set_setup(Setup::Configuring(0));
    worker.config.selections.model = "gpt-6-astra".into();
    worker.raw_options = options(json!([{"id":"model","name":"Model","category":"model",
        "type":"select","currentValue":"gpt-6-astra","options":[{"value":"gpt-6-astra","name":"A"}]}]));
    worker.refresh_options();
    worker.configure_next();
    let first = worker.next_request;
    worker.reply(
        first,
        Ok(Reply::Options(options(json!([
            {"id":"model","name":"Model","category":"model","type":"select","currentValue":"gpt-6-astra",
             "options":[{"value":"gpt-6-astra","name":"A"}]},
            {"id":"reasoning_effort","name":"Effort","category":"thought_level","type":"select",
             "currentValue":"medium","options":[{"value":"medium","name":"M"},{"value":"high","name":"H"}]}
        ])))),
    );
    let requests = std::mem::take(&mut *sent.lock().unwrap());
    assert_eq!(requests.len(), 2);
    let Outgoing::SetConfig(effort) = &requests[1] else {
        panic!("effort request missing");
    };
    assert_eq!(effort.config_id.0.as_ref(), "reasoning_effort");
    let second = worker.next_request;
    worker.reply(second, Ok(Reply::Options(Vec::new())));
    assert_eq!(worker.setup(), Some(Setup::Ready));
    assert!(
        events(&received)
            .iter()
            .any(|event| matches!(event, EventKind::Options(options) if options.len() == 2))
    );
}

#[test]
fn switching_while_idle_sets_the_option_and_while_stopped_waits_for_setup() {
    let (mut worker, _, sent) = worker();
    worker.raw_options = options(json!([{"id":"thinking","name":"Thinking",
        "category":"thought_level","type":"select","currentValue":"high",
        "options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]}]));
    worker.refresh_options();
    worker.command(Command::SetOption {
        category: Category::Effort,
        id: String::new(),
        value: "low".into(),
    });
    assert_eq!(worker.config.selections.effort, "low");
    assert_eq!(methods(&sent), ["session/set_config_option"]);
    worker.connection = Connection::Down;
    worker.command(Command::SetOption {
        category: Category::Model,
        id: String::new(),
        value: "xai/grok".into(),
    });
    assert_eq!(worker.config.selections.model, "xai/grok");
    assert_eq!(methods(&sent), [] as [&str; 0]);
}

#[test]
fn session_modes_hide_the_profiles_plan_modes_and_switch_by_set_mode() {
    let (mut worker, _, sent) = worker();
    worker.profile = Some(&profiles::CLAUDE);
    worker.modes = Some(
        serde_json::from_value(json!({"currentModeId":"default","availableModes":[
            {"id":"default","name":"Default"},
            {"id":"plan","name":"Plan"},
            {"id":"acceptEdits","name":"Accept edits","description":"Theirs"}
        ]}))
        .unwrap(),
    );
    worker.refresh_options();
    let mode = adeline_core::conversation::option(&worker.options, Category::Mode).unwrap();
    let values: Vec<_> = mode.choices().iter().map(|c| c.value.as_str()).collect();
    assert_eq!(values, ["default", "acceptEdits"]);
    assert_eq!(
        mode.choices()[0].description,
        "Asks before editing files or running commands."
    );
    assert_eq!(mode.choices()[1].description, "Theirs");
    worker.command(Command::SetOption {
        category: Category::Mode,
        id: String::new(),
        value: "acceptEdits".into(),
    });
    assert_eq!(methods(&sent), ["session/set_mode"]);
    let mode = adeline_core::conversation::option(&worker.options, Category::Mode).unwrap();
    assert_eq!(mode.current(), "acceptEdits");
}

#[test]
fn cancel_discards_pending_retry_and_permission() {
    let (mut worker, received, _) = worker();
    let mut pending = turn(5);
    pending.step = Step::Backoff(Instant::now() + Duration::from_secs(30));
    worker.active = Some(pending);
    worker.permissions.insert(
        7,
        PendingPermission {
            turn: 1,
            options: Vec::new(),
            responder: None,
        },
    );
    worker.cancel();
    assert!(worker.active.is_none());
    assert!(worker.permissions.is_empty());
    assert!(matches!(events(&received)[..], [EventKind::Stopped]));
}

#[test]
fn denied_permission_settles_without_retry_even_when_retries_remain() {
    let (mut worker, received, _) = worker();
    worker.active = Some(turn(5));
    worker.permissions.insert(
        7,
        PendingPermission {
            turn: 1,
            options: vec![PermissionOption {
                id: "deny-once".into(),
                name: "Deny once".into(),
                kind: PermissionKind::RejectOnce,
            }],
            responder: None,
        },
    );
    worker.permission(7, "deny-once");
    assert!(worker.active.as_ref().unwrap().denied);
    worker.prompt_result(1, wire::StopReason::EndTurn);
    assert!(worker.active.is_none());
    assert!(matches!(
        events(&received)[..],
        [EventKind::Error {
            kind: FailureKind::Denied,
            ..
        }]
    ));
}

#[test]
fn error_looking_reply_is_reported_without_retry() {
    let (mut worker, received, _) = worker();
    let mut active = turn(5);
    active.observed_text = "Error: Provider timeout".into();
    worker.active = Some(active);
    worker.prompt_result(1, wire::StopReason::EndTurn);
    assert!(worker.active.is_none());
    assert!(matches!(
        events(&received)[..],
        [EventKind::Error {
            kind: FailureKind::Temporary,
            ..
        }]
    ));
}

#[test]
fn temporary_failure_obeys_retry_limit_and_preserves_original_until_work() {
    let (mut worker, received, _) = worker();
    worker.connection = Connection::Down;
    worker.active = Some(turn(2));
    for (expected, prompt) in [(1, "original user request"), (2, CONTINUE_TURN)] {
        if expected == 2 {
            worker.active.as_mut().unwrap().step = Step::Prompting(1);
            worker.update(
                serde_json::from_value(json!({"sessionId":"session-1","update":{
                    "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}))
                .unwrap(),
            );
            events(&received);
        }
        worker.fail("Provider timed out".into(), FailureKind::Temporary);
        let active = worker.active.as_ref().unwrap();
        assert_eq!(active.attempt, expected);
        assert!(matches!(active.step, Step::Backoff(_)));
        assert!(
            matches!(events(&received)[..], [EventKind::Retrying { attempt, .. }] if attempt == expected)
        );
        worker.exit = Exit::Closing;
        worker.retry_now();
        worker.exit = Exit::Running;
        assert_eq!(text_of(&worker.active.as_ref().unwrap().prompt), prompt);
    }
    worker.fail("Provider timed out".into(), FailureKind::Temporary);
    assert!(worker.active.is_none());
    assert!(matches!(
        events(&received)[..],
        [EventKind::Error {
            kind: FailureKind::Temporary,
            ..
        }]
    ));
}

#[test]
fn changing_retries_affects_the_running_turn() {
    let (mut worker, received, _) = worker();
    worker.active = Some(turn(0));
    worker.command(Command::SetRetries(2));
    worker.fail("Provider timed out".into(), FailureKind::Temporary);
    assert!(matches!(
        events(&received)[..],
        [EventKind::Retrying {
            attempt: 1,
            limit: 2,
            ..
        }]
    ));
}

#[test]
fn unavailable_saved_model_fails_before_prompt() {
    let (mut worker, received, sent) = worker();
    worker.set_setup(Setup::Configuring(0));
    worker.active = Some(turn(0));
    worker.raw_options = options(json!([{"id":"model","name":"Model","category":"model",
        "type":"select","currentValue":"other/model","options":[{"value":"other/model","name":"Other"}]}]));
    worker.refresh_options();
    events(&received);
    worker.send_prompt();
    assert_eq!(methods(&sent), [] as [&str; 0]);
    worker.configure_next();
    assert!(worker.active.is_none());
    assert!(matches!(
        events(&received)[..],
        [EventKind::Error {
            kind: FailureKind::Configuration,
            ..
        }]
    ));
}

#[test]
fn missing_auth_during_setup_needs_login_without_retry() {
    let (mut worker, received, _) = worker();
    worker.pending.insert(1, Request::Setup);
    worker.active = Some(turn(5));
    worker.reply(1, Err(error(-32000, "Authentication required")));
    assert!(!matches!(worker.session, AgentSession::Unrestorable(_)));
    assert!(worker.active.is_none());
    assert!(matches!(&*events(&received), [EventKind::Error {
        kind: FailureKind::Authentication, message
    }] if message.contains("Log in")));
}

#[test]
fn a_profile_turn_end_signal_ends_the_turn_and_its_late_answer_is_ignored() {
    static SIGNALLING: Profile = Profile {
        turn_end: &["turnEnded"],
        ..profiles::OMP
    };
    let (mut worker, received, _) = worker();
    worker.profile = Some(&SIGNALLING);
    worker.active = Some(turn(0));
    let mut notification: wire::SessionNotification = serde_json::from_value(json!({
        "sessionId":"session-1",
        "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}},
    }))
    .unwrap();
    let mut meta = wire::Meta::new();
    meta.insert("turnEnded".into(), Value::Bool(true));
    notification.meta = Some(meta);
    worker.update(notification);
    assert!(worker.active.is_none());
    assert!(events(&received).iter().any(|event| matches!(
        event,
        EventKind::Finished {
            stop_reason: StopReason::Signal
        }
    )));
    worker.active = Some(Turn::new(vec![Part::Text("next".into())], 0));
    worker.active.as_mut().unwrap().step = Step::Prompting(2);
    worker.prompt_result(1, wire::StopReason::EndTurn);
    assert!(
        worker.active.is_some(),
        "an old turn's answer ended the new turn"
    );
}

#[test]
fn text_for_another_session_never_reaches_the_conversation() {
    let (mut worker, received, _) = worker();
    worker.active = Some(turn(0));
    for session in ["not-session-1", "session-1"] {
        worker.update(
            serde_json::from_value(json!({"sessionId":session,"update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":session}}}))
            .unwrap(),
        );
    }
    let texts: Vec<_> = events(&received)
        .into_iter()
        .filter_map(|kind| match kind {
            EventKind::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["session-1"]);
}

#[test]
fn failure_classification_avoids_retrying_auth_and_configuration() {
    assert_eq!(
        classify_error("Missing API key; run omp login", None),
        FailureKind::Authentication
    );
    assert_eq!(
        classify_error("anything", Some(-32000)),
        FailureKind::Authentication
    );
    assert_eq!(
        classify_error("Unknown argument --append-system-prompt", None),
        FailureKind::Configuration
    );
    assert_eq!(
        classify_error("Permission denied by user", None),
        FailureKind::Denied
    );
    assert_eq!(
        classify_error("Provider timeout", None),
        FailureKind::Temporary
    );
    for text in [
        "AuthenticationError: invalid x-api-key",
        "HTTP 401 from provider",
        "Not logged in. Run /login",
        "Unauthorized",
    ] {
        assert_eq!(
            classify_error(text, None),
            FailureKind::Authentication,
            "{text}"
        );
    }
    for text in [
        "Cannot find module /app/lib/auth.js",
        "OAuth2 client crashed",
        "The author field is missing",
        "Agent closed protocol output. Agent exited: exit code: 4010.",
    ] {
        assert_eq!(classify_error(text, None), FailureKind::Temporary, "{text}");
    }
    assert!(looks_like_agent_error("Error: Provider timeout"));
    assert!(!looks_like_agent_error("I can explain a provider timeout."));
}

#[test]
fn a_steer_still_waiting_when_the_agent_goes_is_reported_undelivered() {
    for force in [false, true] {
        let (mut worker, received, sent) = worker();
        worker.features.as_mut().unwrap().steering = true;
        worker.active = Some(turn(0));
        worker.command(Command::Steer {
            prompt: vec![Part::Text("also this".into())],
        });
        assert_eq!(methods(&sent), ["_session/steering"]);
        if force {
            worker.command(Command::ForceStop);
        } else {
            worker.lost("Agent closed protocol output.".into());
        }
        assert!(
            events(&received)
                .iter()
                .any(|kind| matches!(kind, EventKind::Steered { delivered: false })),
            "force: {force}"
        );
    }
}

fn prompt(text: &str) -> Command {
    Command::Prompt {
        prompt: vec![Part::Text(text.into())],
        retries: 0,
    }
}

#[test]
fn a_failed_replacement_keeps_the_next_prompt_and_adds_the_saved_context() {
    let (mut worker, received, sent) = worker();
    worker.config.selections = Selections::default();
    worker.features.as_mut().unwrap().load = true;
    worker.set_setup(Setup::Initialized);
    worker.command(prompt("first"));
    worker.reply(worker.next_request, Err(error(-32603, "Session not found")));
    assert!(matches!(worker.active.as_ref().unwrap().step, Step::Parked));
    worker.command(Command::ReplaceSession {
        context: "user: first".into(),
    });
    worker.reply(
        worker.next_request,
        Err(error(-32602, "bad session params")),
    );
    assert!(worker.active.is_none());
    worker.command(prompt("second"));
    worker.reply(
        worker.next_request,
        Ok(Reply::Session(SessionReply {
            session_id: Some("s2".into()),
            ..Default::default()
        })),
    );
    assert_eq!(
        methods(&sent),
        [
            "session/load",
            "session/new",
            "session/new",
            "session/prompt"
        ]
    );
    let prompt = text_of(&worker.active.as_ref().unwrap().prompt);
    assert!(prompt.contains("user: first") && prompt.ends_with("second"));
    assert!(events(&received).iter().any(|event| matches!(event,
        EventKind::Session { session_id, replaced: true } if session_id == "s2")));
}

#[test]
fn a_prompt_sets_up_the_session_while_another_request_is_in_flight() {
    let (mut worker, _, sent) = worker();
    worker.features.as_mut().unwrap().load = true;
    worker.set_setup(Setup::Initialized);
    worker.pending.insert(9, Request::Steer);
    worker.command(prompt("hello"));
    assert_eq!(methods(&sent), ["session/load"]);
}

#[test]
fn a_failed_force_stop_drops_the_link_so_the_agent_can_exit() {
    let (mut worker, received, sent) = worker();
    worker.command(Command::ForceStop);
    worker.killed(Err(std::io::Error::other("Access is denied.")));
    assert!(events(&received).iter().any(|event| matches!(event,
        EventKind::Error { message, .. } if message.starts_with("Force stopping agent failed"))));
    assert_eq!(Arc::strong_count(&sent), 1, "the agent still has its link");
    assert_eq!(worker.exit, Exit::Closing);
}

#[test]
fn claude_gets_instructions_in_session_meta_and_codex_gets_none() {
    let (mut worker, _, _) = worker();
    worker.profile = Some(&profiles::CLAUDE);
    worker.config.system_instructions = "Be brief.".into();
    assert!(worker.session_meta().unwrap()["systemPrompt"]["append"].is_string());
    worker.config.instructions_mode = InstructionsMode::Overwrite;
    assert!(worker.session_meta().unwrap()["systemPrompt"].is_string());
    worker.profile = Some(&profiles::CODEX);
    assert!(worker.session_meta().is_none());
}

#[test]
fn files_are_embedded_or_linked_and_images_need_support() {
    let (mut worker, _, _) = worker();
    let file = Attachment {
        name: "notes.txt".into(),
        mime: "text/plain".into(),
        size: 5,
        data: adeline_core::conversation::base64(b"hello"),
        path: None,
    };
    let image = Attachment {
        name: "shot.png".into(),
        mime: "image/png".into(),
        size: 3,
        data: adeline_core::conversation::base64(b"png"),
        path: None,
    };
    assert!(
        worker
            .content(&[Part::File(image.clone())])
            .unwrap_err()
            .to_string()
            .contains("can't receive images")
    );
    let linked = worker.content(&[Part::File(file.clone())]).unwrap();
    assert!(
        matches!(&linked[0], wire::ContentBlock::ResourceLink(link) if link.name == "notes.txt")
    );
    let features = worker.features.as_mut().unwrap();
    features.images = true;
    features.embedded_files = true;
    let blocks = worker
        .content(&[Part::File(image), Part::File(file)])
        .unwrap();
    assert!(
        matches!(&blocks[0], wire::ContentBlock::Image(image) if image.mime_type == "image/png")
    );
    assert!(matches!(&blocks[1], wire::ContentBlock::Resource(_)));
    let empty = Attachment {
        name: "empty.txt".into(),
        mime: "text/plain".into(),
        ..Attachment::default()
    };
    worker.content(&[Part::File(empty)]).unwrap();
    let copies = worker.attachments.get().unwrap().path().to_owned();
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 1);
    drop(worker);
    assert!(!copies.exists());
}

fn connected() -> (
    Worker,
    async_channel::Receiver<Event>,
    UnboundedReceiver<String>,
    UnboundedSender<String>,
) {
    let (events, received) = async_channel::unbounded();
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut worker = Worker::new("c".into(), config(), None, events, sender, receiver);
    worker.config.selections = Selections::default();
    let (to_agent, from_worker) = mpsc::unbounded_channel::<String>();
    let (to_worker, from_agent) = mpsc::unbounded_channel::<String>();
    let outgoing = futures::sink::unfold(to_agent, |to_agent, line: String| async move {
        let _ = to_agent.send(line);
        Ok::<_, std::io::Error>(to_agent)
    });
    let incoming = futures::stream::unfold(from_agent, |mut from_agent| async move {
        from_agent.recv().await.map(|line| (Ok(line), from_agent))
    });
    worker.epoch = 1;
    worker.connect_lines(outgoing, incoming);
    worker.connection = Connection::Connecting;
    (worker, received, from_worker, to_worker)
}

async fn next_request(lines: &mut UnboundedReceiver<String>) -> (Value, Value) {
    loop {
        let line = tokio::time::timeout(Duration::from_secs(10), lines.recv())
            .await
            .expect("worker sent nothing")
            .expect("worker closed");
        let message: Value = serde_json::from_str(&line).unwrap();
        if message.get("method").is_some() || message.get("result").is_some() {
            return (message["id"].clone(), message);
        }
    }
}

fn answer(to: &UnboundedSender<String>, id: &Value, result: &Value) {
    to.send(json!({"jsonrpc":"2.0","id":id,"result":result}).to_string())
        .unwrap();
}

async fn wait_for(
    received: &async_channel::Receiver<Event>,
    seen: &mut Vec<EventKind>,
    found: impl Fn(&EventKind) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let kind = received.recv().await.unwrap().kind;
            let done = found(&kind);
            seen.push(kind);
            if done {
                break;
            }
        }
    })
    .await
    .expect("event never came");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_noisy_agent_with_string_ids_and_unknown_updates_keeps_working() {
    let (worker, received, mut from_worker, to_worker) = connected();
    let commands = worker.sender.clone();
    tokio::spawn(worker.run());
    commands
        .send(Input::Command(Command::Prompt {
            prompt: vec![Part::Text("hi".into())],
            retries: 0,
        }))
        .unwrap();
    to_worker.send("not json at all".into()).unwrap();
    let (id, message) = next_request(&mut from_worker).await;
    assert_eq!(message["method"], "initialize");
    assert_eq!(message["params"]["protocolVersion"], 1);
    answer(
        &to_worker,
        &id,
        &json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}),
    );
    let (id, message) = next_request(&mut from_worker).await;
    assert_eq!(message["method"], "session/new");
    answer(&to_worker, &id, &json!({"sessionId":"s1"}));
    let (prompt_id, message) = next_request(&mut from_worker).await;
    assert_eq!(message["method"], "session/prompt");
    to_worker
        .send(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1",
            "update":{"sessionUpdate":"brand_new_thing","stuff":1}}})
            .to_string(),
        )
        .unwrap();
    to_worker
        .send(
            json!({"jsonrpc":"2.0","id":"perm-1","method":"session/request_permission","params":{
            "sessionId":"s1","toolCall":{"toolCallId":"t1","title":"Edit a file"},
            "options":[{"optionId":"yes","name":"Allow","kind":"allow_once"},
                       {"optionId":"never","name":"Never","kind":"reject_always"}]}})
            .to_string(),
        )
        .unwrap();
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Permission { .. })
    })
    .await;
    let Some(EventKind::Permission {
        request_id,
        options,
        ..
    }) = seen.last().cloned()
    else {
        unreachable!()
    };
    assert_eq!(options.len(), 1, "reject always is hidden");
    commands
        .send(Input::Command(Command::Permission {
            request_id,
            option_id: "yes".into(),
        }))
        .unwrap();
    let (id, message) = next_request(&mut from_worker).await;
    assert_eq!(id, "perm-1");
    assert_eq!(message["result"]["outcome"]["optionId"], "yes");
    answer(&to_worker, &prompt_id, &json!({"stopReason":"end_turn"}));
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Finished { .. })
    })
    .await;
    let notes: Vec<_> = seen
        .iter()
        .filter_map(|kind| match kind {
            EventKind::Traffic(entry) => Some(entry.note),
            _ => None,
        })
        .collect();
    assert!(notes.contains(&TrafficNote::NotJson));
    assert!(notes.contains(&TrafficNote::Unknown));
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_is_read_from_meta_and_session_state_is_reported_outside_a_turn() {
    let (worker, received, mut from_worker, to_worker) = connected();
    let commands = worker.sender.clone();
    tokio::spawn(worker.run());
    commands.send(Input::Command(Command::Probe)).unwrap();
    let (id, _) = next_request(&mut from_worker).await;
    answer(
        &to_worker,
        &id,
        &json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[],
        "_meta":{"steering":{"supported":true}}}),
    );
    let (id, _) = next_request(&mut from_worker).await;
    answer(&to_worker, &id, &json!({"sessionId":"s1"}));
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Probed)
    })
    .await;
    to_worker
        .send(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1",
            "update":{"sessionUpdate":"session_info_update","title":"Fix the parser"}}})
            .to_string(),
        )
        .unwrap();
    wait_for(
        &received,
        &mut seen,
        |kind| matches!(kind, EventKind::Title(title) if title == "Fix the parser"),
    )
    .await;
    assert!(seen.iter().any(|kind| matches!(kind,
        EventKind::Agent { features, .. } if features.steering)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_gets_mcp_secrets_that_traffic_hides() {
    use adeline_core::conversation::{McpServer, McpTransport};
    let (mut worker, received, mut from_worker, to_worker) = connected();
    worker.config.mcp_servers = vec![
        McpServer {
            name: "tools".into(),
            transport: McpTransport::Stdio {
                command: "tools".into(),
                arguments: Vec::new(),
                environment: vec![("API_KEY".into(), "env-secret".into())],
            },
        },
        McpServer {
            name: "web".into(),
            transport: McpTransport::Http {
                url: "https://example.com/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer header-secret".into())],
            },
        },
    ];
    let commands = worker.sender.clone();
    tokio::spawn(worker.run());
    commands.send(Input::Command(Command::Probe)).unwrap();
    let (id, _) = next_request(&mut from_worker).await;
    answer(
        &to_worker,
        &id,
        &json!({"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}},
        "authMethods":[]}),
    );
    let (id, message) = next_request(&mut from_worker).await;
    let servers = message["params"]["mcpServers"].to_string();
    assert!(
        servers.contains("env-secret") && servers.contains("header-secret"),
        "{servers}"
    );
    answer(&to_worker, &id, &json!({"sessionId":"s1"}));
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Probed)
    })
    .await;
    let traffic: Vec<&str> = seen
        .iter()
        .filter_map(|kind| match kind {
            EventKind::Traffic(entry) => Some(entry.text.as_str()),
            _ => None,
        })
        .collect();
    let setup = traffic
        .iter()
        .find(|text| text.contains("session/new"))
        .expect("session/new in traffic");
    assert!(
        setup.contains("API_KEY") && setup.contains("Authorization"),
        "{setup}"
    );
    assert!(
        !traffic.iter().any(|text| text.contains("secret")),
        "{traffic:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_on_another_protocol_version_gets_a_version_error() {
    let (worker, received, mut from_worker, to_worker) = connected();
    let commands = worker.sender.clone();
    tokio::spawn(worker.run());
    commands.send(Input::Command(Command::Probe)).unwrap();
    let (id, _) = next_request(&mut from_worker).await;
    answer(
        &to_worker,
        &id,
        &json!({"protocolVersion":2,"agentCapabilities":{},"authMethods":[]}),
    );
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Error { .. })
    })
    .await;
    assert!(matches!(seen.last(), Some(EventKind::Error {
        kind: FailureKind::Version, message
    }) if message.contains("Adeline supports version 1")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_exits_before_the_handshake_fails_the_turn() {
    let mut config = config();
    config.harness = "Other".into();
    #[cfg(windows)]
    let (command, arguments) = ("cmd.exe", ["/C", "exit 1"]);
    #[cfg(not(windows))]
    let (command, arguments) = ("sh", ["-c", "exit 1"]);
    config.command = command.into();
    config.arguments = arguments.map(Into::into).to_vec();
    let (events, received) = async_channel::unbounded();
    let driver = Driver::spawn("conversation-1".into(), config, None, events);
    driver
        .send(Command::Prompt {
            prompt: vec![Part::Text("hello".into())],
            retries: 0,
        })
        .unwrap();
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Error { .. })
    })
    .await;
    assert!(
        matches!(seen.last(), Some(EventKind::Error { message, .. }) if message.contains("Agent exited")),
        "{seen:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_driver_stops_its_agent() {
    let mut config = config();
    config.harness = "Other".into();
    #[cfg(windows)]
    let (command, arguments) = ("cmd.exe", ["/C", "more > nul"]);
    #[cfg(not(windows))]
    let (command, arguments) = ("sh", ["-c", "cat > /dev/null"]);
    config.command = command.into();
    config.arguments = arguments.map(Into::into).to_vec();
    let (events, received) = async_channel::unbounded();
    let driver = Driver::spawn("probe".into(), config, None, events);
    driver.send(Command::Probe).unwrap();
    let mut seen = Vec::new();
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::Traffic(entry) if matches!(entry.direction, Direction::ToAgent))
    })
    .await;
    drop(driver);
    wait_for(&received, &mut seen, |kind| {
        matches!(kind, EventKind::ShutdownComplete)
    })
    .await;
}

#[test]
fn a_broken_pipe_counts_as_the_agent_closing() {
    #[cfg(unix)]
    let code = 32;
    #[cfg(windows)]
    let code = 232;
    let os = std::io::Error::from_raw_os_error(code);
    assert!(broken_pipe(&sdk::Error::into_internal_error(os)));
    let other = std::io::Error::from_raw_os_error(2);
    assert!(!broken_pipe(&sdk::Error::into_internal_error(other)));
}

#[test]
fn a_late_error_to_an_old_prompt_leaves_the_next_turn_running() {
    let (mut worker, received, _) = worker();
    worker.pending.insert(1, Request::Prompt);
    worker.active = Some(Turn::new(vec![Part::Text("next".into())], 0));
    worker.active.as_mut().unwrap().step = Step::Prompting(2);
    worker.reply(1, Err(error(-32603, "too late")));
    assert!(
        worker.active.is_some(),
        "an old turn's error ended the new turn"
    );
    assert!(events(&received).is_empty());
}

#[test]
fn a_timed_request_keeps_its_deadline_when_a_later_one_is_answered() {
    let (mut worker, received, _) = worker();
    let logout = || Outgoing::Logout(wire::LogoutRequest::new());
    let first = worker.request(logout(), Request::Logout).unwrap();
    let second = worker.request(logout(), Request::Logout).unwrap();
    worker.reply(second, Ok(Reply::Empty));
    events(&received);
    worker.handshake[0].2 = Instant::now();
    worker.tick();
    assert!(!worker.pending.contains_key(&first));
    assert!(
        matches!(&*events(&received), [EventKind::Error { message, .. }, ..]
        if message.contains("did not respond to ACP Logout"))
    );
}
