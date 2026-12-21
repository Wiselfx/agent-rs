use mini_swe_agent::{
    Json, Map, Result,
    agents::{DefaultAgent, compaction},
    config::{get_config_from_spec, key_value_spec_to_nested_dict, recursive_merge},
    content::get_content_string,
    environments::{CommandOutput, Environment, LocalEnvironment, check_finished},
    error::ErrorKind,
    models::{
        DeterministicModel, DeterministicStyle,
        actions::{
            expand_multimodal_content, format_toolcall_observation_messages, parse_regex_actions,
            parse_toolcall_actions, parse_toolcall_actions_response, prepare_messages,
            set_cache_control,
        },
    },
    template::render,
};
use serde_json::json;
use std::time::{Duration, Instant};

fn deterministic(outputs: Vec<Json>) -> DeterministicModel {
    DeterministicModel::new(
        DeterministicStyle::Text,
        Map::from_iter([
            ("outputs".into(), json!(outputs)),
            ("cost_per_call".into(), json!(0.0)),
        ]),
    )
}

fn output(content: &str, command: &str) -> Json {
    json!({"role":"assistant","content":content,"extra":{"actions":[{"command":command}],"cost":0.0,"timestamp":0.0}})
}

#[test]
fn config_specs_merge_like_python() {
    let nested = key_value_spec_to_nested_dict("model.model_kwargs.temperature=0.5").unwrap();
    assert_eq!(nested["model"]["model_kwargs"]["temperature"], json!(0.5));
    let merged = recursive_merge([
        json!({"a":{"x":1,"y":2},"b":1}),
        json!({"a":{"y":3},"b":{"nested":true}}),
    ]);
    assert_eq!(merged, json!({"a":{"x":1,"y":3},"b":{"nested":true}}));
}

#[test]
fn strict_templates_and_builtin_observation() {
    assert!(render("{{ missing }}", &Map::new()).is_err());
    let config = get_config_from_spec("mini.yaml").unwrap();
    let template = config["model"]["observation_template"].as_str().unwrap();
    let mut vars = Map::new();
    vars.insert(
        "output".into(),
        json!({"returncode":0,"output":"hello","exception_info":""}),
    );
    assert_eq!(
        render(template, &vars).unwrap(),
        "{\n  \"returncode\": 0,\n  \"output\": \"hello\"\n}"
    );
    let mut vars = Map::new();
    vars.insert(
        "output".into(),
        json!({"returncode":1,"output":"x".repeat(10001),"exception_info":"boom"}),
    );
    let rendered = render(template, &vars).unwrap();
    assert!(rendered.contains("output_head"));
    assert!(rendered.contains("elided_chars"));
    assert!(rendered.contains("exception_info"));
}

#[test]
fn local_environment_executes_and_detects_submission() {
    let mut env = LocalEnvironment::new(Map::from_iter([
        ("env".into(), json!({"RUST_PORT_TEST":"yes"})),
        ("timeout".into(), json!(5)),
    ]));
    let result = env
        .execute(
            &json!({"command":"printf out; printf err >&2; printf \"$RUST_PORT_TEST\""}),
            "",
            None,
        )
        .unwrap();
    assert_eq!(result.returncode, 0);
    assert_eq!(result.output, "outerryes");
    let result = env.execute(&json!({"command":"exit 7"}), "", None).unwrap();
    assert_eq!(result.returncode, 7);
    let error = env
        .execute(
            &json!({"command":"echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT; printf patch"}),
            "",
            None,
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Submitted);
    assert_eq!(error.messages[0]["extra"]["submission"], json!("patch"));
    let timeout = env
        .execute(&json!({"command":"sleep 2"}), "", Some(1))
        .unwrap();
    assert_eq!(timeout.returncode, -1);
    assert_eq!(
        timeout.extra.as_ref().unwrap()["exception_type"],
        json!("TimeoutExpired")
    );
    let error = check_finished(&CommandOutput::success(
        " \tCOMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT\rpatch\r\nnext".into(),
        0,
    ))
    .unwrap_err();
    assert_eq!(
        error.messages[0]["extra"]["submission"],
        json!("patch\r\nnext")
    );
}

#[test]
fn toolcall_and_text_action_parsing() {
    let calls = json!([{"id":"call_1","type":"function","function":{"name":"bash","arguments":"{\"command\":\"ls\"}"}}]).as_array().unwrap().clone();
    let actions = parse_toolcall_actions(&calls, "{{ error }}", Some(&json!("stop"))).unwrap();
    assert_eq!(
        json!(actions),
        json!([{"command":"ls","tool_call_id":"call_1"}])
    );
    let error = parse_toolcall_actions(&[], "{{ error }}", None).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Format);
    assert!(
        error.messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("No tool calls")
    );
    let actions = parse_regex_actions(
        "thought\n```mswea_bash_command\n echo hi \n```",
        r"```mswea_bash_command\s*\n(.*?)\n```",
        "{{error}}",
        None,
    )
    .unwrap();
    assert_eq!(json!(actions), json!([{"command":"echo hi"}]));
    let error = parse_regex_actions(
        "none",
        r"```mswea_bash_command\s*\n(.*?)\n```",
        "{{error}}",
        None,
    )
    .unwrap_err();
    assert_eq!(error.messages[0]["extra"]["n_actions"], json!(0));
    let response_calls = json!([{"type":"function_call","call_id":"r1","name":"bash","arguments":"{\"command\":\"pwd\"}"}]).as_array().unwrap().clone();
    assert_eq!(
        json!(parse_toolcall_actions_response(&response_calls, "{{error}}", None).unwrap()),
        json!([{"command":"pwd","tool_call_id":"r1"}])
    );
}

#[test]
fn observations_preserve_tool_ids_and_padding() {
    let actions =
        json!([{"command":"one","tool_call_id":"a"},{"command":"two","tool_call_id":"b"}])
            .as_array()
            .unwrap()
            .clone();
    let outputs = vec![mini_swe_agent::environments::CommandOutput::success(
        "ok".into(),
        0,
    )];
    let messages = format_toolcall_observation_messages(
        &actions,
        &outputs,
        "{{output.returncode}}:{{output.output}}",
        &Map::new(),
        "",
    )
    .unwrap();
    assert_eq!(messages[0]["role"], json!("tool"));
    assert_eq!(messages[0]["tool_call_id"], json!("a"));
    assert_eq!(messages[1]["content"], json!("-1:"));
    assert_eq!(
        messages[1]["extra"]["exception_info"],
        json!("action was not executed")
    );
    let response = mini_swe_agent::models::actions::format_toolcall_observation_messages_impl(
        &actions,
        &outputs,
        "{{output.output}}",
        &Map::new(),
        "",
        true,
    )
    .unwrap();
    assert_eq!(response[0]["type"], json!("function_call_output"));
    assert_eq!(response[0]["call_id"], json!("a"));
}

#[test]
fn multimodal_and_cache_control_are_structural() {
    let expanded = expand_multimodal_content(json!("before<MSWEA_MULTIMODAL_CONTENT><CONTENT_TYPE>image_url</CONTENT_TYPE>https://img</MSWEA_MULTIMODAL_CONTENT>after"), r"(?s)<MSWEA_MULTIMODAL_CONTENT><CONTENT_TYPE>(.+?)</CONTENT_TYPE>(.+?)</MSWEA_MULTIMODAL_CONTENT>").unwrap();
    assert_eq!(expanded[0]["text"], json!("before"));
    assert_eq!(expanded[1]["image_url"]["url"], json!("https://img"));
    assert_eq!(expanded[2]["text"], json!("after"));
    let plain = expand_multimodal_content(json!("plain"), r"<x>(.*?)</x>").unwrap();
    assert_eq!(plain, json!([{"type":"text","text":"plain"}]));
    let messages = vec![
        json!({"role":"system","content":"sys"}),
        json!({"role":"user","content":"task"}),
        json!({"role":"assistant","content":"reply"}),
        json!({"role":"user","content":"obs"}),
    ];
    let cached = set_cache_control(messages.clone(), Some("default_end")).unwrap();
    assert!(cached[1]["content"][0]["cache_control"].is_object());
    assert!(cached[3]["content"][0]["cache_control"].is_object());
    assert!(cached[0]["content"][0].get("cache_control").is_none());
    let prepared = prepare_messages(
        &[json!({"role":"user","content":"x","extra":{"secret":true}})],
        None,
    )
    .unwrap();
    assert!(prepared[0].get("extra").is_none());
}

#[test]
fn content_display_supports_all_wire_formats() {
    assert_eq!(
        get_content_string(&json!({"role":"assistant","content":"hello"})),
        "hello"
    );
    assert_eq!(
        get_content_string(
            &json!({"tool_calls":[{"function":{"arguments":"{\"command\":\"ls\"}"}}]})
        ),
        "```\nls\n```"
    );
    assert_eq!(
        get_content_string(
            &json!({"content":[{"type":"tool_result","content":"{\"returncode\":0,\"output\":\"ok\"}"}]})
        ),
        "<returncode>\n0\n<output>\nok"
    );
    assert_eq!(
        get_content_string(
            &json!({"output":[{"type":"function_call","arguments":"{\"command\":\"pwd\"}"}]})
        ),
        "```\npwd\n```"
    );
}

#[test]
fn default_agent_runs_to_submission_and_saves_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.traj.json");
    let model = deterministic(vec![
        output("inspect", "echo hi"),
        output(
            "finish",
            "echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT; printf patch",
        ),
    ]);
    let config = Map::from_iter([
        ("system_template".into(), json!("S:{{task}}")),
        ("instance_template".into(), json!("I:{{task}}")),
        ("cost_limit".into(), json!(0.0)),
        ("output_path".into(), json!(path.to_string_lossy())),
    ]);
    let mut agent = DefaultAgent::new(
        Box::new(model),
        Box::new(LocalEnvironment::new(Map::new())),
        config,
    )
    .unwrap();
    let info = agent.run("fix it".into(), Map::new()).unwrap();
    assert_eq!(info["exit_status"], json!("Submitted"));
    assert_eq!(info["submission"], json!("patch"));
    assert_eq!(agent.n_calls, 2);
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["trajectory_format"], json!("mini-swe-agent-1.1"));
    assert_eq!(saved["messages"][0]["content"], json!("S:fix it"));
    assert_eq!(saved["messages"][1]["content"], json!("I:fix it"));
    assert_eq!(saved["info"]["model_stats"]["api_calls"], json!(2));
    assert!(
        saved["info"]["config"]["environment_type"]
            .as_str()
            .unwrap()
            .ends_with("LocalEnvironment")
    );
}

#[test]
fn limits_end_cleanly() {
    let model = deterministic(vec![output("unused", "echo no")]);
    let config = Map::from_iter([
        ("system_template".into(), json!("s")),
        ("instance_template".into(), json!("{{task}}")),
        ("step_limit".into(), json!(1)),
        ("cost_limit".into(), json!(0.0)),
    ]);
    let mut agent = DefaultAgent::new(
        Box::new(model),
        Box::new(LocalEnvironment::new(Map::new())),
        config,
    )
    .unwrap();
    let info = agent.run("task".into(), Map::new()).unwrap();
    assert_eq!(info["exit_status"], json!("LimitsExceeded"));
    assert_eq!(agent.messages.last().unwrap()["role"], json!("exit"));
}

#[test]
fn default_submission_matches_upstream() {
    let model = || {
        DeterministicModel::new(
            DeterministicStyle::Toolcall,
            Map::from_iter([
                ("outputs".into(), json!([])),
                ("cost_per_call".into(), json!(0.0)),
                ("observation_template".into(), json!("{{output.output}}")),
            ]),
        )
    };
    let message = json!({
        "role":"assistant","content":null,
        "extra":{"actions":[
            {"command":"printf partial","tool_call_id":"a"},
            {"command":"echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT; printf done","tool_call_id":"b"}
        ]}
    });
    let mut default = DefaultAgent::new(
        Box::new(model()),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
        ]),
    )
    .unwrap();
    let error = default.execute_actions(&message).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Submitted);
    assert!(default.messages.is_empty());
}

#[test]
fn rejections_keep_tool_response_pairing() {
    let model = DeterministicModel::new(
        DeterministicStyle::Toolcall,
        Map::from_iter([
            (
                "outputs".into(),
                json!([
                    {"role":"assistant","content":null,"extra":{"actions":[{"command":"echo no","tool_call_id":"a"}]}},
                    {"role":"assistant","content":null,"extra":{"actions":[{"command":"echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT","tool_call_id":"b"}]}},
                    {"role":"assistant","content":null,"extra":{"actions":[{"command":"echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT","tool_call_id":"c"}]}}
                ]),
            ),
            ("cost_per_call".into(), json!(0.0)),
        ]),
    );
    let mut agent = DefaultAgent::new(
        Box::new(model),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
        ]),
    )
    .unwrap();
    let mut reject_action = true;
    agent.set_action_hook(move |_| {
        if reject_action {
            reject_action = false;
            Err(mini_swe_agent::control::user_interruption("no", false))
        } else {
            Ok(())
        }
    });
    let mut reject_submission = true;
    agent.set_submit_hook(move || {
        if reject_submission {
            reject_submission = false;
            Err(mini_swe_agent::control::user_interruption(
                "keep going",
                false,
            ))
        } else {
            Ok(())
        }
    });

    let info = agent.run("task".into(), Map::new()).unwrap();
    assert_eq!(info["exit_status"], json!("Submitted"));
    let model = agent
        .model
        .as_any()
        .downcast_ref::<DeterministicModel>()
        .unwrap();
    for (query_index, call_id) in [(1, "a"), (2, "b")] {
        let observation = model.query_inputs[query_index]
            .iter()
            .find(|message| {
                message["role"] == json!("tool") && message["tool_call_id"] == json!(call_id)
            })
            .expect("rejected tool call needs an observation before the next query");
        assert_eq!(
            observation["extra"]["exception_info"],
            json!("action was not executed")
        );
    }
}

#[test]
#[cfg(unix)]
fn local_timeout_covers_pipe_drain_and_kills_grandchildren() {
    let mut env = LocalEnvironment::new(Map::new());
    let started = Instant::now();
    let result = env
        .execute(
            &json!({"command":"printf partial; sleep 10 & exit 0"}),
            "",
            Some(1),
        )
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(result.returncode, -1);
    assert_eq!(result.output, "partial");
    assert_eq!(
        result.extra.as_ref().unwrap()["exception_type"],
        json!("TimeoutExpired")
    );
}

fn compaction_agent(summary: &str) -> DefaultAgent {
    let model = DeterministicModel::new(
        DeterministicStyle::Text,
        Map::from_iter([
            (
                "outputs".into(),
                json!([output("next", "echo next"), output("later", "echo later")]),
            ),
            ("cost_per_call".into(), json!(1.0)),
            ("query_text_output".into(), json!(summary)),
            ("context_window".into(), json!(100)),
        ]),
    );
    let mut agent = DefaultAgent::new(
        Box::new(model),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
            ("cost_limit".into(), json!(0.0)),
            ("context".into(), json!({"threshold":0.9})),
        ]),
    )
    .unwrap();
    agent.messages = vec![
        json!({"role":"system","content":"s"}),
        json!({"role":"user","content":"task"}),
        json!({"role":"assistant","content":"old","extra":{"response":{"usage":{"total_tokens":1000}}}}),
    ];
    agent
}

#[test]
fn compaction_is_non_destructive_and_empty_summaries_skip_it() {
    let mut agent = compaction_agent("summary text");
    let original = agent.messages[2].clone();
    let raw_history = agent.messages.clone();
    agent.query().unwrap();
    assert_eq!(agent.messages[2], original);
    assert_eq!(
        agent.messages[3]["extra"]["compaction"]["replaced_messages"],
        json!([2, 3])
    );
    assert!(agent.messages[3]["extra"]["compaction"]["request"].is_object());
    assert!(agent.messages[3]["extra"]["compaction"]["response"].is_object());
    assert!(get_content_string(&agent.messages[3]).contains("summary text"));
    assert_eq!(agent.context_start, 3);
    assert_eq!(agent.n_compactions, 1);
    assert_eq!(agent.n_calls, 2);
    assert_eq!(agent.cost, 1.0);
    assert_eq!(
        agent.serialize()["info"]["context"],
        json!({"start":3,"n_compactions":1})
    );
    let model = agent
        .model
        .as_any()
        .downcast_ref::<DeterministicModel>()
        .unwrap();
    assert_eq!(model.query_text_inputs.len(), 1);
    assert_eq!(model.query_text_inputs[0][..3], raw_history);
    assert_eq!(
        model.query_inputs[0],
        vec![
            agent.messages[0].clone(),
            agent.messages[1].clone(),
            agent.messages[3].clone()
        ]
    );

    let mut agent = compaction_agent("  ");
    let original = agent.messages.clone();
    agent.query().unwrap();
    assert_eq!(agent.messages[..3], original);
    assert_eq!(agent.context_start, 2);
    assert_eq!(agent.n_compactions, 0);
    assert_eq!(agent.n_calls, 2);
    assert_eq!(agent.cost, 1.0);
    assert!(
        agent
            .messages
            .iter()
            .all(|message| message.pointer("/extra/compaction").is_none())
    );
}

#[test]
fn full_and_truncate_context_select_messages_at_query_time() {
    let initial = vec![
        json!({"role":"system","content":"s"}),
        json!({"role":"user","content":"task"}),
        json!({"role":"assistant","content":"first","extra":{"response":{"usage":{"total_tokens":1000}}}}),
        json!({"role":"user","content":"observation"}),
        json!({"role":"assistant","content":"latest","extra":{"response":{"usage":{"total_tokens":1000}}}}),
    ];
    let make_agent = |context: Json| {
        let model = DeterministicModel::new(
            DeterministicStyle::Text,
            Map::from_iter([
                ("outputs".into(), json!([output("next", "echo next")])),
                ("cost_per_call".into(), json!(0.0)),
                ("context_window".into(), json!(100)),
            ]),
        );
        let mut agent = DefaultAgent::new(
            Box::new(model),
            Box::new(LocalEnvironment::new(Map::new())),
            Map::from_iter([
                ("system_template".into(), json!("s")),
                ("instance_template".into(), json!("{{task}}")),
                ("cost_limit".into(), json!(0.0)),
                ("context".into(), context),
            ]),
        )
        .unwrap();
        agent.messages = initial.clone();
        agent
    };

    let mut full = make_agent(json!({"context_class":"full"}));
    full.query().unwrap();
    assert_eq!(full.n_compactions, 0);
    assert_eq!(full.n_truncations, 0);
    let model = full
        .model
        .as_any()
        .downcast_ref::<DeterministicModel>()
        .unwrap();
    assert_eq!(model.query_inputs[0], initial);

    let mut truncate = make_agent(json!({
        "context_class":"truncate","threshold":0.9,"keep_ratio":0.0
    }));
    truncate.query().unwrap();
    assert_eq!(truncate.context_start, 4);
    assert_eq!(truncate.n_truncations, 1);
    assert_eq!(truncate.messages[..5], initial);
    assert_eq!(
        truncate.serialize()["info"]["context"],
        json!({"start":4,"n_truncations":1})
    );
    let model = truncate
        .model
        .as_any()
        .downcast_ref::<DeterministicModel>()
        .unwrap();
    assert_eq!(
        model.query_inputs[0],
        vec![initial[0].clone(), initial[1].clone(), initial[4].clone()]
    );
    assert_eq!(compaction::find_truncation_start(&initial, 4, 0), None);
}

#[test]
fn run_propagates_save_failures() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let model = deterministic(vec![output(
        "finish",
        "echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT; printf done",
    )]);
    let mut agent = DefaultAgent::new(
        Box::new(model),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
            ("cost_limit".into(), json!(0.0)),
            ("output_path".into(), json!(target.to_string_lossy())),
        ]),
    )
    .unwrap();
    assert!(agent.run("task".into(), Map::new()).is_err());
}

#[test]
fn format_errors_have_upstream_history_shape_cost_and_cap() {
    let make_agent = |cost_limit: f64, max_errors: u64| {
        let model = DeterministicModel::new(
            DeterministicStyle::Toolcall,
            Map::from_iter([
                (
                    "outputs".into(),
                    json!([{"_format_error":true},{"_format_error":true},{"_format_error":true}]),
                ),
                ("cost_per_call".into(), json!(1.0)),
            ]),
        );
        DefaultAgent::new(
            Box::new(model),
            Box::new(LocalEnvironment::new(Map::new())),
            Map::from_iter([
                ("system_template".into(), json!("s")),
                ("instance_template".into(), json!("{{task}}")),
                ("cost_limit".into(), json!(cost_limit)),
                ("max_consecutive_format_errors".into(), json!(max_errors)),
            ]),
        )
        .unwrap()
    };

    let mut capped = make_agent(0.0, 2);
    let info = capped.run("task".into(), Map::new()).unwrap();
    assert_eq!(info["exit_status"], json!("RepeatedFormatError"));
    assert_eq!(capped.n_calls, 2);
    assert_eq!(capped.cost, 2.0);
    assert_eq!(capped.n_consecutive_format_errors, 2);
    assert_eq!(capped.messages.len(), 5);
    assert!(
        capped.messages[2..4]
            .iter()
            .all(|message| message["role"] == json!("user")
                && message["extra"]["interrupt_type"] == json!("FormatError")
                && message["extra"]["cost"] == json!(1.0)
                && message["extra"]["response"].is_object())
    );
    assert!(
        capped
            .messages
            .iter()
            .all(|message| message["role"] != json!("assistant"))
    );

    let mut billed = make_agent(2.5, 0);
    let info = billed.run("task".into(), Map::new()).unwrap();
    assert_eq!(info["exit_status"], json!("LimitsExceeded"));
    assert_eq!(billed.n_calls, 3);
    assert_eq!(billed.cost, 3.0);
}

#[test]
fn context_usage_accepts_numeric_total_tokens() {
    let message = json!({
        "role":"assistant",
        "extra":{"response":{"usage":{"total_tokens":7.0}}}
    });
    assert_eq!(compaction::get_total_tokens(&message), Some(7));
}

#[test]
fn context_state_round_trip_preserves_selection_and_replaced_indices() {
    let mut original = compaction_agent("summary");
    original.query().unwrap();
    let saved = original.serialize();
    let saved_messages = saved["messages"].as_array().unwrap().clone();
    assert_eq!(
        saved["info"]["context"],
        json!({"start":3,"n_compactions":1})
    );

    // Rebuild the context state the way upstream context.serialize/deserialize does.
    let mut resumed = compaction_agent("resumed summary");
    resumed.context_start = saved["info"]["context"]["start"].as_u64().unwrap() as usize;
    resumed.n_compactions = saved["info"]["context"]["n_compactions"].as_u64().unwrap();
    resumed.messages = saved_messages.clone();
    resumed.model.config_mut()["outputs"][0]["extra"]["response"] =
        json!({"usage":{"total_tokens":1000}});
    resumed.query().unwrap();

    let model = resumed
        .model
        .as_any()
        .downcast_ref::<DeterministicModel>()
        .unwrap();
    let expected = vec![
        saved_messages[0].clone(),
        saved_messages[1].clone(),
        saved_messages[3].clone(),
        saved_messages[4].clone(),
    ];
    assert_eq!(model.query_inputs[0], expected);
    assert_eq!(resumed.context_start, 3);
    assert_eq!(resumed.n_compactions, 1);

    resumed.query().unwrap();
    assert_eq!(
        resumed.messages[6]["extra"]["compaction"]["replaced_messages"],
        json!([3, 6])
    );
    assert_eq!(resumed.context_start, 6);
    assert_eq!(resumed.n_compactions, 2);

    let truncate_state = json!({"start":4,"n_truncations":2});
    resumed.context_start = truncate_state["start"].as_u64().unwrap() as usize;
    resumed.n_truncations = truncate_state["n_truncations"].as_u64().unwrap();
    resumed.n_compactions = 0;
    assert_eq!(resumed.context_start, 4);
    assert_eq!(resumed.n_truncations, 2);
    assert_eq!(resumed.n_compactions, 0);
}

#[test]
fn unknown_context_class_is_rejected_at_construction() {
    let error = DefaultAgent::new(
        Box::new(deterministic(vec![])),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
            ("context".into(), json!({"context_class":"does_not_exist"})),
        ]),
    )
    .err()
    .unwrap();
    assert!(error.to_string().contains("Unknown context type"));
}

#[test]
fn textbased_model_class_is_selected_and_multiline_actions_parse() {
    let model = mini_swe_agent::models::get_model(Map::from_iter([
        ("model_name".into(), json!("gpt-4")),
        ("model_class".into(), json!("litellm_textbased")),
    ]))
    .unwrap();
    let model_type = model.serialize()["info"]["config"]["model_type"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        model_type,
        "minisweagent.models.litellm_textbased_model.LitellmTextbasedModel"
    );

    let actions = parse_regex_actions(
        "Thought.\n```mswea_bash_command\necho one\necho two\n```",
        r"```mswea_bash_command\s*\n(.*?)\n```",
        "fmt",
        None,
    )
    .unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["command"], json!("echo one\necho two"));
}

#[test]
fn malformed_actions_are_passed_to_default_environment() {
    let message =
        json!({"role":"assistant","content":null,"extra":{"actions":[{"tool_call_id":"x"}]}});
    let mut plain = DefaultAgent::new(
        Box::new(deterministic(vec![])),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
        ]),
    )
    .unwrap();
    plain.execute_actions(&message).unwrap();
    assert_eq!(plain.messages.len(), 1);
    assert_eq!(plain.messages[0]["role"], json!("user"));
}

#[test]
fn builtin_dotted_class_paths_resolve_like_upstream() {
    for spec in [
        "litellm_textbased",
        "minisweagent.models.litellm_textbased_model.LitellmTextbasedModel",
        "minisweagent.models.litellm_model.LitellmModel",
        "minisweagent.models.test_models.DeterministicToolcallModel",
        "minisweagent.models.test_models.DeterministicResponseAPIToolcallModel",
    ] {
        mini_swe_agent::models::get_model(Map::from_iter([
            ("model_name".into(), json!("gpt-4")),
            ("model_class".into(), json!(spec)),
        ]))
        .unwrap_or_else(|error| panic!("{spec}: {error}"));
    }
    // Custom dotted paths stay unsupported.
    assert!(
        mini_swe_agent::models::get_model(Map::from_iter([
            ("model_name".into(), json!("gpt-4")),
            ("model_class".into(), json!("my.custom.Thing")),
        ]))
        .is_err()
    );

    // Built-in full context paths resolve; custom ones do not.
    for class in [
        "minisweagent.context.full.FullContext",
        "minisweagent.context.truncate.TruncateContext",
        "minisweagent.context.compact.CompactContext",
    ] {
        DefaultAgent::new(
            Box::new(deterministic(vec![])),
            Box::new(LocalEnvironment::new(Map::new())),
            Map::from_iter([
                ("system_template".into(), json!("s")),
                ("instance_template".into(), json!("{{task}}")),
                ("context".into(), json!({"context_class": class})),
            ]),
        )
        .unwrap_or_else(|error| panic!("{class}: {error}"));
    }
}

#[test]
fn required_fields_and_types_are_validated_at_construction() {
    let env = || {
        Box::new(LocalEnvironment::new(Map::new()))
            as Box<dyn mini_swe_agent::environments::Environment>
    };
    let model = || Box::new(deterministic(vec![])) as Box<dyn mini_swe_agent::models::Model>;
    let base = |extra: Map| {
        let mut config = Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
        ]);
        config.extend(extra);
        config
    };
    // Missing required templates.
    let error = DefaultAgent::new(model(), env(), Map::new()).err().unwrap();
    assert_eq!(error.type_name(), "ValueError");
    // Non-string template.
    let error = DefaultAgent::new(
        model(),
        env(),
        base(Map::from_iter([("system_template".into(), json!(1))])),
    )
    .err()
    .unwrap();
    assert_eq!(error.type_name(), "ValueError");
    // Context threshold/keep_ratio must be numbers.
    for key in ["threshold", "keep_ratio"] {
        let error = DefaultAgent::new(
            model(),
            env(),
            base(Map::from_iter([("context".into(), json!({key: "high"}))])),
        )
        .err()
        .unwrap();
        assert_eq!(error.type_name(), "ValueError", "{key}");
    }
}

#[test]
fn invalid_limits_are_rejected_at_construction() {
    let limit_error = DefaultAgent::new(
        Box::new(deterministic(vec![])),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
            ("step_limit".into(), json!("abc")),
        ]),
    )
    .err()
    .unwrap();
    assert_eq!(limit_error.type_name(), "ValueError");
}

#[test]
fn submission_detection_covers_python_splitlines_boundaries() {
    for separator in [
        "\n", "\r\n", "\r", "\u{0b}", "\u{0c}", "\u{1c}", "\u{85}", "\u{2028}",
    ] {
        let output = CommandOutput::success(
            format!("COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT{separator}done"),
            0,
        );
        let submission = match check_finished(&output) {
            Err(error) => error.messages[0]["extra"]["submission"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            Ok(()) => panic!("no submission for separator {separator:?}"),
        };
        assert_eq!(submission, "done", "separator {separator:?}");
    }
    let output = CommandOutput::success("COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT".into(), 0);
    let error = check_finished(&output).err().unwrap();
    assert_eq!(error.messages[0]["extra"]["submission"], json!(""));
}

#[test]
fn zero_timeout_override_falls_back_to_config() {
    use mini_swe_agent::environments::timeout_value;
    let config = Map::from_iter([("timeout".into(), json!(42))]);
    assert_eq!(timeout_value(&config, Some(0)), 42);
    assert_eq!(timeout_value(&Map::new(), Some(0)), 30);
    assert_eq!(timeout_value(&config, Some(7)), 7);
}

struct ValueErrorModel {
    config: Map,
}

impl mini_swe_agent::models::Model for ValueErrorModel {
    fn query(&mut self, _: &[Json]) -> Result<Json> {
        Err(mini_swe_agent::error::MiniError::typed(
            "ValueError",
            "boom",
        ))
    }
    fn query_text(&mut self, _: &[Json]) -> Result<Json> {
        Err(mini_swe_agent::error::MiniError::typed(
            "ValueError",
            "boom",
        ))
    }
    fn format_message(&self, message: Json) -> Json {
        message
    }
    fn format_observation_messages(
        &self,
        _: &Json,
        _: &[CommandOutput],
        _: &Map,
    ) -> Result<Vec<Json>> {
        Ok(vec![])
    }
    fn get_template_vars(&self) -> Map {
        Map::new()
    }
    fn serialize(&self) -> Json {
        json!({})
    }
    fn config(&self) -> &Map {
        &self.config
    }
    fn config_mut(&mut self) -> &mut Map {
        &mut self.config
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn uncaught_errors_keep_their_exception_type_name() {
    let mut agent = DefaultAgent::new(
        Box::new(ValueErrorModel { config: Map::new() }),
        Box::new(LocalEnvironment::new(Map::new())),
        Map::from_iter([
            ("system_template".into(), json!("s")),
            ("instance_template".into(), json!("{{task}}")),
        ]),
    )
    .unwrap();
    let error = agent.run("task".into(), Map::new()).unwrap_err();
    assert_eq!(error.type_name(), "ValueError");
    let saved = agent.serialize();
    assert_eq!(saved["info"]["exit_status"], json!("ValueError"));
    assert_eq!(saved["messages"].as_array().unwrap().len(), 3);
}
