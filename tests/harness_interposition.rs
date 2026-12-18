use mod_exocortex::{
    ExocortexConfig, ExocortexHost, McpRequest, McpResponse, WorkstationArenaDriver,
    RESOURCE_GRAPH_BOTTLENECK,
};
use symbiote_core::IntentExecutionGraph;

#[test]
fn harness_interposition_mcp_read_and_jsonrpc_roundtrip() {
    let mut graph = IntentExecutionGraph::new(15.0);
    let mut host = ExocortexHost::new(
        ExocortexConfig::default(),
        WorkstationArenaDriver::in_memory(),
    );
    let (directive, _) = host
        .tick_and_realize(1_700_000_000, &graph, 0.80, None)
        .expect("initial tick_and_realize must succeed");

    let resp = host.workstation.handle_mcp_request(
        McpRequest::ReadResource {
            uri: RESOURCE_GRAPH_BOTTLENECK.to_string(),
        },
        &directive,
        &graph,
    );
    assert!(matches!(resp, McpResponse::ResourceContent { .. }));

    let rpc_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
    let rpc_raw = host
        .workstation
        .handle_json_rpc(rpc_req, &directive, &mut graph);
    let parsed: serde_json::Value =
        serde_json::from_str(&rpc_raw).expect("valid JSON-RPC response");
    assert_eq!(parsed["id"], 1);
    let tools = parsed["result"]["tools"]
        .as_array()
        .expect("tools/list must return tools array");
    assert!(tools.iter().any(|t| t["name"] == "symbiote_plan_upsert"));
    assert!(tools
        .iter()
        .any(|t| t["name"] == "symbiote_get_active_lens"));

    // Notification messages (no id) must not produce a JSON-RPC reply
    let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#;
    assert!(host
        .workstation
        .handle_json_rpc_message(notif, &directive, &mut graph)
        .is_none());
}
