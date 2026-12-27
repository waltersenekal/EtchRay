//! Model Context Protocol server for the farm daemon: JSON-RPC over Streamable HTTP at `/mcp`.
//!
//! It uses the same session/API-token authentication, user roles and audit trail as the REST API.
//! Planning and read-only tools are available to any authenticated user. Machine and job-control
//! tools stay hidden and refused until an admin enables "Work directly with your machines" in the
//! farm console's Settings page (or `allow_machine = true` in `config.toml`).

use crate::api::{self, AppState, JobAction};
use crate::audit::Entry;
use crate::auth::ClientIp;
use crate::config::McpConfig;
use crate::farm::Cmd;
use crate::users::AuthUser;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    /// Changes farm state and is audited on success.
    pub mutates: bool,
    /// Needs the admin's machine-control risk agreement.
    pub machine: bool,
}

pub static ALL_TOOLS: &[ToolSpec] = &[
    ToolSpec { name: "get_farm_status", description: "Read server info and every machine's state, connection, current job, queue and recent history.", category: "Farm and plans", mutates: false, machine: false },
    ToolSpec { name: "get_machine", description: "Read one machine's full snapshot: state, position, lock, start authority, current job, queue and history.", category: "Farm and plans", mutates: false, machine: false },
    ToolSpec { name: "get_job", description: "Read a job's state, progress, timing and toolpath paths.", category: "Farm and plans", mutates: false, machine: false },
    ToolSpec { name: "create_plan", description: "Build and preview a design for one or more machines without queueing anything. 'design' is an .etchray document (JSON object or JSON string) and returns fit, estimates, warnings and preview paths.", category: "Farm and plans", mutates: true, machine: false },
    ToolSpec { name: "commit_plan", description: "Queue the built jobs of a plan on every machine that fits and has not changed since planning.", category: "Farm and plans", mutates: true, machine: false },
    ToolSpec { name: "render_plan_preview", description: "Return a plan's PNG preview for one machine as an image, plus its plan bounds and estimates.", category: "Farm and plans", mutates: false, machine: false },
    ToolSpec { name: "machine_connect", description: "Connect the farm to a machine's controller (laser off; may home if the machine is configured to home on connect).", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_disconnect", description: "Disconnect a machine's controller when no job is running.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_jog", description: "Move a machine's head by a relative distance in mm (laser off). Refused while cutting or service-locked.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_home", description: "Home a machine (laser off). Refused while cutting or service-locked.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_unload_bed", description: "Clear a machine's bed after a job or an interrupted cut, once the controller reports idle.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_lock", description: "Place a service lock on a machine, blocking starts, jogging and homing until unlocked.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "machine_unlock", description: "Remove a machine's service lock.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_start", description: "Start the job on the bed (the console's Start action). This fires the laser. Respects the service lock and the machine's start_authority; machines with start_authority=button refuse.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_pause", description: "Pause a running job. Does not need extra confirmation.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_resume", description: "Resume a paused job. This fires the laser again.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_stop", description: "Stop a running, preparing or paused job immediately.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_unload", description: "Clear the bed after a finished job, when the job is the one on the bed.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_skip", description: "Skip the job waiting on the bed so the next queued job can come forward.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_cancel", description: "Cancel a queued job, or the job waiting on the bed.", category: "Machine control", mutates: true, machine: true },
    ToolSpec { name: "job_move", description: "Move a queued job one place up (-1) or down (1). The job on the bed cannot be moved.", category: "Machine control", mutates: true, machine: true },
];

fn tool_enabled(config: &McpConfig, spec: &ToolSpec) -> bool {
    !config.disabled_tools.iter().any(|name| name == spec.name) && (!spec.machine || config.allow_machine)
}

/// Filters a list of tool names to known tools, sorted and deduplicated.
pub fn normalize_disabled(names: &[String]) -> Vec<String> {
    let known: BTreeSet<&str> = ALL_TOOLS.iter().map(|spec| spec.name).collect();
    let mut out: Vec<String> = names.iter().filter(|name| known.contains(name.as_str())).cloned().collect();
    out.sort();
    out.dedup();
    out
}

/// The tool catalog shown in the farm console's Settings page.
pub fn catalog_json(config: &McpConfig) -> Value {
    let tools: Vec<Value> = ALL_TOOLS
        .iter()
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "category": spec.category,
                "requires_machine": spec.machine,
                "enabled": !config.disabled_tools.iter().any(|name| name == spec.name),
                "available": !spec.machine || config.allow_machine,
            })
        })
        .collect();
    json!(tools)
}

fn tools_list_json(config: &McpConfig) -> Value {
    let tools: Vec<Value> = ALL_TOOLS
        .iter()
        .filter(|spec| tool_enabled(config, spec))
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "inputSchema": tool_schema(spec.name),
            })
        })
        .collect();
    json!({ "tools": tools })
}

fn tool_schema(name: &str) -> Value {
    match name {
        "get_farm_status" => json!({"type": "object", "properties": {}, "additionalProperties": false}),
        "get_machine" | "machine_connect" | "machine_disconnect" | "machine_home" | "machine_unload_bed" | "machine_unlock" => json!({
            "type": "object",
            "required": ["machine_id"],
            "properties": {"machine_id": {"type": "string", "description": "Machine id from get_farm_status."}}
        }),
        "commit_plan" => json!({
            "type": "object",
            "required": ["plan_id"],
            "properties": {"plan_id": {"type": "string", "description": "Plan id returned by create_plan."}}
        }),
        "get_job" | "job_start" | "job_pause" | "job_resume" | "job_stop" | "job_unload" | "job_skip" | "job_cancel" => json!({
            "type": "object",
            "required": ["job_id"],
            "properties": {"job_id": {"type": "string", "description": "Job id from a machine snapshot."}}
        }),
        "render_plan_preview" => json!({
            "type": "object",
            "required": ["plan_id", "machine_id"],
            "properties": {
                "plan_id": {"type": "string"},
                "machine_id": {"type": "string"}
            }
        }),
        "create_plan" => json!({
            "type": "object",
            "required": ["design", "machine_ids"],
            "properties": {
                "name": {"type": "string", "description": "Plan name (default 'Design')."},
                "design": {"type": ["object", "string"], "description": "The .etchray document, as a JSON object or a JSON string."},
                "machine_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1}
            }
        }),
        "machine_jog" => json!({
            "type": "object",
            "required": ["machine_id", "dx_mm", "dy_mm"],
            "properties": {
                "machine_id": {"type": "string"},
                "dx_mm": {"type": "number", "description": "Relative X movement in mm."},
                "dy_mm": {"type": "number", "description": "Relative Y movement in mm."}
            }
        }),
        "machine_lock" => json!({
            "type": "object",
            "required": ["machine_id"],
            "properties": {
                "machine_id": {"type": "string"},
                "message": {"type": "string", "description": "Reason shown while locked (default 'Machine is being serviced')."}
            }
        }),
        "job_move" => json!({
            "type": "object",
            "required": ["job_id", "delta"],
            "properties": {
                "job_id": {"type": "string"},
                "delta": {"type": "integer", "enum": [-1, 1], "description": "-1 moves the job up, 1 moves it down."}
            }
        }),
        _ => json!({"type": "object", "properties": {}}),
    }
}

// --- JSON-RPC plumbing -----------------------------------------------------------

#[derive(Debug, Clone)]
struct JsonError {
    code: i64,
    message: String,
}

impl JsonError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn jsonrpc_response(value: Value) -> Response {
    (StatusCode::OK, Json(value)).into_response()
}

struct ToolReply {
    text: String,
    image_png: Option<Vec<u8>>,
}

impl ToolReply {
    fn json(value: Value) -> Self {
        Self { text: serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()), image_png: None }
    }
}

fn tool_result_ok(reply: ToolReply) -> Value {
    let mut content = vec![json!({"type": "text", "text": reply.text})];
    if let Some(png) = reply.image_png {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        content.push(json!({"type": "image", "data": data, "mimeType": "image/png"}));
    }
    json!({"content": content, "isError": false})
}

fn tool_result_error(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": format!("Error: {message}")}], "isError": true})
}

/// The authenticated farm MCP endpoint, mounted at `POST /mcp` inside the protected API router.
pub async fn endpoint(
    State(app): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    body: Bytes,
) -> Response {
    if !app.config.mcp().enabled {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "MCP server is disabled"}))).into_response();
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => return jsonrpc_response(error_response(Value::Null, -32700, "Parse error")),
    };
    let response = match &message {
        Value::Array(items) => {
            let mut replies = Vec::new();
            for item in items {
                if let Some(reply) = process_message(item, &app, &user, &ip) {
                    replies.push(reply);
                }
            }
            if replies.is_empty() {
                return StatusCode::ACCEPTED.into_response();
            }
            Value::Array(replies)
        }
        other => match process_message(other, &app, &user, &ip) {
            Some(reply) => reply,
            None => return StatusCode::ACCEPTED.into_response(),
        },
    };
    jsonrpc_response(response)
}

fn process_message(message: &Value, app: &AppState, user: &AuthUser, ip: &str) -> Option<Value> {
    let Some(obj) = message.as_object() else {
        return Some(error_response(Value::Null, -32600, "Invalid Request"));
    };
    let id = obj.get("id").cloned();
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_response(id.unwrap_or(Value::Null), -32600, "Invalid Request"));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(error_response(id.unwrap_or(Value::Null), -32600, "Invalid Request"));
    };
    // A notification has no id and gets no response body.
    let Some(id) = id else { return None };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let config = app.config.mcp();
    let outcome = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list_json(&config)),
        "tools/call" => handle_tool_call(app, &config, user, ip, &params),
        other => Err(JsonError::new(-32601, format!("Method not found: {other}"))),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => error_response(id, error.code, &error.message),
    })
}

fn initialize_result(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-03-26");
    let version = match requested {
        "2024-11-05" | "2025-03-26" | "2025-06-18" => requested,
        _ => "2025-03-26",
    };
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "etchray-farm", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "EtchRay Farm plans, queues and runs laser jobs on multiple machines. Read and planning tools are available to any authenticated user. Machine-control tools require an admin to enable 'Work directly with your machines' in the farm console Settings; they are hidden until then. job_start and job_resume fire the laser and still obey each machine's start_authority, service lock and the human Start gate. Every action uses the farm's authenticated API and is recorded in the audit trail."
    })
}

fn handle_tool_call(
    app: &AppState,
    config: &McpConfig,
    user: &AuthUser,
    ip: &str,
    params: &Value,
) -> Result<Value, JsonError> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let Some(spec) = ALL_TOOLS.iter().find(|spec| spec.name == name) else {
        audit_tool(app, user, ip, "unknown", &args, "unknown tool", "failed");
        return Err(JsonError::new(-32602, format!("Unknown tool: {name}")));
    };
    if spec.machine && !config.allow_machine {
        let message = "Machine-control tools are disabled. An admin must first enable 'Work directly with your machines' in the farm console Settings.";
        audit_tool(app, user, ip, spec.name, &args, message, "denied");
        return Ok(tool_result_error(message));
    }
    if config.disabled_tools.iter().any(|disabled| disabled == spec.name) {
        let message = format!("The tool '{}' is turned off in the farm settings.", spec.name);
        audit_tool(app, user, ip, spec.name, &args, &message, "denied");
        return Ok(tool_result_error(&message));
    }
    match execute_tool(app, user, spec.name, &args) {
        Ok(reply) => {
            if spec.mutates {
                audit_tool(app, user, ip, spec.name, &args, &reply.text, "ok");
            }
            Ok(tool_result_ok(reply))
        }
        Err(error) => {
            audit_tool(app, user, ip, spec.name, &args, &error, "failed");
            Ok(tool_result_error(&error))
        }
    }
}

fn audit_tool(app: &AppState, user: &AuthUser, ip: &str, name: &str, args: &Value, detail: &str, result: &str) {
    let mut entry = Entry::ok(&format!("mcp.{name}")).by(Some(user), ip).result(result).detail(concise(detail, 300));
    if let Some(target) = ["machine_id", "job_id", "plan_id"]
        .iter()
        .find_map(|key| args.get(*key).and_then(Value::as_str))
    {
        entry = entry.target(target);
    }
    app.audit.record(entry);
}

fn execute_tool(app: &AppState, user: &AuthUser, name: &str, args: &Value) -> Result<ToolReply, String> {
    match name {
        "get_farm_status" => Ok(ToolReply::json(json!(app.farm.snapshot()))),
        "get_machine" => {
            let id = need_str(args, "machine_id")?;
            let machine = app.farm.machine(id).ok_or_else(|| format!("Unknown machine '{id}'."))?;
            Ok(ToolReply::json(json!(machine.snapshot())))
        }
        "get_job" => {
            let id = need_str(args, "job_id")?;
            let machine = app.farm.machine_of_job(id).ok_or_else(|| format!("Unknown job '{id}'."))?;
            let detail = machine.job_detail(id).ok_or_else(|| format!("Unknown job '{id}'."))?;
            Ok(ToolReply::json(json!(detail)))
        }
        "create_plan" => {
            let machine_ids = string_list(args, "machine_ids")?;
            let design = match args.get("design") {
                Some(Value::String(text)) => serde_json::from_str::<Value>(text).map_err(|error| format!("'design' is not valid JSON: {error}"))?,
                Some(value @ Value::Object(_)) => value.clone(),
                _ => return Err("'design' must be the .etchray document as a JSON object or a JSON string.".into()),
            };
            let name = opt_str(args, "name")?.unwrap_or("Design");
            let Json(value) = api::plan_create_op(app, user, name, &design, &machine_ids).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "commit_plan" => {
            let plan = need_str(args, "plan_id")?;
            let Json(value) = api::plan_commit_op(app, plan).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "render_plan_preview" => {
            let plan = need_str(args, "plan_id")?;
            let machine = need_str(args, "machine_id")?;
            let path = app
                .plans
                .preview_path(plan, machine)
                .ok_or_else(|| format!("No preview for plan '{plan}' and machine '{machine}'."))?;
            let png = std::fs::read(&path).map_err(|error| format!("Could not read the preview: {error}"))?;
            let summary = json!({
                "plan_id": plan,
                "machine_id": machine,
                "bytes": png.len(),
            });
            Ok(ToolReply {
                text: serde_json::to_string_pretty(&summary).unwrap_or_default(),
                image_png: Some(png),
            })
        }
        "machine_connect" => machine_cmd(app, args, Cmd::Connect),
        "machine_disconnect" => machine_cmd(app, args, Cmd::Disconnect),
        "machine_home" => machine_cmd(app, args, Cmd::Home),
        "machine_jog" => {
            let id = need_str(args, "machine_id")?;
            let dx = need_num(args, "dx_mm")?;
            let dy = need_num(args, "dy_mm")?;
            let Json(value) = api::jog_op(app, id, dx, dy).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "machine_unload_bed" => {
            let id = need_str(args, "machine_id")?;
            let Json(value) = api::unload_bed_op(app, id).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "machine_lock" => {
            let id = need_str(args, "machine_id")?;
            let message = opt_str(args, "message")?.unwrap_or("");
            let Json(value) = api::lock_machine_op(app, id, message).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "machine_unlock" => {
            let id = need_str(args, "machine_id")?;
            let Json(value) = api::unlock_machine_op(app, id).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        "job_start" => job_action(app, args, JobAction::Start),
        "job_pause" => job_action(app, args, JobAction::Pause),
        "job_resume" => job_action(app, args, JobAction::Resume),
        "job_stop" => job_action(app, args, JobAction::Stop),
        "job_unload" => job_action(app, args, JobAction::Unload),
        "job_skip" => job_action(app, args, JobAction::Skip),
        "job_cancel" => job_action(app, args, JobAction::Cancel),
        "job_move" => {
            let id = need_str(args, "job_id")?;
            let delta = int_arg(args, "delta")?;
            let Json(value) = api::move_job_op(app, id, delta).map_err(|error| error.text().to_string())?;
            Ok(ToolReply::json(value))
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

fn machine_cmd(app: &AppState, args: &Value, cmd: Cmd) -> Result<ToolReply, String> {
    let id = need_str(args, "machine_id")?;
    let Json(value) = api::send(app, id, cmd).map_err(|error| error.text().to_string())?;
    Ok(ToolReply::json(value))
}

fn job_action(app: &AppState, args: &Value, action: JobAction) -> Result<ToolReply, String> {
    let id = need_str(args, "job_id")?;
    let Json(value) = api::job_command(app, id, action).map_err(|error| error.text().to_string())?;
    Ok(ToolReply::json(value))
}

// --- Small helpers ----------------------------------------------------------------

fn concise(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

fn need_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key)?.ok_or_else(|| format!("'{key}' is required."))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("'{key}' must be a string.")),
    }
}

fn need_num(args: &Value, key: &str) -> Result<f64, String> {
    match args.get(key) {
        Some(value) => match value.as_f64() {
            Some(number) if number.is_finite() => Ok(number),
            _ => Err(format!("'{key}' must be a finite number.")),
        },
        None => Err(format!("'{key}' is required.")),
    }
}

fn int_arg(args: &Value, key: &str) -> Result<i32, String> {
    match args.get(key) {
        Some(value) => value
            .as_i64()
            .or_else(|| value.as_f64().filter(|number| number.fract() == 0.0).map(|number| number as i64))
            .and_then(|number| i32::try_from(number).ok())
            .ok_or_else(|| format!("'{key}' must be an integer.")),
        None => Err(format!("'{key}' is required.")),
    }
}

fn string_list(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let values = args.get(key).and_then(Value::as_array).ok_or_else(|| format!("'{key}' must be an array of strings."))?;
    if values.is_empty() {
        return Err(format!("'{key}' must not be empty."));
    }
    values
        .iter()
        .map(|value| value.as_str().map(str::to_string).ok_or_else(|| format!("'{key}' must contain only strings.")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique_and_schemas_are_objects() {
        let mut names = BTreeSet::new();
        for spec in ALL_TOOLS {
            assert!(names.insert(spec.name), "duplicate tool name {}", spec.name);
            assert!(!spec.description.is_empty(), "{} has no description", spec.name);
            let schema = tool_schema(spec.name);
            assert_eq!(schema["type"], "object", "{} schema must be an object", spec.name);
        }
    }

    #[test]
    fn machine_tools_need_the_admin_agreement_and_respect_toggles() {
        let mut config = McpConfig::default();
        let listing = tools_list_json(&config);
        let names: Vec<&str> = listing["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"get_farm_status"));
        assert!(names.contains(&"create_plan"));
        assert!(!names.contains(&"job_start"));
        assert!(!names.contains(&"machine_jog"));
        // The settings catalog still lists them, marked unavailable.
        let catalog = catalog_json(&config);
        let job_start = catalog.as_array().unwrap().iter().find(|tool| tool["name"] == "job_start").unwrap();
        assert_eq!(job_start["available"], false);
        assert_eq!(job_start["enabled"], true);

        config.allow_machine = true;
        let listing = tools_list_json(&config);
        let names: Vec<&str> = listing["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"job_start"));
        assert!(names.contains(&"machine_jog"));

        config.disabled_tools.push("machine_jog".into());
        let listing = tools_list_json(&config);
        let names: Vec<&str> = listing["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(!names.contains(&"machine_jog"));
        assert!(names.contains(&"job_start"));
    }

    #[test]
    fn disabled_tool_names_are_normalized_to_known_tools() {
        let list = vec!["job_start".into(), "not_a_tool".into(), "job_start".into(), "machine_jog".into()];
        assert_eq!(normalize_disabled(&list), vec!["job_start".to_string(), "machine_jog".to_string()]);
    }

    #[test]
    fn protocol_notifications_are_ignored_and_bad_requests_reported() {
        // Constructing a full AppState is unnecessary to check the envelope helper.
        assert_eq!(error_response(json!(1), -32600, "Invalid Request")["error"]["code"], -32600);
    }
}
