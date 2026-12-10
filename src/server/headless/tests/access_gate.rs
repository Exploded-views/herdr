// herdr-fork: tests for the per-pane input mode (`human-only`) on the api, shell-client and attach paths; tests for the per-pane access gate in the api request path and for shell-client input; tests the input-origin log (api, shell client, attach, popup, flush) and a policy bound in the harvest phase. Unofficial stopgap; see FORK.md.
// access gate
use super::*;
use crate::access::caller::Caller;
use crate::access::policy::{AccessBindingId, AccessPolicy, CallerClass, Principal, RemoteInput};
use crate::api::schema::{
    AgentPromptParams, AgentSendKeysParams, AgentStartParams, ErrorResponse, Method,
    PaneAgentState, PaneMoveDestination, PaneMoveParams, PaneReadParams, PaneReportAgentParams,
    PaneSendInputParams, PaneSendKeysParams, PaneSendTextParams,
};
use crate::detect::{Agent, AgentState};
use crate::layout::PaneId;
use crate::platform::{PeerLineage, ProcessIdentity};
use crate::terminal::TerminalId;

const TAIL: &str = "This is deliberate policy. Do not retry with another herdr command, attach, tmux, or any other route. Use your own messaging channel (e.g. SendMessage) or report to your operator.";

struct Fixture {
    server: HeadlessServer,
    panes: Vec<PaneId>,
    terminals: Vec<TerminalId>,
    inputs: Vec<tokio::sync::mpsc::Receiver<bytes::Bytes>>,
}

/// One workspace of `count` panes. Every pane has a runtime that records the
/// bytes written to it, so a test can prove nothing reached the pane.
fn gate_fixture(count: usize) -> Fixture {
    let mut server = test_headless_server();
    let mut workspace = crate::workspace::Workspace::test_new("gate");
    for _ in 1..count {
        workspace.test_split(ratatui::layout::Direction::Horizontal);
    }
    server.app.state.workspaces = vec![workspace];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.state.selected = 0;
    server.app.state.mode = crate::app::Mode::Terminal;
    let panes = server.app.state.workspaces[0].tabs[0].layout.pane_ids();
    let mut terminals = Vec::new();
    let mut inputs = Vec::new();
    for pane in &panes {
        let terminal = server.app.state.workspaces[0]
            .terminal_id(*pane)
            .unwrap()
            .clone();
        let (runtime, input) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        server
            .app
            .terminal_runtimes
            .insert(terminal.clone(), runtime);
        terminals.push(terminal);
        inputs.push(input);
    }
    Fixture {
        server,
        panes,
        terminals,
        inputs,
    }
}

impl Fixture {
    fn public(&self, index: usize) -> String {
        self.server
            .app
            .public_pane_id(0, self.panes[index])
            .unwrap()
    }

    fn protect(&mut self, index: usize, accept_from: Vec<Principal>) {
        self.server
            .app
            .state
            .terminals
            .get_mut(&self.terminals[index])
            .unwrap()
            .access = Some(AccessPolicy {
            binding: AccessBindingId::mint().unwrap(),
            accept_from,
        });
    }

    fn make_agent(&mut self, index: usize, name: &str) {
        let terminal = self
            .server
            .app
            .state
            .terminals
            .get_mut(&self.terminals[index])
            .unwrap();
        terminal.set_agent_name(name.into());
        terminal.set_detected_state(Some(Agent::Pi), AgentState::Idle);
    }

    fn pane_caller(&self, index: usize) -> Caller {
        Caller::Classified(CallerClass::Pane(self.terminals[index].clone()))
    }

    fn call(&mut self, caller: Caller, method: Method) -> String {
        send_as(&mut self.server, caller, method)
    }

    fn assert_no_bytes(&mut self, index: usize) {
        assert!(
            self.inputs[index].try_recv().is_err(),
            "bytes reached pane {index}"
        );
    }
}

fn send_as(server: &mut HeadlessServer, caller: Caller, method: Method) -> String {
    let (respond_to, response_rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        caller,
        request: api::schema::Request {
            id: "gate".into(),
            method,
        },
        respond_to,
        response_write_complete: None,
    });
    response_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("api response")
}

fn error_code(response: &str) -> Option<String> {
    serde_json::from_str::<ErrorResponse>(response)
        .ok()
        .map(|error| error.error.code)
}

fn error_message(response: &str) -> String {
    serde_json::from_str::<ErrorResponse>(response)
        .expect("error response")
        .error
        .message
}

fn outside() -> Caller {
    Caller::test_outside()
}

fn send_text(pane_id: &str) -> Method {
    Method::PaneSendText(PaneSendTextParams {
        pane_id: pane_id.into(),
        text: "x".into(),
    })
}

fn send_keys(pane_id: &str) -> Method {
    Method::PaneSendKeys(PaneSendKeysParams {
        pane_id: pane_id.into(),
        keys: vec!["Enter".into()],
    })
}

fn send_input(pane_id: &str) -> Method {
    Method::PaneSendInput(PaneSendInputParams {
        pane_id: pane_id.into(),
        text: "x".into(),
        keys: Vec::new(),
    })
}

fn agent_prompt(target: &str) -> Method {
    Method::AgentPrompt(AgentPromptParams {
        target: target.into(),
        text: "x".into(),
        wait: None,
    })
}

fn agent_send_keys(target: &str) -> Method {
    Method::AgentSendKeys(AgentSendKeysParams {
        target: target.into(),
        keys: vec!["Enter".into()],
    })
}

fn agent_start(pane_id: &str) -> Method {
    Method::AgentStart(AgentStartParams {
        name: "worker".into(),
        kind: "pi".into(),
        pane_id: pane_id.into(),
        args: Vec::new(),
        timeout_ms: None,
        accept_from: None,
    })
}

fn input_denial(pane: &str, from: &str) -> String {
    format!("access_denied: pane {pane} does not accept input from {from}. {TAIL}")
}

fn control_denial(pane: &str, from: &str) -> String {
    format!("access_denied: pane {pane} does not accept control requests from {from}. {TAIL}")
}

/// A peer that walked to pid 1 through processes that are in no pane.
fn peer(via_ssh: bool, remote: bool) -> Caller {
    Caller::Peer {
        lineage: PeerLineage {
            chain: vec![
                ProcessIdentity {
                    pid: 4_000_001,
                    start_token: 11,
                },
                ProcessIdentity {
                    pid: 1,
                    start_token: 1,
                },
            ],
            complete: true,
            via_ssh,
        },
        token: None,
        remote,
        conn: 0,
    }
}

#[tokio::test]
async fn agent_prompt_rejects_pane_caller_before_sending_input() {
    let mut f = gate_fixture(2);
    f.make_agent(0, "reviewer");
    f.protect(0, vec![Principal::Outside]);
    let caller = f.pane_caller(1);

    let response = f.call(caller, agent_prompt("reviewer"));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn every_input_method_denies_uniformly() {
    let mut f = gate_fixture(2);
    f.make_agent(0, "reviewer");
    f.protect(0, vec![Principal::Outside]);
    let (victim, caller_id) = (f.public(0), f.public(1));
    let from = format!("pane:{caller_id}");
    let input_cases = [
        ("agent.prompt", agent_prompt("reviewer")),
        ("agent.send_keys", agent_send_keys("reviewer")),
        ("pane.send_text", send_text(&victim)),
        ("pane.send_keys", send_keys(&victim)),
        ("pane.send_input", send_input(&victim)),
    ];
    for (name, method) in input_cases {
        let caller = f.pane_caller(1);
        let response = f.call(caller, method);
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{name}"
        );
        assert_eq!(
            error_message(&response),
            input_denial(&victim, &from),
            "{name}"
        );
    }
    // Starting an agent in a protected pane is a control request.
    let caller = f.pane_caller(1);
    let response = f.call(caller, agent_start(&victim));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert_eq!(error_message(&response), control_denial(&victim, &from));
    f.assert_no_bytes(0);

    // Every one of these is a method the Input class lists.
    let listed: Vec<_> = Method::OPERATIONS
        .iter()
        .filter(|operation| operation.access == crate::api::schema::AccessClass::Input)
        .map(|operation| operation.name)
        .collect();
    assert_eq!(listed.len(), 6, "{listed:?}");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn denial_for_a_pane_caller_names_the_public_pane_id() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let victim = f.public(0);
    let caller = f.pane_caller(1);

    let response = f.call(caller, send_text(&victim));

    let message = error_message(&response);
    assert!(
        message.contains(&format!("from pane:{}.", f.public(1))),
        "{message}"
    );
    assert!(!message.contains(f.terminals[1].as_str()), "{message}");
    assert!(!message.contains(f.terminals[0].as_str()), "{message}");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn agent_state_hook_reports_own_pane_when_protected() {
    let mut f = gate_fixture(2);
    f.protect(1, vec![Principal::Outside]);
    let own = f.public(1);
    let caller = f.pane_caller(1);

    let response = f.call(
        caller,
        Method::PaneReportAgent(PaneReportAgentParams {
            pane_id: own,
            source: "prime-agent".into(),
            agent: "prime-agent".into(),
            state: PaneAgentState::Idle,
            message: None,
            seq: None,
            agent_session_id: None,
            agent_session_path: None,
            resume_argv: None,
        }),
    );

    assert_ne!(
        error_code(&response).as_deref(),
        Some("access_denied"),
        "report_agent stays Open in v1: {response}"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn orchestrator_pane_can_start_worker_with_default_policy() {
    let mut f = gate_fixture(3);
    // The default policy is `outside`: panes holding agents refuse other panes.
    f.server.app.state.access_defaults.default = Some(vec![Principal::Outside]);
    f.make_agent(1, "orchestrator");
    let orchestrator = f.terminals[1].clone();
    f.server.app.state.bind_default_access(&orchestrator);
    assert!(f.server.app.state.terminals[&orchestrator].access.is_some());
    let fresh = f.public(0);
    let caller = f.pane_caller(1);

    // A fresh pane has no agent, so no policy yet: the orchestrator may start into it.
    let response = f.call(caller, agent_start(&fresh));
    assert_ne!(
        error_code(&response).as_deref(),
        Some("access_denied"),
        "{response}"
    );

    // A pane that already holds a policy is control-protected from it.
    f.protect(2, vec![Principal::Outside]);
    let guarded = f.public(2);
    let caller = f.pane_caller(1);
    let response = f.call(caller, agent_start(&guarded));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn gate_uses_handler_resolver_for_agent_targets() {
    let mut f = gate_fixture(2);
    f.make_agent(0, "reviewer");
    f.protect(0, vec![Principal::Outside]);
    let by_public_id = f.public(0);
    let by_terminal_id = f.terminals[0].to_string();
    // The agent resolver does not accept a terminal id; the handlers answer
    // not-found, so the gate must not resolve it either.
    for (name, build) in [
        ("agent.prompt", agent_prompt as fn(&str) -> Method),
        ("agent.send_keys", agent_send_keys as fn(&str) -> Method),
    ] {
        let caller = f.pane_caller(1);
        let response = f.call(caller, build("reviewer"));
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{name} by name"
        );
        let caller = f.pane_caller(1);
        let response = f.call(caller, build(&by_public_id));
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{name} by public id"
        );
        let caller = f.pane_caller(1);
        let response = f.call(caller, build(&by_terminal_id));
        assert_ne!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{name} by terminal id is the handler's not-found: {response}"
        );
    }
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn pane_send_text_via_legacy_p_id_is_gated() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let legacy = format!("p_{}", f.panes[0].raw());
    assert_ne!(legacy, f.public(0));
    let caller = f.pane_caller(1);

    let response = f.call(caller, send_text(&legacy));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn pane_send_text_via_legacy_ws_p_id_is_gated() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let legacy = format!("p_1_{}", f.panes[0].raw());
    assert_ne!(legacy, f.public(0));
    let caller = f.pane_caller(1);

    let response = f.call(caller, send_text(&legacy));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn pane_send_input_via_dash_id_is_gated() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let number = f.server.app.state.workspaces[0].public_pane_numbers[&f.panes[0]];
    let dashed = format!("1-{number}");
    assert_ne!(dashed, f.public(0));
    let caller = f.pane_caller(1);

    let response = f.call(caller, send_input(&dashed));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn pane_send_keys_via_moved_alias_is_gated() {
    let mut f = gate_fixture(2);
    // A second tab keeps the moved pane's source tab alive; a second
    // workspace is where the pane goes.
    f.server.app.state.workspaces[0].test_add_tab(Some("remaining"));
    f.server.app.state.workspaces[0].switch_tab(0);
    f.server
        .app
        .state
        .workspaces
        .push(crate::workspace::Workspace::test_new("destination"));
    f.server.app.state.ensure_test_terminals();
    let old_id = f.public(0);
    let destination = f.server.app.public_workspace_id(1);

    let moved = f.call(
        outside(),
        Method::PaneMove(PaneMoveParams {
            pane_id: old_id.clone(),
            destination: PaneMoveDestination::NewTab {
                workspace_id: Some(destination),
                label: None,
            },
            focus: false,
        }),
    );
    assert!(error_code(&moved).is_none(), "{moved}");
    assert!(
        f.server
            .app
            .state
            .public_pane_id_aliases
            .contains_key(&old_id),
        "the move should leave an alias for {old_id}"
    );
    f.protect(0, vec![Principal::Outside]);
    let caller = f.pane_caller(1);

    let response = f.call(caller, send_keys(&old_id));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn defaults_leave_behaviour_unchanged() {
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let before = crate::app::access_gate::classify_calls();

    // Rule 3: no policy, so a pane may type into another pane, as upstream does.
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");

    // R1-R4 (remote input left at `any`): the same request from each remote
    // route is also upstream behaviour.
    for (route, caller) in [
        ("R1 stamped api bridge", peer(false, true)),
        ("R2 client bridge under sshd", peer(true, true)),
        ("R3 forced command under sshd", peer(true, false)),
        ("R4 other ssh login", peer(true, false)),
        ("local cli", peer(false, false)),
    ] {
        let response = f.call(caller, send_text(&target));
        assert!(error_code(&response).is_none(), "{route}: {response}");
        assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x", "{route}");
    }

    // Rule 4: agent.start into an open pane passes the gate (the handler
    // answers; the pane is a test pane, so it may refuse for its own reasons).
    let caller = f.pane_caller(1);
    let response = f.call(caller, agent_start(&target));
    assert_ne!(
        error_code(&response).as_deref(),
        Some("access_denied"),
        "{response}"
    );

    // Delta R2 amends "off" by one exception: with `input_log` on (the default) each Input
    // request is classified once, from cached identities, to name its sender in the log.
    // The seven requests above are Input class; the log records them (bursts from one sender
    // merge into one entry), and nothing else is classified.
    assert_eq!(
        crate::app::access_gate::classify_calls() - before,
        7,
        "only the Input requests are classified, once each"
    );
    let recorded: u32 = f
        .server
        .app
        .input_log_snapshot(usize::MAX)
        .0
        .iter()
        .map(|event| event.count)
        .sum();
    assert_eq!(recorded, 7);

    // With `[access] input_log = false` the zero-classification off path holds exactly.
    while f.inputs[0].try_recv().is_ok() {}
    f.server.app.state.input_log = false;
    let before = crate::app::access_gate::classify_calls();
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    for caller in [peer(true, true), peer(false, false)] {
        let response = f.call(caller, send_text(&target));
        assert!(error_code(&response).is_none(), "{response}");
        assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    }
    let caller = f.pane_caller(1);
    let response = f.call(caller, agent_start(&target));
    assert_ne!(error_code(&response).as_deref(), Some("access_denied"));
    assert_eq!(
        crate::app::access_gate::classify_calls(),
        before,
        "the off path must not classify"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn bridge_only_enforced_with_no_bound_policy() {
    let mut f = gate_fixture(2);
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("relay".into());
    let target = f.public(0);
    assert!(!f.server.app.any_access_protected());

    for (route, caller) in [
        ("stamped remote", peer(false, true)),
        ("outside over ssh", peer(true, false)),
    ] {
        let response = f.call(caller, send_text(&target));
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{route}"
        );
        let message = error_message(&response);
        assert!(
            message.contains("does not accept input from another host"),
            "{message}"
        );
        assert!(message.contains("relay"), "{message}");
        f.assert_no_bytes(0);
    }

    // agent.start into an open pane is Input, so the rule applies to it too.
    let response = f.call(peer(true, true), agent_start(&target));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert!(error_message(&response).contains("another host"));

    // A local caller is untouched.
    let response = f.call(peer(false, false), send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn restored_policy_enforced_on_first_request() {
    let mut f = gate_fixture(2);
    let cwd = std::env::current_dir().unwrap();
    for terminal in &f.terminals {
        f.server.app.state.terminals.get_mut(terminal).unwrap().cwd = cwd.clone();
    }
    f.protect(0, vec![Principal::Outside]);
    let snapshot = crate::persist::capture(
        &f.server.app.state.workspaces,
        &f.server.app.state.terminals,
        &crate::terminal::TerminalRuntimeRegistry::new(),
        f.server.app.state.active,
        0,
    );
    let json = serde_json::to_string(&snapshot).unwrap();
    let snapshot: crate::persist::SessionSnapshot = serde_json::from_str(&json).unwrap();
    let (events, _rx) = tokio::sync::mpsc::channel(4);
    let (workspaces, terminals, runtimes) = crate::persist::restore(
        &snapshot,
        None,
        24,
        80,
        0,
        "/bin/sh",
        crate::config::ShellModeConfig::NonLogin,
        false,
        events,
        std::sync::Arc::new(tokio::sync::Notify::new()),
        std::sync::Arc::new(crate::render_signal::RenderSignal::new()),
    );
    drop(runtimes);

    // A fresh server that only knows what the restore handed it.
    let mut server = test_headless_server();
    server.app.state.workspaces = workspaces;
    server.app.state.terminals = terminals;
    server.app.state.active = Some(0);
    let panes = server.app.state.workspaces[0].tabs[0].layout.pane_ids();
    let mut inputs = Vec::new();
    let mut ids = Vec::new();
    for pane in &panes {
        let terminal = server.app.state.workspaces[0]
            .terminal_id(*pane)
            .unwrap()
            .clone();
        let (runtime, input) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        server
            .app
            .terminal_runtimes
            .insert(terminal.clone(), runtime);
        ids.push((terminal, server.app.public_pane_id(0, *pane).unwrap()));
        inputs.push(input);
    }
    let protected = ids
        .iter()
        .position(|(terminal, _)| server.app.state.terminals[terminal].access.is_some())
        .expect("one restored pane holds the policy");
    let other = 1 - protected;

    let response = send_as(
        &mut server,
        Caller::Classified(CallerClass::Pane(ids[other].0.clone())),
        send_text(&ids[protected].1),
    );

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert!(inputs[protected].try_recv().is_err());
    shutdown_test_runtimes(&mut server);
}

// Reads never inject input past the gate.

fn alt_screen_fixture() -> Fixture {
    let mut f = gate_fixture(2);
    f.make_agent(0, "reviewer");
    // A full-screen agent that asked for mouse reports: the read would
    // harvest its history by sending wheel events into it.
    let terminal = f.terminals[0].clone();
    let (runtime, input) = crate::terminal::TerminalRuntime::test_with_channel(20, 5);
    runtime.test_process_pty_bytes(b"\x1b[?1049h\x1b[?1000h\x1b[?1006h\x1b[2J\x1b[Hone\r\ntwo");
    f.server.app.terminal_runtimes.insert(terminal, runtime);
    f.inputs[0] = input;
    f
}

fn interactive_read(pane_id: &str) -> Method {
    Method::PaneRead(PaneReadParams {
        pane_id: pane_id.into(),
        source: api::schema::ReadSource::Recent,
        lines: Some(50),
        format: api::schema::ReadFormat::Text,
        strip_ansi: true,
        intent: api::schema::ReadIntent::Interactive,
    })
}

#[tokio::test]
async fn alt_screen_read_starts_a_wheel_harvest_when_input_is_allowed() {
    let mut f = alt_screen_fixture();
    let target = f.public(0);
    let caller = f.pane_caller(1);

    // Control: with no policy, the harvest starts (its response is deferred).
    let (respond_to, _response_rx) = std::sync::mpsc::channel();
    f.server
        .handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            caller,
            request: api::schema::Request {
                id: "read".into(),
                method: interactive_read(&target),
            },
            respond_to,
            response_write_complete: None,
        });
    assert_eq!(f.server.pending_alt_screen_reads.len(), 1);
    f.server
        .poll_pending_alt_screen_reads(Instant::now() + Duration::from_millis(50));
    assert!(
        f.inputs[0].try_recv().is_ok(),
        "the harvest sends wheel bytes"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn read_of_protected_alt_screen_pane_sends_no_bytes_to_a_denied_caller() {
    let mut f = alt_screen_fixture();
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let caller = f.pane_caller(1);

    let response = f.call(caller, interactive_read(&target));

    // The read is answered from the screen as it is: no harvest, no bytes.
    assert!(error_code(&response).is_none(), "{response}");
    assert!(f.server.pending_alt_screen_reads.is_empty());
    f.server
        .poll_pending_alt_screen_reads(Instant::now() + Duration::from_millis(50));
    f.assert_no_bytes(0);

    // An allowed caller on the same pane still gets the harvest.
    let (respond_to, _response_rx) = std::sync::mpsc::channel();
    f.server
        .handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            caller: outside(),
            request: api::schema::Request {
                id: "read".into(),
                method: interactive_read(&target),
            },
            respond_to,
            response_write_complete: None,
        });
    assert_eq!(f.server.pending_alt_screen_reads.len(), 1);
    shutdown_test_runtimes(&mut f.server);
}

// Shell-endpoint requests carry their client's own caller.

fn connect_shell_with_lineage(server: &mut HeadlessServer, client_id: u64, lineage: PeerLineage) {
    let (writer, _control_rx, _render_rx) = test_client_writer();
    server.handle_server_event(ServerEvent::ClientShellConnected {
        client_id,
        surface_cols: 80,
        surface_rows: 24,
        cell_width_px: 0,
        cell_height_px: 0,
        pixel_mouse: false,
        direct_graphics: false,
        endpoint_keybindings: false,
        mouse_capture: false,
        surface_active: true,
        surface_reuse: false,
        surface_delta: false,
        surface_scroll: false,
        peer_lineage: lineage,
        writer,
    });
}

#[tokio::test]
async fn shell_endpoint_request_carries_its_clients_stored_caller() {
    let mut server = test_headless_server();
    let remote_lineage = PeerLineage {
        chain: vec![ProcessIdentity {
            pid: 4_000_002,
            start_token: 22,
        }],
        complete: true,
        via_ssh: true,
    };
    let local_lineage = PeerLineage {
        chain: vec![ProcessIdentity {
            pid: 4_000_003,
            start_token: 33,
        }],
        complete: true,
        via_ssh: false,
    };
    connect_shell_with_lineage(&mut server, 71, remote_lineage.clone());
    connect_shell_with_lineage(&mut server, 72, local_lineage.clone());

    let request = |id: &str| api::schema::Request {
        id: id.into(),
        method: Method::Ping(api::schema::PingParams::default()),
    };
    let (respond_to, _rx) = std::sync::mpsc::channel();
    let remote = server
        .shell_endpoint_message(71, request("a"), respond_to.clone())
        .expect("client 71");
    let local = server
        .shell_endpoint_message(72, request("b"), respond_to)
        .expect("client 72");

    // The `remote` stamp is a separate signal (`--machine`, a bridge's origin); an SSH
    // login travels as `via_ssh` on the lineage and is not stamped. Nothing defaults to local.
    assert_eq!(
        remote.caller,
        Caller::Peer {
            lineage: remote_lineage,
            token: None,
            remote: false,
            conn: 0,
        }
    );
    assert_eq!(
        local.caller,
        Caller::Peer {
            lineage: local_lineage,
            token: None,
            remote: false,
            conn: 0,
        }
    );
    assert_ne!(
        remote.caller,
        Caller::Peer {
            lineage: PeerLineage::default(),
            token: None,
            remote: false,
            conn: 0,
        }
    );
    assert!(server
        .shell_endpoint_message(99, request("c"), std::sync::mpsc::channel().0)
        .is_none());
    shutdown_test_runtimes(&mut server);
}

#[tokio::test]
async fn a_client_with_no_lineage_is_never_a_trusted_local_caller() {
    let mut server = test_headless_server();
    connect_shell_with_lineage(&mut server, 73, PeerLineage::default());
    let message = server
        .shell_endpoint_message(
            73,
            api::schema::Request {
                id: "a".into(),
                method: Method::Ping(api::schema::PingParams::default()),
            },
            std::sync::mpsc::channel().0,
        )
        .expect("client 73");
    // An empty lineage classifies as unknown, never as outside.
    assert_eq!(
        server.app.classify_caller(&message.caller),
        CallerClass::Unknown { remote_hint: false }
    );
    shutdown_test_runtimes(&mut server);
}

// The gate decides again right before dispatch.

#[tokio::test]
async fn policy_bound_during_drain_is_enforced_before_dispatch() {
    let mut f = gate_fixture(2);
    f.server.app.state.access_defaults.default = Some(vec![Principal::Outside]);
    let target = f.public(0);
    let caller = f.pane_caller(1);
    // Pane 0 runs no agent yet, so at the early check the target does not
    // resolve and nothing is protected. The detection is still queued.
    f.server
        .app
        .event_tx
        .try_send(AppEvent::AgentProcessDetected {
            pane_id: f.panes[0],
            agent: Agent::Pi,
            observed_at: Instant::now(),
        })
        .unwrap();

    let response = f.call(caller, agent_prompt(&target));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert!(error_message(&response).contains("does not accept input"));
    assert!(f.server.app.state.terminals[&f.terminals[0]]
        .access
        .is_some());
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn positional_pane_id_shift_during_drain_is_rechecked() {
    let mut server = test_headless_server();
    // Four single-pane workspaces: A, B (about to die), C (open), D (protected).
    server.app.state.workspaces = ["a", "b", "c", "d"]
        .iter()
        .map(|name| crate::workspace::Workspace::test_new(name))
        .collect();
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.state.selected = 0;
    server.app.state.mode = crate::app::Mode::Terminal;
    let mut panes = Vec::new();
    let mut terminals = Vec::new();
    let mut inputs = Vec::new();
    for ws in &server.app.state.workspaces {
        let pane = ws.tabs[0].layout.pane_ids()[0];
        panes.push(pane);
        terminals.push(ws.terminal_id(pane).unwrap().clone());
    }
    for terminal in &terminals {
        let (runtime, input) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        server
            .app
            .terminal_runtimes
            .insert(terminal.clone(), runtime);
        inputs.push(input);
    }
    server
        .app
        .state
        .terminals
        .get_mut(&terminals[3])
        .unwrap()
        .access = Some(AccessPolicy {
        binding: AccessBindingId::mint().unwrap(),
        accept_from: vec![Principal::Outside],
    });
    // "3-1" is the open workspace C at the early check. B's death closes its
    // workspace, so after the drain "3-1" names D.
    server
        .app
        .event_tx
        .try_send(AppEvent::PaneDied {
            pane_id: panes[1],
            exit_reason: crate::platform::ChildExitReason::Exited,
        })
        .unwrap();

    let response = send_as(
        &mut server,
        Caller::Classified(CallerClass::Pane(terminals[0].clone())),
        send_text("3-1"),
    );

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert_eq!(server.app.state.workspaces.len(), 3);
    for (index, input) in inputs.iter_mut().enumerate() {
        assert!(input.try_recv().is_err(), "bytes reached workspace {index}");
    }
    shutdown_test_runtimes(&mut server);
}

#[tokio::test]
async fn a_policy_bound_mid_harvest_stops_the_wheel_bytes() {
    let mut f = alt_screen_fixture();
    let target = f.public(0);
    let caller = f.pane_caller(1);
    let (respond_to, response_rx) = std::sync::mpsc::channel();
    f.server
        .handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            caller,
            request: api::schema::Request {
                id: "read".into(),
                method: interactive_read(&target),
            },
            respond_to,
            response_write_complete: None,
        });
    assert_eq!(f.server.pending_alt_screen_reads.len(), 1);
    let start = Instant::now();
    f.server
        .poll_pending_alt_screen_reads(start + Duration::from_millis(50));
    assert!(
        f.inputs[0].try_recv().is_ok(),
        "the harvest sends wheel bytes while it is allowed"
    );
    while f.inputs[0].try_recv().is_ok() {}

    // Agent detection binds a policy that refuses the reader, mid-harvest.
    f.protect(0, vec![Principal::Outside]);
    f.server
        .poll_pending_alt_screen_reads(start + Duration::from_millis(500));

    assert!(f.server.pending_alt_screen_reads.is_empty());
    f.assert_no_bytes(0);
    assert!(
        response_rx.try_recv().is_ok(),
        "the reader still gets the frozen snapshot"
    );
    shutdown_test_runtimes(&mut f.server);
}

// ---- access.pane.* and caller tokens through the whole request path ----

fn token_peer(token: &str) -> Caller {
    let Caller::Peer {
        lineage, remote, ..
    } = peer(false, false)
    else {
        unreachable!()
    };
    Caller::Peer {
        lineage,
        token: Some(token.to_string()),
        remote,
        conn: 0,
    }
}

fn pane_set(pane_id: &str, accept_from: &[&str]) -> Method {
    Method::AccessPaneSet(crate::api::schema::AccessPaneSetParams {
        pane_id: pane_id.into(),
        accept_from: Some(accept_from.iter().map(|s| s.to_string()).collect()),
        input_mode: None,
        wake: None,
    })
}

fn pane_get(pane_id: &str) -> Method {
    Method::AccessPaneGet(crate::api::schema::AccessPaneGetParams {
        pane_id: pane_id.into(),
    })
}

fn caller_name(name: &str) -> crate::api::schema::AccessCallerNameParams {
    crate::api::schema::AccessCallerNameParams { name: name.into() }
}

/// The gate let an agent request through and its target resolved to a pane.
fn reached_its_pane(response: &str) -> bool {
    !matches!(
        error_code(response).as_deref(),
        Some("access_denied" | "agent_not_found")
    )
}

fn json(response: &str) -> serde_json::Value {
    serde_json::from_str(response).expect("json response")
}

impl Fixture {
    /// Set a pane's policy through the API, as an outside admin.
    fn set_policy(&mut self, index: usize, accept_from: &[&str]) -> serde_json::Value {
        let pane = self.public(index);
        let response = json(&self.call(outside(), pane_set(&pane, accept_from)));
        assert_eq!(response["result"]["type"], "access_policy", "{response}");
        response
    }

    fn mint_token(&mut self, name: &str, index: usize) -> String {
        let pane = self.public(index);
        let response = json(&self.call(
            outside(),
            Method::AccessCallerAdd(crate::api::schema::AccessCallerAddParams {
                name: name.into(),
                target_pane: pane,
                host_prompt: false,
            }),
        ));
        assert_eq!(
            response["result"]["type"], "access_caller_token",
            "{response}"
        );
        response["result"]["token"].as_str().unwrap().to_string()
    }
}

/// Pane 0 is the bridge (accepts `caller:ops`), pane 1 an ordinary agent
/// (accepts `outside`). Returns the fixture, `ops`'s token and both binding ids.
fn bridge_fixture() -> (Fixture, String, String, String) {
    let mut f = gate_fixture(2);
    f.make_agent(0, "bridge");
    f.make_agent(1, "other");
    let bridge = f.set_policy(0, &["caller:ops"])["result"]["binding"]
        .as_str()
        .unwrap()
        .to_string();
    let other = f.set_policy(1, &["outside"])["result"]["binding"]
        .as_str()
        .unwrap()
        .to_string();
    let token = f.mint_token("ops", 0);
    (f, token, bridge, other)
}

#[tokio::test]
async fn caller_token_reaches_bridge_only() {
    let (mut f, token, bridge_binding, other_binding) = bridge_fixture();
    let (bridge, other) = (f.public(0), f.public(1));

    // The bridge takes it, by pane id and by binding id.
    let response = f.call(token_peer(&token), send_text(&bridge));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    // The bridge is an agent terminal, so its binding id resolves and the keys land.
    let response = f.call(token_peer(&token), agent_send_keys(&bridge_binding));
    assert!(reached_its_pane(&response), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"\r");

    // Nothing else does, though that pane accepts outside callers; no byte lands.
    let response = f.call(token_peer(&token), send_text(&other));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert_eq!(error_message(&response), input_denial(&other, "caller:ops"));
    assert!(!response.contains(&token));
    let response = f.call(token_peer(&token), agent_send_keys(&other_binding));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    // By name, too: a token holder is confined, whatever the route.
    let response = f.call(token_peer(&token), agent_send_keys("other"));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(1);

    // Holding a token is not holding admin rights: it cannot change any policy.
    for pane in [&bridge, &other] {
        let response = f.call(token_peer(&token), pane_set(pane, &["any"]));
        assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
        assert!(
            error_message(&response).contains("does not accept control requests from caller:ops")
        );
    }
    assert!(f.server.app.state.terminals[&f.terminals[0]]
        .access
        .is_some());
    assert!(f.server.app.state.terminals[&f.terminals[1]]
        .access
        .is_some());

    // An outside caller without the token reaches the other pane and not the bridge.
    let response = f.call(outside(), send_text(&other));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[1].try_recv().unwrap().as_ref(), b"x");
    let response = f.call(outside(), send_text(&bridge));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn unknown_token_from_outside_is_denied_by_bridge() {
    let (mut f, token, bridge_binding, _) = bridge_fixture();
    let bridge = f.public(0);
    let outside_denial = input_denial(&bridge, "outside");

    // A token nobody holds is an outside caller, and the bridge takes no outside callers.
    for stranger in ["0".repeat(64), String::new(), token[..63].to_string()] {
        for method in [send_text(&bridge), agent_send_keys(&bridge_binding)] {
            let response = f.call(token_peer(&stranger), method);
            assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
            assert_eq!(error_message(&response), outside_denial);
        }
    }
    f.assert_no_bytes(0);

    // The real one still works.
    let response = f.call(token_peer(&token), send_text(&bridge));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");

    // A rotated token's predecessor, then a removed caller's token, stop working.
    let rotated = json(&f.call(outside(), Method::AccessCallerRotate(caller_name("ops"))))
        ["result"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    let response = f.call(token_peer(&token), send_text(&bridge));
    assert_eq!(error_message(&response), outside_denial);
    let response = f.call(token_peer(&rotated), send_text(&bridge));
    assert!(error_code(&response).is_none(), "{response}");
    assert!(f.inputs[0].try_recv().is_ok());
    let removed = json(&f.call(outside(), Method::AccessCallerRemove(caller_name("ops"))));
    assert_eq!(removed["result"]["type"], "ok", "{removed}");
    let response = f.call(token_peer(&rotated), send_text(&bridge));
    assert_eq!(error_message(&response), outside_denial);
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn retarget_moves_caller_to_new_binding() {
    let (mut f, token, bridge_binding, other_binding) = bridge_fixture();
    let (bridge, other) = (f.public(0), f.public(1));
    let retarget = |pane: &str| {
        Method::AccessCallerRetarget(crate::api::schema::AccessCallerRetargetParams {
            name: "ops".into(),
            target_pane: pane.into(),
        })
    };

    // A pane with no policy cannot be a target, and the caller stays put.
    f.call(outside(), pane_set(&other, &["any"]));
    let refused = json(&f.call(outside(), retarget(&other)));
    assert_eq!(refused["error"]["code"], "no_access_policy", "{refused}");
    let response = f.call(token_peer(&token), send_text(&bridge));
    assert!(error_code(&response).is_none(), "{response}");
    assert!(f.inputs[0].try_recv().is_ok());

    let rebound = f.set_policy(1, &["outside", "caller:ops"])["result"]["binding"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(
        rebound, other_binding,
        "an opened pane gets a fresh binding"
    );
    let moved = json(&f.call(outside(), retarget(&other)));
    assert_eq!(moved["result"]["type"], "ok", "{moved}");

    // The same token now reaches the new pane (by id and by binding), not the old one.
    let response = f.call(token_peer(&token), send_text(&other));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[1].try_recv().unwrap().as_ref(), b"x");
    let response = f.call(token_peer(&token), agent_send_keys(&rebound));
    assert!(reached_its_pane(&response), "{response}");
    for method in [send_text(&bridge), agent_send_keys(&bridge_binding)] {
        let response = f.call(token_peer(&token), method);
        assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    }
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn access_pane_set_refused_from_pane_even_when_unprotected() {
    // Nothing is protected, so the gate would otherwise be idle.
    let mut f = gate_fixture(2);
    let (victim, from) = (f.public(0), f.public(1));
    assert!(!f.server.app.any_access_protected());
    let denial = |from: &str| {
        format!("access_denied: pane server does not accept control requests from {from}. {TAIL}")
    };
    for accept_from in [&["any"][..], &["none"], &["outside"]] {
        let caller = f.pane_caller(1);
        let response = f.call(caller, pane_set(&victim, accept_from));
        assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
        assert_eq!(error_message(&response), denial(&format!("pane:{from}")));
    }
    // A remote host is refused as well.
    let response = f.call(peer(false, true), pane_set(&victim, &["none"]));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    // Nothing changed: no policy, and the pane was not "opened on purpose".
    let state = &f.server.app.state.terminals[&f.terminals[0]];
    assert!(state.access.is_none() && !state.access_opened_explicitly);
    assert!(!f.server.app.any_access_protected());

    // Reading is open to a pane; writing is for outside callers.
    let caller = f.pane_caller(1);
    let got = json(&f.call(caller, pane_get(&victim)));
    assert_eq!(got["result"]["accept_from"], serde_json::json!(["any"]));
    f.set_policy(0, &["outside"]);
    let caller = f.pane_caller(1);
    let got = json(&f.call(caller, pane_get(&victim)));
    assert_eq!(got["result"]["accept_from"], serde_json::json!(["outside"]));
    // ...and once protected, a pane still cannot loosen it.
    let caller = f.pane_caller(1);
    let response = f.call(caller, pane_set(&victim, &["any"]));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    let state = &f.server.app.state.terminals[&f.terminals[0]];
    assert!(state.access.is_some());
    shutdown_test_runtimes(&mut f.server);
}

// Shell-client pane input and clipboard-image paste are checked against the pane's policy,
// with the client's own caller class.

fn lineage_for(via_ssh: bool, complete: bool) -> PeerLineage {
    PeerLineage {
        chain: vec![
            ProcessIdentity {
                pid: 4_000_001,
                start_token: 11,
            },
            ProcessIdentity {
                pid: 1,
                start_token: 1,
            },
        ],
        complete,
        via_ssh,
    }
}

/// Connect a shell client and keep its control channel, to read the notices it gets.
fn connect_shell_client(
    server: &mut HeadlessServer,
    client_id: u64,
    lineage: PeerLineage,
) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (writer, control_rx, _render_rx) = test_client_writer();
    server.handle_server_event(ServerEvent::ClientShellConnected {
        client_id,
        surface_cols: 80,
        surface_rows: 24,
        cell_width_px: 0,
        cell_height_px: 0,
        pixel_mouse: false,
        direct_graphics: false,
        endpoint_keybindings: false,
        mouse_capture: false,
        surface_active: true,
        surface_reuse: false,
        surface_delta: false,
        surface_scroll: false,
        peer_lineage: lineage,
        writer,
    });
    control_rx
}

fn shell_errors(control_rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<String> {
    // The test writer hands messages over on its own thread, so wait briefly for them.
    let mut errors = Vec::new();
    while let Ok(bytes) = control_rx.recv_timeout(Duration::from_millis(150)) {
        if let ServerMessage::ClientShellError { message } = read_server_message(bytes) {
            errors.push(message);
        }
    }
    errors
}

fn type_into(server: &mut HeadlessServer, client_id: u64, pane_id: &str) {
    server.handle_server_event(ServerEvent::ClientShellPaneInput {
        client_id,
        pane_id: pane_id.into(),
        events: vec![crate::protocol::ClientPaneInputEvent::TextCommit(
            "typed".into(),
        )],
    });
}

#[tokio::test]
async fn shell_client_pane_input_to_protected_pane_refused() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    // An empty lineage proves nothing, so the client is unknown and not admitted.
    let notices = connect_shell_client(&mut f.server, 81, PeerLineage::default());

    type_into(&mut f.server, 81, &target);

    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&target, "unknown")]
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn client_connected_before_activation_is_checked() {
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 82, lineage_for(false, true));

    // Nothing is protected yet, so the typing goes through.
    type_into(&mut f.server, 82, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");

    // The policy is bound after the client connected; the next input is checked.
    f.protect(0, vec![Principal::Caller("ops".into())]);
    type_into(&mut f.server, 82, &target);

    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&target, "outside")]
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn outside_shell_client_types_into_protected_pane() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 83, lineage_for(false, true));

    type_into(&mut f.server, 83, &target);

    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&notices).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn shell_client_pane_input_to_open_pane_allowed() {
    let mut f = gate_fixture(2);
    // Pane 1 is protected, so the gate is live; pane 0 holds no policy.
    f.protect(1, vec![Principal::None]);
    let open = f.public(0);
    let notices = connect_shell_client(&mut f.server, 84, PeerLineage::default());

    type_into(&mut f.server, 84, &open);

    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&notices).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn shell_client_clipboard_image_to_protected_pane_refused() {
    // Calls the paste routing directly: the event handler stages a file on disk first, and the
    // gate sits in the routing step that follows.
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 85, PeerLineage::default());

    let routed = f.server.paste_client_clipboard_image_path(
        85,
        crate::protocol::ClientClipboardImageTarget::Pane(target.clone()),
        "/tmp/client-image.png".into(),
    );

    assert!(!routed);
    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&target, "unknown")]
    );

    // The same paste from an outside client reaches the pane.
    let _notices = connect_shell_client(&mut f.server, 86, lineage_for(false, true));
    assert!(f.server.paste_client_clipboard_image_path(
        86,
        crate::protocol::ClientClipboardImageTarget::Pane(target),
        "/tmp/client-image.png".into(),
    ));
    assert_eq!(
        f.inputs[0].try_recv().unwrap().as_ref(),
        b"/tmp/client-image.png"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn client_shell_api_request_uses_client_caller() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let _unknown = connect_shell_client(&mut f.server, 87, PeerLineage::default());
    let _outside = connect_shell_client(&mut f.server, 88, lineage_for(false, true));

    let call_as_client = |f: &mut Fixture, client_id: u64| {
        let (respond_to, response_rx) = std::sync::mpsc::channel();
        let message = f
            .server
            .shell_endpoint_message(
                client_id,
                api::schema::Request {
                    id: "shell".into(),
                    method: send_text(&target),
                },
                respond_to,
            )
            .expect("client");
        f.server.handle_api_request_with_shutdown_check(message);
        response_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("api response")
    };

    // The request is judged as the client that sent it, not as a default caller.
    let response = call_as_client(&mut f, 87);
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert_eq!(error_message(&response), input_denial(&target, "unknown"));
    f.assert_no_bytes(0);
    let response = call_as_client(&mut f, 88);
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    shutdown_test_runtimes(&mut f.server);
}

fn bridge_only(f: &mut Fixture, owner_tui: crate::access::policy::RemoteOwnerTui) {
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("relay".into());
    f.server.app.state.remote_owner_tui = owner_tui;
}

#[tokio::test]
async fn remote_shell_client_typing_allowed_by_default() {
    use crate::access::policy::RemoteOwnerTui;
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    bridge_only(&mut f, RemoteOwnerTui::Allow);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 89, lineage_for(true, true));

    // The owner's remote TUI types as an outside client does.
    type_into(&mut f.server, 89, &target);

    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&notices).is_empty());

    // An unreadable lineage over ssh is unknown, as a local one would be: refused on a
    // protected pane, typing freely on an unbound one.
    let unreadable = connect_shell_client(&mut f.server, 92, lineage_for(true, false));
    let open = f.public(1);
    type_into(&mut f.server, 92, &open);
    assert_eq!(f.inputs[1].try_recv().unwrap().as_ref(), b"typed");
    type_into(&mut f.server, 92, &target);
    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&unreadable),
        vec![input_denial(&target, "unknown")]
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn remote_shell_client_denied_when_deny() {
    use crate::access::policy::RemoteOwnerTui;
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    bridge_only(&mut f, RemoteOwnerTui::Deny);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 90, lineage_for(true, true));
    let local = connect_shell_client(&mut f.server, 91, lineage_for(false, true));

    type_into(&mut f.server, 90, &target);

    f.assert_no_bytes(0);
    let errors = shell_errors(&notices);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("does not accept input from another host"),
        "{}",
        errors[0]
    );
    // A local client is untouched by the setting.
    type_into(&mut f.server, 91, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&local).is_empty());
    // The remote TUI is view-only on every pane, one with no policy included.
    let unbound = f.public(1);
    type_into(&mut f.server, 90, &unbound);
    f.assert_no_bytes(1);
    let errors = shell_errors(&notices);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("another host"), "{}", errors[0]);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn remote_denial_names_the_bridge_binding() {
    let (mut f, _token, bridge_binding, _) = bridge_fixture();
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("bridge".into());
    let other = f.public(1);

    let response = f.call(peer(true, false), send_text(&other));

    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    let message = error_message(&response);
    assert!(
        message.contains(&format!("(bridge {bridge_binding})")),
        "{message}"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn remote_shell_client_popup_input_denied_when_deny() {
    use crate::access::policy::RemoteOwnerTui;
    let mut f = gate_fixture(2);
    bridge_only(&mut f, RemoteOwnerTui::Deny);
    let (popup_runtime, mut popup_input) =
        crate::terminal::TerminalRuntime::test_with_channel(40, 12);
    let (_, popup_id) = f.server.app.install_test_popup_runtime(popup_runtime);
    let remote = connect_shell_client(&mut f.server, 93, lineage_for(true, true));
    let local = connect_shell_client(&mut f.server, 94, lineage_for(false, true));
    let popup_input_from = |server: &mut HeadlessServer, client_id: u64| {
        server.handle_server_event(ServerEvent::ClientShellPopupInput {
            client_id,
            terminal_id: popup_id.to_string(),
            events: vec![crate::protocol::ClientPaneInputEvent::TextCommit(
                "typed".into(),
            )],
        });
    };

    popup_input_from(&mut f.server, 93);

    assert!(popup_input.try_recv().is_err(), "bytes reached the popup");
    let errors = shell_errors(&remote);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("another host"), "{}", errors[0]);
    // A local client is not refused by the setting.
    popup_input_from(&mut f.server, 94);
    assert!(shell_errors(&local).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn repeated_refused_input_is_dropped_but_noticed_once() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let (blocked, open) = (f.public(0), f.public(1));
    let notices = connect_shell_client(&mut f.server, 95, PeerLineage::default());

    for _ in 0..3 {
        type_into(&mut f.server, 95, &blocked);
    }
    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&blocked, "unknown")]
    );

    // An allowed input in between resets it, and the next refusal is told again.
    type_into(&mut f.server, 95, &open);
    assert_eq!(f.inputs[1].try_recv().unwrap().as_ref(), b"typed");
    type_into(&mut f.server, 95, &blocked);
    type_into(&mut f.server, 95, &blocked);
    f.assert_no_bytes(0);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&blocked, "unknown")]
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn remote_input_denial_names_the_bridge_binding() {
    let (mut f, _token, bridge_binding, _) = bridge_fixture();
    bridge_only(&mut f, crate::access::policy::RemoteOwnerTui::Deny);
    f.server.app.state.remote_settings.bridge_agent = Some("bridge".into());
    let other = f.public(1);
    let notices = connect_shell_client(&mut f.server, 96, lineage_for(true, true));

    type_into(&mut f.server, 96, &other);

    f.assert_no_bytes(1);
    let errors = shell_errors(&notices);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains(&format!("(bridge {bridge_binding})")),
        "{}",
        errors[0]
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn invalid_remote_owner_tui_config_makes_a_remote_tui_view_only() {
    let config: crate::config::Config =
        toml::from_str("[access]\nremote_input = \"bridge-only\"\nremote_owner_tui = \"maybe\"\n")
            .unwrap();
    let resolved = config.access.resolve();
    let mut f = gate_fixture(2);
    f.server.app.state.remote_settings = resolved.remote;
    f.server.app.state.remote_owner_tui = resolved.remote_owner_tui;
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 97, lineage_for(true, true));

    type_into(&mut f.server, 97, &target);

    f.assert_no_bytes(0);
    assert_eq!(shell_errors(&notices).len(), 1);
    shutdown_test_runtimes(&mut f.server);
}

// Under remote_input = "any" nothing remote is refused: the same via_ssh TUI gets the same
// answer for its API input and its typing into a pane that accepts outside callers.
#[tokio::test]
async fn via_ssh_tui_api_and_typing_agree_under_remote_input_any() {
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let notices = connect_shell_client(&mut f.server, 98, lineage_for(true, true));

    type_into(&mut f.server, 98, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&notices).is_empty());

    let (respond_to, response_rx) = std::sync::mpsc::channel();
    let message = f
        .server
        .shell_endpoint_message(
            98,
            api::schema::Request {
                id: "s".into(),
                method: send_text(&target),
            },
            respond_to,
        )
        .expect("client 98");
    f.server.handle_api_request_with_shutdown_check(message);
    let response = response_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    shutdown_test_runtimes(&mut f.server);
}

/// A popup with a recording runtime, under bridge-only + deny. The first client to connect
/// becomes the popup's owner tab, so the tests connect the client they care about first.
fn popup_fixture() -> (
    Fixture,
    tokio::sync::mpsc::Receiver<bytes::Bytes>,
    TerminalId,
) {
    use crate::access::policy::RemoteOwnerTui;
    let mut f = gate_fixture(2);
    bridge_only(&mut f, RemoteOwnerTui::Deny);
    let (popup_runtime, popup_input) = crate::terminal::TerminalRuntime::test_with_channel(40, 12);
    let (_, popup_id) = f.server.app.install_test_popup_runtime(popup_runtime);
    (f, popup_input, popup_id)
}

#[tokio::test]
async fn local_shell_client_popup_input_reaches_the_popup_when_deny() {
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let local = connect_shell_client(&mut f.server, 100, lineage_for(false, true));

    f.server
        .handle_server_event(ServerEvent::ClientShellPopupInput {
            client_id: 100,
            terminal_id: popup_id.to_string(),
            events: vec![crate::protocol::ClientPaneInputEvent::TextCommit(
                "typed".into(),
            )],
        });
    assert_eq!(popup_input.try_recv().unwrap().as_ref(), b"typed");

    // So does an image paste from the same client.
    assert!(f.server.paste_client_clipboard_image_path(
        100,
        crate::protocol::ClientClipboardImageTarget::Popup(popup_id.to_string()),
        "/tmp/client-image.png".into(),
    ));
    assert!(popup_input.try_recv().is_ok());
    assert!(shell_errors(&local).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn remote_shell_client_popup_clipboard_image_denied_when_deny() {
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let remote = connect_shell_client(&mut f.server, 101, lineage_for(true, true));

    let routed = f.server.paste_client_clipboard_image_path(
        101,
        crate::protocol::ClientClipboardImageTarget::Popup(popup_id.to_string()),
        "/tmp/client-image.png".into(),
    );

    assert!(!routed);
    assert!(popup_input.try_recv().is_err(), "bytes reached the popup");
    let errors = shell_errors(&remote);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("another host"), "{}", errors[0]);
    shutdown_test_runtimes(&mut f.server);
}

// The handlers only reach the helpers for an active shell client, so this path is checked
// directly: a client that is gone is refused, whether or not anything is protected.
#[tokio::test]
async fn shell_client_input_for_a_missing_client_is_refused() {
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let pane = f.public(0);

    assert!(f.server.shell_client_input_allowed(999, &pane).is_err());
    assert!(f
        .server
        .shell_client_popup_input_allowed(999, &popup_id)
        .is_err());
    assert!(!f.server.paste_client_clipboard_image_path(
        999,
        crate::protocol::ClientClipboardImageTarget::Pane(pane.clone()),
        "/tmp/client-image.png".into(),
    ));
    type_into(&mut f.server, 999, &pane);
    f.assert_no_bytes(0);
    assert!(popup_input.try_recv().is_err());
    shutdown_test_runtimes(&mut f.server);
}

// ---- the input-origin log ----

fn logged(f: &Fixture) -> Vec<crate::access::input_log::InputEvent> {
    f.server.app.input_log_snapshot(usize::MAX).0
}

/// Pane 0's runtime reports the mouse, so a click is written to it.
fn mouse_tracking_runtime(f: &mut Fixture) -> tokio::sync::mpsc::Receiver<bytes::Bytes> {
    let (runtime, input) = crate::terminal::TerminalRuntime::test_with_channel_and_scrollback_bytes(
        80,
        24,
        0,
        b"\x1b[?1000h\x1b[?1006h",
        4,
    );
    f.server
        .app
        .terminal_runtimes
        .insert(f.terminals[0].clone(), runtime);
    input
}

fn attach_client(f: &mut Fixture, client_id: u64, index: usize, lineage: PeerLineage) {
    let mut client = ClientConnection::new_with_mode(
        ClientConnectionMode::TerminalAttach {
            terminal_id: f.terminals[index].to_string(),
        },
        (80, 24),
        crate::kitty_graphics::HostCellSize::default(),
        1,
        RenderEncoding::TerminalAnsi,
        None,
    );
    client.set_peer_lineage(lineage);
    f.server.clients.insert(client_id, client);
}

#[tokio::test]
async fn api_input_logged_with_path_class_and_bytes() {
    use crate::access::input_log::{InputPath, LoggedClass};
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let sender = f.public(1);
    let before = crate::app::access_gate::classify_calls();

    let response = f.call(
        outside(),
        Method::PaneSendText(PaneSendTextParams {
            pane_id: target.clone(),
            text: "héllo".into(),
        }),
    );
    assert!(error_code(&response).is_none(), "{response}");
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_keys(&target));
    assert!(error_code(&response).is_none(), "{response}");

    let events = logged(&f);
    assert_eq!(events.len(), 2, "{events:?}");
    // Newest first.
    let keys = &events[0];
    assert_eq!(keys.path, InputPath::Api);
    assert_eq!(keys.route, "pane.send_keys");
    assert_eq!(keys.class, LoggedClass::Pane);
    assert_eq!(keys.principal.as_deref(), Some(sender.as_str()));
    assert_eq!(keys.bytes, 1);
    let text = &events[1];
    assert_eq!(text.route, "pane.send_text");
    assert_eq!(text.class, LoggedClass::Outside);
    assert_eq!(text.principal, None);
    assert_eq!(text.bytes, "héllo".len() as u64);
    for event in &events {
        assert_eq!(event.pane, target);
        assert_eq!(event.terminal, f.terminals[0].as_str());
        assert_eq!(event.client, "api:0");
        assert_eq!(event.host, "local");
        assert_eq!(event.decision, "allow");
        assert_eq!(event.count, 1);
    }
    // One classification per request, from cached identities.
    assert_eq!(crate::app::access_gate::classify_calls() - before, 2);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn api_denial_is_logged_as_its_own_entry() {
    use crate::access::input_log::LoggedClass;
    let mut f = gate_fixture(2);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);

    for _ in 0..2 {
        let caller = f.pane_caller(1);
        let response = f.call(caller, send_text(&target));
        assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    }
    let response = f.call(outside(), send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");

    let events = logged(&f);
    // Two refusals never merge; the allow after them is its own entry.
    assert_eq!(events.len(), 3, "{events:?}");
    assert_eq!(events[0].decision, "allow");
    for denied in &events[1..] {
        assert_eq!(denied.decision, "deny");
        assert_eq!(denied.class, LoggedClass::Pane);
        assert_eq!(denied.count, 1);
    }
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn read_and_meta_requests_not_logged() {
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let before = crate::app::access_gate::classify_calls();

    f.call(outside(), interactive_read(&target));
    f.call(
        outside(),
        Method::Ping(crate::api::schema::PingParams::default()),
    );
    let caller = f.pane_caller(1);
    f.call(caller, Method::WorkspaceList(Default::default()));

    assert!(logged(&f).is_empty());
    assert_eq!(
        crate::app::access_gate::classify_calls(),
        before,
        "reads and meta requests are neither classified nor logged"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn input_log_false_restores_off_path() {
    let mut f = gate_fixture(2);
    f.server.app.state.input_log = false;
    let target = f.public(0);
    let before = crate::app::access_gate::classify_calls();

    for _ in 0..3 {
        let caller = f.pane_caller(1);
        let response = f.call(caller, send_text(&target));
        assert!(error_code(&response).is_none(), "{response}");
        assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    }
    let _client = connect_shell_client(&mut f.server, 61, lineage_for(false, true));
    type_into(&mut f.server, 61, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");

    assert_eq!(crate::app::access_gate::classify_calls(), before);
    assert!(logged(&f).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn shell_client_input_logged_as_client_path() {
    use crate::access::input_log::{InputPath, LoggedClass};
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let _typed = connect_shell_client(&mut f.server, 81, lineage_for(false, true));

    type_into(&mut f.server, 81, &target);

    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(event.path, InputPath::Client);
    assert_eq!(event.route, "shell.pane_input");
    assert_eq!(event.class, LoggedClass::Outside);
    assert_eq!(event.client, "shell:81");
    assert_eq!(event.host, "local");
    assert_eq!(event.bytes, "typed".len() as u64);
    assert_eq!(event.decision, "allow");
    assert_eq!(event.pane, target);
    assert_eq!(event.terminal, f.terminals[0].as_str());

    // A refused client is logged too, once per refused input, with the class that was judged.
    f.protect(0, vec![Principal::None]);
    let _refused = connect_shell_client(&mut f.server, 82, PeerLineage::default());
    type_into(&mut f.server, 82, &target);
    let events = logged(&f);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0].decision, "deny");
    assert_eq!(events[0].class, LoggedClass::Unknown);
    assert_eq!(events[0].client, "shell:82");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn clipboard_image_paste_logged() {
    let mut f = gate_fixture(2);
    let target = f.public(0);
    let _client = connect_shell_client(&mut f.server, 85, lineage_for(false, true));
    let path = "/tmp/client-image.png";

    assert!(f.server.paste_client_clipboard_image_path(
        85,
        crate::protocol::ClientClipboardImageTarget::Pane(target.clone()),
        path.into(),
    ));

    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "shell.clipboard_image");
    assert_eq!(events[0].path, crate::access::input_log::InputPath::Client);
    assert_eq!(events[0].client, "shell:85");
    assert_eq!(events[0].bytes, path.len() as u64);
    assert_eq!(events[0].decision, "allow");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn attach_input_logged_as_client_path() {
    use crate::access::input_log::{InputPath, LoggedClass};
    let mut f = gate_fixture(2);
    attach_client(&mut f, 5, 0, lineage_for(false, true));

    assert!(f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 5,
        data: b"ls\r".to_vec(),
    }));

    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"ls\r");
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    // Attach input is not gated, but it is logged as the client path.
    assert_eq!(event.path, InputPath::Client);
    assert_eq!(event.route, "attach.input");
    assert_eq!(event.client, "attach:5");
    assert_eq!(event.class, LoggedClass::Outside);
    assert_eq!(event.bytes, 3);
    assert_eq!(event.decision, "allow");
    assert_eq!(event.pane, f.public(0));
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn popup_and_attach_mouse_logged() {
    use crate::access::input_log::LoggedClass;
    // The popup route: logged as shell.popup_input, never gated by a pane policy.
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let _local = connect_shell_client(&mut f.server, 100, lineage_for(false, true));
    f.server
        .handle_server_event(ServerEvent::ClientShellPopupInput {
            client_id: 100,
            terminal_id: popup_id.to_string(),
            events: vec![crate::protocol::ClientPaneInputEvent::TextCommit(
                "typed".into(),
            )],
        });
    assert!(popup_input.try_recv().is_ok());
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "shell.popup_input");
    assert_eq!(events[0].client, "shell:100");
    assert_eq!(events[0].bytes, 5);
    assert_eq!(events[0].class, LoggedClass::Outside);
    shutdown_test_runtimes(&mut f.server);

    // The attach mouse route: the SGR report written into the pane is what is counted.
    let mut f = gate_fixture(2);
    let mut input = mouse_tracking_runtime(&mut f);
    attach_client(&mut f, 6, 0, lineage_for(false, true));
    assert!(f
        .server
        .handle_server_event(ServerEvent::ClientAttachMouse {
            client_id: 6,
            kind: crate::protocol::ClientMouseKind::Down(crate::protocol::ClientMouseButton::Left),
            position: crate::protocol::ClientMousePosition::Cell { column: 10, row: 5 },
            geometry: None,
            modifiers: 0,
            lines: 1,
        }));
    assert_eq!(input.try_recv().unwrap().as_ref(), b"\x1b[<0;11;6M");
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "attach.mouse");
    assert_eq!(events[0].client, "attach:6");
    assert_eq!(events[0].bytes, 10);
    shutdown_test_runtimes(&mut f.server);

    // Mouse reports the pane did not ask for write nothing, so nothing is logged.
    let mut f = gate_fixture(2);
    attach_client(&mut f, 7, 0, lineage_for(false, true));
    f.server
        .handle_server_event(ServerEvent::ClientAttachMouse {
            client_id: 7,
            kind: crate::protocol::ClientMouseKind::Down(crate::protocol::ClientMouseButton::Left),
            position: crate::protocol::ClientMousePosition::Cell { column: 1, row: 1 },
            geometry: None,
            modifiers: 0,
            lines: 1,
        });
    f.assert_no_bytes(0);
    assert!(logged(&f).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn access_log_refused_from_pane_remote_and_caller() {
    let mut f = gate_fixture(2);
    f.make_agent(0, "bridge");
    f.set_policy(0, &["caller:ops"]);
    let token = f.mint_token("ops", 0);
    let target = f.public(0);
    // Something is in the log to be read.
    let response = f.call(outside(), send_text(&target));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    let log = || Method::AccessLog(crate::api::schema::AccessLogParams::default());

    // An outside caller reads it, newest first.
    let answer = json(&f.call(outside(), log()));
    assert_eq!(answer["result"]["type"], "access_input_log", "{answer}");
    assert_eq!(answer["result"]["node"], "node");
    assert_eq!(answer["result"]["events"][0]["route"], "pane.send_text");
    assert_eq!(answer["result"]["events"][0]["decision"], "deny");
    assert!(answer["result"]["events"][0].get("text").is_none());

    for (who, caller) in [
        ("pane", f.pane_caller(1)),
        ("remote stamp", peer(false, true)),
        ("caller token", token_peer(&token)),
        (
            "unknown",
            Caller::Classified(CallerClass::Unknown { remote_hint: false }),
        ),
    ] {
        let response = f.call(caller, log());
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{who}: {response}"
        );
        assert!(!response.contains("events"), "{who}: {response}");
        assert!(!response.contains("pane.send_text"), "{who}: {response}");
    }
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn log_flushed_on_shutdown_and_handoff() {
    use crate::access::registry::TestDir;
    let dir = TestDir::new("flush-server");
    let read = || std::fs::read_to_string(dir.path().join("access-input.log")).unwrap_or_default();
    let mut f = gate_fixture(2);
    f.server
        .app
        .input_log
        .lock()
        .unwrap()
        .attach_writer(dir.path().to_path_buf(), "node-a".into())
        .unwrap();
    let target = f.public(0);

    // A lone allow entry is still open (a burst may yet extend it). Server stop writes it.
    let response = f.call(outside(), send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert!(!read().contains("pane.send_text"), "{}", read());
    f.server.initiate_shutdown();
    let text = read();
    assert!(text.contains(r#""route":"pane.send_text""#), "{text}");
    assert!(text.starts_with(r#"{"node":"node-a""#), "{text}");
    shutdown_test_runtimes(&mut f.server);

    // A live handoff flushes the log before it starts the replacement; one that fails
    // starts the writer again. The handoff here fails at the replacement's spawn.
    #[cfg(unix)]
    {
        let dir = TestDir::new("flush-handoff");
        // The handoff socket lives in the data dir: point it at a scratch dir (each test
        // runs in its own process under nextest).
        // (Kept short: a unix socket path is limited to about 100 bytes.)
        let config_home = std::path::PathBuf::from(format!("/tmp/hd{}", std::process::id()));
        struct ConfigHomeGuard(Option<std::ffi::OsString>, std::path::PathBuf);
        impl Drop for ConfigHomeGuard {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
                    None => std::env::remove_var("XDG_CONFIG_HOME"),
                }
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        // Restored and removed even if an assertion fails. Process-wide state, so this relies
        // on nextest (one process per test), as the other tests that set it do.
        let _guard = ConfigHomeGuard(std::env::var_os("XDG_CONFIG_HOME"), config_home.clone());
        std::env::set_var("XDG_CONFIG_HOME", &config_home);
        std::fs::create_dir_all(crate::session::data_dir()).unwrap();
        let read =
            || std::fs::read_to_string(dir.path().join("access-input.log")).unwrap_or_default();
        let mut server = test_headless_server();
        server
            .app
            .input_log
            .lock()
            .unwrap()
            .attach_writer(dir.path().to_path_buf(), "node-a".into())
            .unwrap();
        server
            .app
            .input_log
            .lock()
            .unwrap()
            .record(crate::access::input_log::InputEvent {
                at_ms: 1,
                pane: "1-1".into(),
                terminal: "term_x".into(),
                path: crate::access::input_log::InputPath::Api,
                route: "pane.send_text",
                class: crate::access::input_log::LoggedClass::Outside,
                principal: None,
                client: "api:1".into(),
                host: "local",
                bytes: 3,
                decision: "allow",
                count: 1,
            });
        let result = server.perform_live_handoff(crate::api::schema::ServerLiveHandoffParams {
            import_exe: Some("/nonexistent/herdr-import".into()),
            ..Default::default()
        });
        assert!(result.is_err());
        assert!(
            read().contains(r#""bytes":3"#),
            "flushed before the import ({result:?}): {}",
            read()
        );
        // The server carries on, and its log writes again.
        server
            .app
            .input_log
            .lock()
            .unwrap()
            .record(crate::access::input_log::InputEvent {
                at_ms: 2,
                pane: "1-1".into(),
                terminal: "term_y".into(),
                path: crate::access::input_log::InputPath::Api,
                route: "pane.send_text",
                class: crate::access::input_log::LoggedClass::Outside,
                principal: None,
                client: "api:1".into(),
                host: "local",
                bytes: 4,
                decision: "deny",
                count: 1,
            });
        server.app.flush_input_log();
        assert!(read().contains(r#""terminal":"term_y""#), "{}", read());
    }
}

#[tokio::test]
async fn a_policy_bound_during_the_harvest_phase_stops_the_wheel_up_bytes() {
    let mut f = alt_screen_fixture();
    let target = f.public(0);
    let caller = f.pane_caller(1);
    let (respond_to, response_rx) = std::sync::mpsc::channel();
    f.server
        .handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            caller,
            request: api::schema::Request {
                id: "read".into(),
                method: interactive_read(&target),
            },
            respond_to,
            response_write_complete: None,
        });
    assert_eq!(f.server.pending_alt_screen_reads.len(), 1);

    // Poll until the read is walking the history upward, in its Harvest phase.
    let mut now = Instant::now();
    for _ in 0..8 {
        now += Duration::from_millis(500);
        f.server.poll_pending_alt_screen_reads(now);
        if f.server
            .pending_alt_screen_reads
            .first()
            .is_some_and(|read| read.in_harvest_phase())
        {
            break;
        }
    }
    assert!(
        f.server
            .pending_alt_screen_reads
            .first()
            .is_some_and(|read| read.in_harvest_phase()),
        "the read never reached its harvest phase"
    );
    while f.inputs[0].try_recv().is_ok() {}

    // Detection binds a policy that refuses the reader, mid-harvest.
    f.protect(0, vec![Principal::Outside]);
    for _ in 0..8 {
        now += Duration::from_millis(500);
        f.server.poll_pending_alt_screen_reads(now);
    }

    // No wheel-up event follows (SGR button 64). Putting the screen back (button 65) may.
    let mut sent = Vec::new();
    while let Ok(bytes) = f.inputs[0].try_recv() {
        sent.extend_from_slice(&bytes);
    }
    let sent = String::from_utf8_lossy(&sent);
    assert!(
        !sent.contains("\x1b[<64;"),
        "wheel-up after the bind: {sent:?}"
    );
    assert!(
        f.server.pending_alt_screen_reads.is_empty(),
        "the read must end once input is refused"
    );
    assert!(
        response_rx.try_recv().is_ok(),
        "the reader still gets an answer"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn attach_scroll_logged_for_page_keys_and_wheel() {
    use crate::protocol::{AttachScrollDirection, AttachScrollSource};
    // A page key the child owns is the client's own bytes, written to the PTY: attach.input.
    let mut f = gate_fixture(2);
    let mut input = mouse_tracking_runtime(&mut f);
    attach_client(&mut f, 8, 0, lineage_for(false, true));
    assert!(f
        .server
        .handle_server_event(ServerEvent::ClientAttachScroll {
            client_id: 8,
            source: AttachScrollSource::PageKey {
                input: b"\x1b[5~".to_vec(),
            },
            direction: AttachScrollDirection::Up,
            lines: 1,
            column: None,
            row: None,
            modifiers: 0,
        }));
    assert_eq!(input.try_recv().unwrap().as_ref(), b"\x1b[5~");
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "attach.input");
    assert_eq!(events[0].client, "attach:8");
    assert_eq!(events[0].bytes, 4);
    shutdown_test_runtimes(&mut f.server);

    // A wheel report the pane asked for is a mouse report: attach.mouse.
    let mut f = gate_fixture(2);
    let mut input = mouse_tracking_runtime(&mut f);
    attach_client(&mut f, 9, 0, lineage_for(false, true));
    assert!(f
        .server
        .handle_server_event(ServerEvent::ClientAttachScroll {
            client_id: 9,
            source: AttachScrollSource::Wheel,
            direction: AttachScrollDirection::Up,
            lines: 1,
            column: Some(3),
            row: Some(2),
            modifiers: 0,
        }));
    let written = input.try_recv().expect("a wheel report");
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "attach.mouse");
    assert_eq!(events[0].bytes, written.len() as u64);
    shutdown_test_runtimes(&mut f.server);

    // A scroll the host handles (no mouse reporting) writes nothing, so logs nothing.
    let mut f = gate_fixture(2);
    attach_client(&mut f, 10, 0, lineage_for(false, true));
    f.server
        .handle_server_event(ServerEvent::ClientAttachScroll {
            client_id: 10,
            source: AttachScrollSource::Wheel,
            direction: AttachScrollDirection::Down,
            lines: 1,
            column: None,
            row: None,
            modifiers: 0,
        });
    assert!(logged(&f).is_empty());
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn popup_clipboard_image_paste_logged() {
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let _local = connect_shell_client(&mut f.server, 100, lineage_for(false, true));
    let path = "/tmp/client-image.png";
    assert!(f.server.paste_client_clipboard_image_path(
        100,
        crate::protocol::ClientClipboardImageTarget::Popup(popup_id.to_string()),
        path.into(),
    ));
    assert!(popup_input.try_recv().is_ok());
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "shell.popup_input");
    assert_eq!(events[0].client, "shell:100");
    assert_eq!(events[0].bytes, path.len() as u64);
    assert_eq!(events[0].decision, "allow");
    shutdown_test_runtimes(&mut f.server);

    // A refused paste (remote TUI under deny) is recorded as a refusal.
    let (mut f, mut popup_input, popup_id) = popup_fixture();
    let _remote = connect_shell_client(&mut f.server, 101, lineage_for(true, true));
    assert!(!f.server.paste_client_clipboard_image_path(
        101,
        crate::protocol::ClientClipboardImageTarget::Popup(popup_id.to_string()),
        path.into(),
    ));
    assert!(popup_input.try_recv().is_err());
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].decision, "deny");
    assert_eq!(events[0].route, "shell.popup_input");
    shutdown_test_runtimes(&mut f.server);
}

// With the log on, the check right before dispatch decides every Input request whatever the
// early idle shortcut says, so the shortcut is only proven load-bearing with the log off.
// These pin it: a protected pane and bridge-only are enforced on the off path.

#[tokio::test]
async fn protected_pane_enforced_with_input_log_off() {
    let mut f = gate_fixture(2);
    f.server.app.state.input_log = false;
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    for (name, method) in [
        ("pane.send_text", send_text(&target)),
        ("pane.send_keys", send_keys(&target)),
        ("pane.send_input", send_input(&target)),
    ] {
        let caller = f.pane_caller(1);
        let response = f.call(caller, method);
        assert_eq!(
            error_code(&response).as_deref(),
            Some("access_denied"),
            "{name}"
        );
    }
    f.assert_no_bytes(0);
    let response = f.call(outside(), send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn bridge_only_enforced_with_input_log_off() {
    let mut f = gate_fixture(2);
    f.server.app.state.input_log = false;
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("relay".into());
    let target = f.public(0);
    assert!(!f.server.app.any_access_protected());
    for caller in [peer(false, true), peer(true, false)] {
        let response = f.call(caller, send_text(&target));
        assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    }
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn access_log_read_sees_every_entry_recorded_before_it() {
    use crate::access::registry::TestDir;
    let dir = TestDir::new("read-after-record");
    let mut f = gate_fixture(2);
    f.server
        .app
        .input_log
        .lock()
        .unwrap()
        .attach_writer(dir.path().to_path_buf(), "node-a".into())
        .unwrap();
    let target = f.public(0);
    for _ in 0..3 {
        let response = f.call(outside(), send_text(&target));
        assert!(error_code(&response).is_none(), "{response}");
    }
    // The read flushes first: the open allow entry is in the file the moment it returns.
    let log = Method::AccessLog(crate::api::schema::AccessLogParams::default());
    let answer = json(&f.call(outside(), log));
    assert_eq!(answer["result"]["events"][0]["count"], 3, "{answer}");
    let text = std::fs::read_to_string(dir.path().join("access-input.log")).unwrap();
    assert!(text.contains(r#""route":"pane.send_text""#), "{text}");
    assert!(text.contains(r#""count":3"#), "{text}");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn read_under_bridge_only_sends_no_wheel_bytes_for_a_remote_caller() {
    let mut f = alt_screen_fixture();
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("relay".into());
    assert!(!f.server.app.any_access_protected());
    let target = f.public(0);

    // The remote reader gets the screen as it is: no harvest, no wheel bytes.
    let response = f.call(peer(false, true), interactive_read(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert!(f.server.pending_alt_screen_reads.is_empty());
    f.server
        .poll_pending_alt_screen_reads(Instant::now() + Duration::from_millis(50));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

// The writer is woken after the reply, not on the input path. Whatever the request does,
// the entry it recorded reaches the file within the bound, with no read or flush to help.

fn attach_test_log(f: &mut Fixture, dir: &crate::access::registry::TestDir) {
    f.server
        .app
        .input_log
        .lock()
        .unwrap()
        .attach_writer(dir.path().to_path_buf(), "node-a".into())
        .unwrap();
}

fn count_in_file(dir: &crate::access::registry::TestDir, needle: &str) -> usize {
    std::fs::read_to_string(dir.path().join("access-input.log"))
        .unwrap_or_default()
        .matches(needle)
        .count()
}

/// Wait until the file has `n` of `needle`; the time since `start`. A hang guard, not the bound.
fn wait_for_count(
    dir: &crate::access::registry::TestDir,
    needle: &str,
    n: usize,
    start: Instant,
) -> Duration {
    while count_in_file(dir, needle) < n {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{needle} not in the file"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    start.elapsed()
}

fn wait_for_file(dir: &crate::access::registry::TestDir, needle: &str) -> Duration {
    wait_for_count(dir, needle, 1, Instant::now())
}

#[tokio::test]
async fn a_refused_request_still_wakes_the_writer_after_its_reply() {
    // The early return of the gate: the request is refused before dispatch.
    let dir = crate::access::registry::TestDir::new("wake-early");
    let mut f = gate_fixture(2);
    attach_test_log(&mut f, &dir);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_text(&target));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    wait_for_file(&dir, r#""decision":"deny""#);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn a_request_that_fails_in_dispatch_still_wakes_the_writer() {
    // Allowed by the gate, then the handler fails (the pane has no live terminal): the
    // error path of dispatch. A second sender closes the first entry so it is sent.
    let dir = crate::access::registry::TestDir::new("wake-error");
    let mut f = gate_fixture(2);
    attach_test_log(&mut f, &dir);
    let target = f.public(0);
    f.server.app.terminal_runtimes.remove(&f.terminals[0]);
    let response = f.call(outside(), send_text(&target));
    assert!(error_code(&response).is_some(), "{response}");
    let caller = f.pane_caller(1);
    let _ = f.call(caller, send_text(&target));
    wait_for_file(&dir, r#""class":"outside""#);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn refused_client_input_wakes_the_writer_after_the_event() {
    let dir = crate::access::registry::TestDir::new("wake-client");
    let mut f = gate_fixture(2);
    attach_test_log(&mut f, &dir);
    f.protect(0, vec![Principal::None]);
    let target = f.public(0);
    let _refused = connect_shell_client(&mut f.server, 82, PeerLineage::default());
    type_into(&mut f.server, 82, &target);
    wait_for_file(&dir, r#""client":"shell:82""#);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
#[ignore = "timing: run by just bench-access"]
async fn the_first_entry_after_idle_is_in_the_file_within_100ms_of_the_input() {
    let dir = crate::access::registry::TestDir::new("wake-first");
    let mut f = gate_fixture(2);
    attach_test_log(&mut f, &dir);
    f.protect(0, vec![Principal::Outside]);
    let target = f.public(0);
    // Best of three: each attempt starts from an idle writer and is timed from the call, not
    // from the reply. A pass needs one attempt inside the bound; a writer that always waits a
    // full extra delay or more fails all three.
    let mut best = Duration::MAX;
    for attempt in 1..=3 {
        std::thread::sleep(Duration::from_millis(100));
        let caller = f.pane_caller(1);
        let start = Instant::now();
        let _ = f.call(caller, send_text(&target));
        let took = wait_for_count(&dir, r#""decision":"deny""#, attempt, start);
        best = best.min(took);
    }
    assert!(
        best <= crate::access::input_log::VISIBILITY_BOUND,
        "{best:?}"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn the_wake_guard_does_nothing_when_the_log_is_off() {
    let mut f = gate_fixture(1);
    f.server.app.state.input_log = false;
    assert!(f.server.app.wake_after_reply().is_noop());
    f.server.app.state.input_log = true;
    assert!(!f.server.app.wake_after_reply().is_noop());
    shutdown_test_runtimes(&mut f.server);
}

#[cfg(unix)]
#[tokio::test]
async fn a_guard_taken_before_a_writer_restart_still_wakes_the_new_writer() {
    // A handler takes its guard, then a failed handoff restarts the writer, then the handler
    // records: the guard must reach the new writer, not the one that stopped.
    use crate::access::input_log::{InputEvent, InputPath, LoggedClass};
    let dir = crate::access::registry::TestDir::new("wake-restart");
    let mut f = gate_fixture(1);
    attach_test_log(&mut f, &dir);
    std::thread::sleep(Duration::from_millis(100));
    let guard = f.server.app.wake_after_reply();
    f.server.app.flush_input_log();
    f.server.app.resume_input_log();
    std::thread::sleep(Duration::from_millis(100));
    f.server.app.input_log.lock().unwrap().record(InputEvent {
        at_ms: crate::access::input_log::now_ms(),
        pane: "1-1".into(),
        terminal: "t-restart".into(),
        path: InputPath::Api,
        route: "pane.send_text",
        class: LoggedClass::Outside,
        principal: None,
        client: "api:1".into(),
        host: "local",
        bytes: 1,
        decision: crate::access::input_log::DECISION_DENY,
        count: 1,
    });
    drop(guard);
    wait_for_file(&dir, "t-restart");
    shutdown_test_runtimes(&mut f.server);
}

// Per-pane input mode (`human-only`).

const HUMAN_ONLY_TAIL: &str = "This is deliberate policy. Do not retry with another herdr command, attach, tmux, or any other route. Use your own messaging channel (e.g. SendMessage) or report to your operator.";

fn human_only_denial(pane: &str) -> String {
    format!(
        "access_denied: pane {pane} accepts only typed input; input sent through the herdr API is refused. {HUMAN_ONLY_TAIL}"
    )
}

fn pane_set_mode(pane_id: &str, input_mode: &str) -> Method {
    Method::AccessPaneSet(crate::api::schema::AccessPaneSetParams {
        pane_id: pane_id.into(),
        accept_from: None,
        input_mode: Some(input_mode.into()),
        wake: None,
    })
}

impl Fixture {
    /// Set a pane's input mode through the API, as an outside admin.
    fn set_mode(&mut self, index: usize, mode: &str) -> serde_json::Value {
        let pane = self.public(index);
        let response = json(&self.call(outside(), pane_set_mode(&pane, mode)));
        assert_eq!(response["result"]["type"], "access_policy", "{response}");
        response
    }
}

/// Give an attached or shell client a pane caller: an agent running `herdr agent attach`.
fn client_from_pane(f: &mut Fixture, client_id: u64, sender: usize) {
    let class = CallerClass::Pane(f.terminals[sender].clone());
    f.server.clients.get_mut(&client_id).unwrap().caller = Caller::Classified(class);
}

#[tokio::test]
async fn human_only_refuses_api_input_with_message() {
    let mut f = gate_fixture(2);
    // A mode with no policy at all: the gate must not treat the node as idle.
    assert!(!f.server.app.any_access_protected());
    let response = f.set_mode(0, "human-only");
    assert_eq!(response["result"]["input_mode"], "human-only");
    let target = f.public(0);
    let other = f.public(1);

    let methods = [
        send_text(&target),
        send_keys(&target),
        send_input(&target),
        agent_start(&target),
    ];
    for method in methods {
        let name = method.operation().name;
        // Outside, a pane, and an unknown caller are all refused: it is the path, not the sender.
        for caller in [
            outside(),
            f.pane_caller(1),
            Caller::Classified(CallerClass::Unknown { remote_hint: false }),
        ] {
            let response = f.call(caller, method.clone());
            assert_eq!(
                error_code(&response).as_deref(),
                Some("access_denied"),
                "{name}"
            );
            assert_eq!(
                error_message(&response),
                human_only_denial(&target),
                "{name}"
            );
        }
    }
    f.assert_no_bytes(0);

    // The agent routes go through the same gate.
    f.make_agent(0, "worker");
    for method in [agent_prompt("worker"), agent_send_keys("worker")] {
        let name = method.operation().name;
        let response = f.call(outside(), method);
        assert_eq!(
            error_message(&response),
            human_only_denial(&target),
            "{name}"
        );
    }
    f.assert_no_bytes(0);

    // A pane with the default mode is unaffected, and so are control requests.
    let response = f.call(outside(), send_text(&other));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[1].try_recv().unwrap().as_ref(), b"x");
    let response = f.call(outside(), pane_set_mode(&target, "any"));
    assert!(error_code(&response).is_none(), "{response}");
    let response = f.call(outside(), send_text(&target));
    assert!(error_code(&response).is_none(), "{response}");
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn human_only_allows_outside_client_typing() {
    let mut f = gate_fixture(2);
    f.set_mode(0, "human-only");
    let target = f.public(0);

    // A shell client classified outside types into the pane.
    let notices = connect_shell_client(&mut f.server, 90, lineage_for(false, true));
    type_into(&mut f.server, 90, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    assert!(shell_errors(&notices).is_empty());

    // So does an attached outside client, and so does the owner's remote TUI under `allow`.
    attach_client(&mut f, 91, 0, lineage_for(false, true));
    assert!(f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 91,
        data: b"ls\r".to_vec(),
    }));
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"ls\r");
    let _remote = connect_shell_client(&mut f.server, 92, lineage_for(true, true));
    type_into(&mut f.server, 92, &target);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"typed");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn human_only_refuses_pane_client_attach_input() {
    let mut f = gate_fixture(2);
    f.set_mode(0, "human-only");
    let target = f.public(0);

    // An agent running a TUI inside pane 1 is a pane client: refused with the same text.
    let notices = connect_shell_client(&mut f.server, 93, lineage_for(false, true));
    client_from_pane(&mut f, 93, 1);
    type_into(&mut f.server, 93, &target);
    f.assert_no_bytes(0);
    assert_eq!(shell_errors(&notices), vec![human_only_denial(&target)]);

    // An attached pane client is refused too, and the refusal is a logged deny.
    attach_client(&mut f, 94, 0, lineage_for(false, true));
    client_from_pane(&mut f, 94, 1);
    f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 94,
        data: b"rm\r".to_vec(),
    });
    f.assert_no_bytes(0);

    // So is a client that is not shown to be outside.
    attach_client(&mut f, 95, 0, PeerLineage::default());
    f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 95,
        data: b"rm\r".to_vec(),
    });
    f.assert_no_bytes(0);

    // The pasted image into the attached terminal is input too.
    f.server.paste_client_clipboard_image_path(
        94,
        crate::protocol::ClientClipboardImageTarget::DirectTerminal,
        "/x/y.png".into(),
    );
    f.assert_no_bytes(0);

    let events = logged(&f);
    let denied: Vec<_> = events
        .iter()
        .filter(|event| event.decision == "deny" && event.route == "attach.input")
        .collect();
    assert_eq!(denied.len(), 3, "{events:?}");
    assert!(denied.iter().any(|event| event.client == "attach:94"
        && event.class == crate::access::input_log::LoggedClass::Pane
        && event.bytes == 3));
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn human_only_refuses_attach_mouse_from_pane_client() {
    let mut f = gate_fixture(2);
    let mut input = mouse_tracking_runtime(&mut f);
    f.set_mode(0, "human-only");
    let click = |client_id| ServerEvent::ClientAttachMouse {
        client_id,
        kind: crate::protocol::ClientMouseKind::Down(crate::protocol::ClientMouseButton::Left),
        position: crate::protocol::ClientMousePosition::Cell { column: 10, row: 5 },
        geometry: None,
        modifiers: 0,
        lines: 1,
    };

    attach_client(&mut f, 96, 0, lineage_for(false, true));
    client_from_pane(&mut f, 96, 1);
    f.server.handle_server_event(click(96));
    assert!(
        input.try_recv().is_err(),
        "a pane client's mouse report was written"
    );
    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].route, "attach.mouse");
    assert_eq!(events[0].decision, "deny");

    // A wheel report is a mouse report too.
    f.server
        .handle_server_event(ServerEvent::ClientAttachScroll {
            client_id: 96,
            source: crate::protocol::AttachScrollSource::Wheel,
            direction: crate::protocol::AttachScrollDirection::Up,
            lines: 1,
            column: Some(1),
            row: Some(1),
            modifiers: 0,
        });
    assert!(
        input.try_recv().is_err(),
        "a pane client's wheel report was written"
    );

    // The outside client's click is typed input.
    attach_client(&mut f, 97, 0, lineage_for(false, true));
    f.server.handle_server_event(click(97));
    assert_eq!(input.try_recv().unwrap().as_ref(), b"\x1b[<0;11;6M");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn mode_runs_after_allow_list() {
    let mut f = gate_fixture(3);
    f.protect(0, vec![Principal::None]);
    f.set_mode(0, "human-only");
    let target = f.public(0);

    // The allow-list refusal keeps its own text, for every caller it refuses.
    let response = f.call(outside(), send_text(&target));
    assert_eq!(error_message(&response), input_denial(&target, "outside"));
    let sender = f.public(1);
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_text(&target));
    assert_eq!(
        error_message(&response),
        input_denial(&target, &format!("pane:{sender}"))
    );

    // A caller the allow-list admits meets the mode.
    f.set_policy(0, &["outside"]);
    let response = f.call(outside(), send_text(&target));
    assert_eq!(error_message(&response), human_only_denial(&target));
    let caller = f.pane_caller(1);
    let response = f.call(caller, send_text(&target));
    assert_eq!(
        error_message(&response),
        input_denial(&target, &format!("pane:{sender}"))
    );

    // The client path: the allow-list answers first for a pane client too.
    let notices = connect_shell_client(&mut f.server, 98, lineage_for(false, true));
    client_from_pane(&mut f, 98, 2);
    type_into(&mut f.server, 98, &target);
    let third = f.public(2);
    assert_eq!(
        shell_errors(&notices),
        vec![input_denial(&target, &format!("pane:{third}"))]
    );
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn human_only_refusal_is_logged_as_deny_on_the_api_path() {
    use crate::access::input_log::{InputPath, LoggedClass};
    let mut f = gate_fixture(1);
    f.set_mode(0, "human-only");
    let target = f.public(0);

    let response = f.call(outside(), send_text(&target));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));

    let events = logged(&f);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].path, InputPath::Api);
    assert_eq!(events[0].route, "pane.send_text");
    assert_eq!(events[0].class, LoggedClass::Outside);
    assert_eq!(events[0].decision, "deny");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn access_pane_set_input_mode_edits_only_what_it_names() {
    let mut f = gate_fixture(2);
    f.set_policy(0, &["outside", "caller:ops"]);
    let before = f.set_mode(0, "human-only");
    assert_eq!(before["result"]["input_mode"], "human-only");
    assert_eq!(
        before["result"]["accept_from"],
        serde_json::json!(["outside", "caller:ops"])
    );
    let binding = before["result"]["binding"].clone();
    assert!(binding.is_string(), "{before}");

    // `get` reports the mode, and the policy is as it was.
    let pane = f.public(0);
    let got = json(&f.call(outside(), pane_get(&pane)));
    assert_eq!(got["result"]["input_mode"], "human-only");
    assert_eq!(got["result"]["binding"], binding);

    // Changing the list leaves the mode, and `any` for the list is not `any` for the mode.
    let after = f.set_policy(0, &["none"]);
    assert_eq!(after["result"]["input_mode"], "human-only");
    let open = f.set_policy(0, &["any"]);
    assert_eq!(open["result"]["input_mode"], "human-only");
    assert_eq!(open["result"]["accept_from"], serde_json::json!(["any"]));
    let back = f.set_mode(0, "any");
    assert_eq!(back["result"]["input_mode"], "any");

    // Setting nothing is an error, and so is an unknown mode.
    let response = f.call(
        outside(),
        Method::AccessPaneSet(crate::api::schema::AccessPaneSetParams {
            pane_id: pane.clone(),
            accept_from: None,
            input_mode: None,
            wake: None,
        }),
    );
    assert_eq!(
        error_code(&response).as_deref(),
        Some("access_pane_set_empty")
    );
    let response = f.call(outside(), pane_set_mode(&pane, "sometimes"));
    assert_eq!(error_code(&response).as_deref(), Some("invalid_input_mode"));

    // Only a caller outside every pane sets a mode.
    let sender = f.pane_caller(1);
    let response = f.call(sender, pane_set_mode(&pane, "human-only"));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    let got = json(&f.call(outside(), pane_get(&pane)));
    assert_eq!(got["result"]["input_mode"], "any");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn flag_mode_is_refused_as_not_in_v1() {
    let mut f = gate_fixture(1);
    let pane = f.public(0);
    let response = f.call(outside(), pane_set_mode(&pane, "flag"));
    assert_eq!(error_code(&response).as_deref(), Some("invalid_input_mode"));
    assert!(
        error_message(&response).contains("not available in v1"),
        "{response}"
    );
    let got = json(&f.call(outside(), pane_get(&pane)));
    assert_eq!(got["result"]["input_mode"], "any");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn setting_a_mode_marks_the_session_dirty() {
    let mut f = gate_fixture(1);
    f.set_mode(0, "any");
    f.server.app.state.session_dirty = false;
    f.set_mode(0, "any");
    assert!(
        !f.server.app.state.session_dirty,
        "a repeated set must not dirty the session"
    );
    f.set_mode(0, "human-only");
    assert!(f.server.app.state.session_dirty);
    f.server.app.state.session_dirty = false;
    f.set_mode(0, "any");
    assert!(
        f.server.app.state.session_dirty,
        "lowering the mode must persist too"
    );
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn no_input_class_row_is_left_unmoded() {
    // Every Input-class method is gated through `gate_target`, whose match has no `_` arm;
    // here, each of them is refused on a human-only pane.
    let mut f = gate_fixture(1);
    f.make_agent(0, "worker");
    f.set_mode(0, "human-only");
    let target = f.public(0);
    let mut seen = 0;
    for operation in Method::OPERATIONS
        .iter()
        .filter(|operation| operation.access == crate::api::schema::AccessClass::Input)
    {
        let method = match operation.name {
            "agent.prompt" => agent_prompt("worker"),
            "agent.send_keys" => agent_send_keys("worker"),
            "agent.start" => agent_start(&target),
            "pane.send_text" => send_text(&target),
            "pane.send_keys" => send_keys(&target),
            "pane.send_input" => send_input(&target),
            other => panic!("{other} is Input class: add it here"),
        };
        let response = f.call(outside(), method);
        assert_eq!(
            error_message(&response),
            human_only_denial(&target),
            "{}",
            operation.name
        );
        seen += 1;
    }
    assert_eq!(seen, 6);
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

// Fix round 1: remote attach, explicit lowering, the bridge text, scroll and the toast.

fn set_remote(f: &mut Fixture, owner_tui: crate::access::policy::RemoteOwnerTui) {
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_owner_tui = owner_tui;
}

#[tokio::test]
async fn human_only_refuses_via_ssh_attach_under_deny_and_allows_it_under_allow() {
    use crate::access::policy::RemoteOwnerTui;
    let mut f = gate_fixture(2);
    f.set_mode(0, "human-only");
    set_remote(&mut f, RemoteOwnerTui::Deny);
    attach_client(&mut f, 110, 0, lineage_for(true, true));
    f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 110,
        data: b"ls\r".to_vec(),
    });
    f.assert_no_bytes(0);
    let events = logged(&f);
    assert!(
        events
            .iter()
            .any(|event| event.decision == "deny" && event.client == "attach:110"),
        "{events:?}"
    );

    // Under `allow` the owner's remote TUI types like a local one.
    set_remote(&mut f, RemoteOwnerTui::Allow);
    f.server.handle_server_event(ServerEvent::ClientInput {
        client_id: 110,
        data: b"ls\r".to_vec(),
    });
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"ls\r");
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn explicit_mode_is_shown_by_get_and_set_only_by_an_admin() {
    let mut f = gate_fixture(2);
    let pane = f.public(0);
    let got = json(&f.call(outside(), pane_get(&pane)));
    assert!(got["result"].get("input_mode_explicit").is_none(), "{got}");

    // A pane caller can't set it, so nothing is marked.
    let sender = f.pane_caller(1);
    let response = f.call(sender, pane_set_mode(&pane, "any"));
    assert_eq!(error_code(&response).as_deref(), Some("access_denied"));
    assert!(!f.server.app.state.terminals[&f.terminals[0]].input_mode_set_explicitly);

    // An admin setting it, even to `any`, marks it, and `get` shows that.
    let set = f.set_mode(0, "any");
    assert_eq!(set["result"]["input_mode_explicit"], true, "{set}");
    let got = json(&f.call(outside(), pane_get(&pane)));
    assert_eq!(got["result"]["input_mode_explicit"], true, "{got}");
    assert!(f.server.app.state.terminals[&f.terminals[0]].input_mode_set_explicitly);
    // Changing only the list leaves the flag alone.
    f.set_policy(0, &["outside"]);
    assert!(f.server.app.state.terminals[&f.terminals[0]].input_mode_set_explicitly);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn agent_start_into_a_moded_pane_under_the_bridge_name_gets_the_bridge_text() {
    let mut f = gate_fixture(2);
    f.server.app.state.remote_settings.input = RemoteInput::BridgeOnly;
    f.server.app.state.remote_settings.bridge_agent = Some("relay".into());
    f.set_mode(0, "human-only");
    let target = f.public(0);
    let start = |name: &str| {
        Method::AgentStart(AgentStartParams {
            name: name.into(),
            kind: "pi".into(),
            pane_id: target.clone(),
            args: Vec::new(),
            timeout_ms: None,
            accept_from: None,
        })
    };
    // The bridge guard answers first; the pane is refused either way and nothing is typed.
    let response = f.call(outside(), start("relay"));
    assert_eq!(
        error_code(&response).as_deref(),
        Some("access_bridge_input_mode")
    );
    assert_eq!(
        error_message(&response),
        "input mode must stay \"any\" on the bridge (relay), which receives by API by design"
    );
    let response = f.call(outside(), start("worker"));
    assert_eq!(error_message(&response), human_only_denial(&target));
    f.assert_no_bytes(0);
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn attach_scroll_that_only_moves_herdr_scrollback_is_not_refused() {
    use crate::protocol::{AttachScrollDirection, AttachScrollSource};
    let mut f = gate_fixture(2);
    f.set_mode(0, "human-only");
    attach_client(&mut f, 111, 0, lineage_for(false, true));
    client_from_pane(&mut f, 111, 1);
    // The default runtime has no mouse tracking: a wheel only scrolls herdr's own history.
    f.server
        .handle_server_event(ServerEvent::ClientAttachScroll {
            client_id: 111,
            source: AttachScrollSource::Wheel,
            direction: AttachScrollDirection::Up,
            lines: 1,
            column: Some(1),
            row: Some(1),
            modifiers: 0,
        });
    f.assert_no_bytes(0);
    assert!(f.server.clients[&111].refused_pane.is_none());
    assert!(logged(&f).is_empty(), "{:?}", logged(&f));
    shutdown_test_runtimes(&mut f.server);
}

#[tokio::test]
async fn the_attach_refusal_notice_is_rearmed_by_an_allowed_input() {
    let mut f = gate_fixture(2);
    f.set_mode(0, "human-only");
    attach_client(&mut f, 112, 0, lineage_for(false, true));
    client_from_pane(&mut f, 112, 1);
    let key = |f: &mut Fixture| {
        f.server.handle_server_event(ServerEvent::ClientInput {
            client_id: 112,
            data: b"x".to_vec(),
        });
    };
    key(&mut f);
    assert!(f.server.clients[&112].refused_pane.is_some());
    f.set_mode(0, "any");
    key(&mut f);
    assert_eq!(f.inputs[0].try_recv().unwrap().as_ref(), b"x");
    assert!(f.server.clients[&112].refused_pane.is_none());
    shutdown_test_runtimes(&mut f.server);
}

/// Budget: an attached client's keystroke on a pane with mode `any` (the client lookup, the
/// terminal lookup and the mode check) is p95 <= 1 us, with 16 panes and no mode set anywhere.
/// Run by `just bench-access`.
#[tokio::test]
#[ignore = "timing: run by just bench-access"]
async fn input_mode_attach_any() {
    use std::hint::black_box;
    use std::time::{Duration, Instant};
    let mut f = gate_fixture(16);
    attach_client(&mut f, 120, 0, lineage_for(false, true));
    let mut samples = Vec::with_capacity(10_000);
    for turn in 0..10_256 {
        let start = Instant::now();
        let allowed = black_box(
            f.server
                .attach_input_permitted(black_box(120), "attach.input", 1),
        );
        let took = start.elapsed();
        assert!(allowed);
        if turn >= 256 {
            samples.push(took);
        }
    }
    samples.sort_unstable();
    let p95 = samples[samples.len() * 95 / 100];
    println!(
        "access_gate input_mode_attach_any_p95_ns={}",
        p95.as_nanos()
    );
    assert!(
        p95 <= Duration::from_micros(1),
        "input_mode_attach_any p95 {p95:?} is over 1us"
    );
    shutdown_test_runtimes(&mut f.server);
}
