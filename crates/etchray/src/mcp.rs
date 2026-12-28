//! Model Context Protocol (MCP) server: lets an AI assistant running on this computer inspect
//! and edit the open design and, once the user has agreed to the risk, control the machine.
//!
//! Off by default. The server listens on 127.0.0.1 only and needs a bearer token. Every machine
//! action is approved by the user in an EtchRay window before it runs; design tools never move
//! the machine. Each document edit records one undo step labelled "MCP: …".

use crate::tips::Tip;
use crate::app::EtchRayApp;
use crate::device::DeviceCmd;
use eframe::egui;
use er_doc::edit::{self, Selection};
use er_doc::{LayerMode, ShapeKind, TextStyle, LAYER_COUNT};
use er_geom::{Affine, BezPath, Point, Rect, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// How long an HTTP request waits for the UI thread to answer (includes time spent in a
/// confirmation window, so it is generous).
const REPLY_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct McpSettings {
    /// Run the local MCP HTTP server.
    pub enabled: bool,
    pub port: u16,
    /// Bearer token every client must send in `Authorization: Bearer <token>`.
    pub token: String,
    /// The user agreed to "Work directly with your machines": machine tools become available.
    /// Starting or resuming a laser job still asks for approval in EtchRay first.
    pub allow_machine: bool,
    /// Tools the user turned off. Empty means every tool in an allowed category is on.
    pub disabled_tools: BTreeSet<String>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self { enabled: false, port: 8789, token: new_token(), allow_machine: false, disabled_tools: BTreeSet::new() }
    }
}

/// A random bearer token for the local MCP server.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut token = String::new();
    for round in 0..2u128 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(round);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        token.push_str(&format!("{:016x}", h.finish()));
    }
    token
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    Document,
    Machine,
}

impl ToolCategory {
    pub fn label(self) -> &'static str {
        match self {
            ToolCategory::Document => "Design and workspace",
            ToolCategory::Machine => "Machine control",
        }
    }
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub category: ToolCategory,
    /// Must be approved by the user in EtchRay before it runs.
    pub confirm: bool,
}

/// Every tool the MCP server can offer. Settings lists these for toggling; `tools/list` returns
/// the enabled, currently allowed subset.
pub static ALL_TOOLS: &[ToolSpec] = &[
    ToolSpec { name: "get_document_summary", description: "Read the current design's work area, shape count, selection, file and dirty state.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "list_shapes", description: "List shapes in the design with their ids, type, layer and bounds (mm).", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "list_layers", description: "List cut layers, their mode and settings, and how many shapes each has.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "create_shape", description: "Add a rectangle, ellipse, polygon, star, text, barcode or path to the design. Returns its shape id.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "import_svg", description: "Import SVG markup (as a string) as editable vector shapes on the design.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "import_file", description: "Import an SVG, DXF, PDF, EPS or other supported vector/project file from disk. Images are not supported by this tool.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "update_shapes", description: "Move, rotate, re-layer or lock/unlock shapes by id.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "delete_shapes", description: "Delete unlocked shapes by id.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "boolean_operation", description: "Combine two or more closed shapes with union, subtract (bottom shape minus the rest) or intersect.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "offset_shapes", description: "Offset (grow or shrink) closed shapes by a distance in mm.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "update_layer", description: "Change a cut layer's name, mode, speed, power, passes, interval, output or visibility.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "delete_duplicates", description: "Remove exact duplicate shapes on the same layer.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "check_design", description: "Run Design Check: report duplicates, overlaps, tiny shapes, out-of-bounds shapes and outlines that won't close.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "render_preview", description: "Render the current job as a PNG preview image on plywood and return it with job statistics.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "undo", description: "Undo the last edit in EtchRay's history.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "redo", description: "Redo the last undone edit.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "save_document", description: "Save the design as an .etchray project, to the current file or an explicit path.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "open_document", description: "Open an .etchray project from disk. Refuses if the current design has unsaved changes.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "new_document", description: "Start a blank design, optionally with a given work area in mm. Refuses if the current design has unsaved changes.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "export_svg", description: "Export the visible design as an SVG file at a given path.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "export_dxf", description: "Export the design as a DXF file at a given path.", category: ToolCategory::Document, confirm: false },
    ToolSpec { name: "get_machine_status", description: "Read the machine connection state, position, current job progress and last message. Read-only; does not ask for approval.", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_connect", description: "Connect EtchRay to the selected machine. May home the machine if 'Home when connecting' is on (laser off).", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_disconnect", description: "Disconnect EtchRay from the machine when no job is running.", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_jog", description: "Move the head relative to its current position (laser off, no approval prompt).", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_move_to", description: "Move the head to an absolute design position in mm (laser off, no approval prompt).", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_home", description: "Home the machine (laser off, no approval prompt).", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_frame", description: "Trace the current design's outline with the laser off (no approval prompt).", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_start_job", description: "Start the current job on the machine. Asks the user to approve firing the laser in EtchRay first.", category: ToolCategory::Machine, confirm: true },
    ToolSpec { name: "machine_pause_job", description: "Pause the running job. Does not ask for approval.", category: ToolCategory::Machine, confirm: false },
    ToolSpec { name: "machine_resume_job", description: "Resume the paused laser job. Asks the user to approve continuing it in EtchRay first.", category: ToolCategory::Machine, confirm: true },
    ToolSpec { name: "machine_stop_job", description: "Stop the running job immediately. Does not ask for approval (emergency safe action).", category: ToolCategory::Machine, confirm: false },
];

fn tool_schema(name: &str) -> Value {
    match name {
        "get_document_summary" | "delete_duplicates" | "check_design" | "undo" | "redo" | "get_machine_status"
        | "machine_connect" | "machine_disconnect" | "machine_home" | "machine_frame" | "machine_start_job"
        | "machine_pause_job" | "machine_resume_job" | "machine_stop_job" => json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        "list_shapes" => json!({
            "type": "object",
            "properties": {
                "layer": {"type": "integer", "minimum": 0, "description": "Only shapes on this layer index (0-based)."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 2000, "default": 200}
            }
        }),
        "list_layers" => json!({
            "type": "object",
            "properties": {
                "all": {"type": "boolean", "default": false, "description": "List all 257 layers, not just used layers and the current layer."}
            }
        }),
        "create_shape" => json!({
            "type": "object",
            "required": ["kind"],
            "properties": {
                "kind": {"type": "string", "enum": ["rect", "ellipse", "polygon", "star", "text", "barcode", "path"], "description": "Shape to create. Use 'path' with 'polyline' or 'd'."},
                "x": {"type": "number", "description": "Centre X in design mm (default: centre of work area; for path: offset, default 0)."},
                "y": {"type": "number", "description": "Centre Y in design mm (default: centre of work area; for path: offset, default 0)."},
                "width": {"type": "number", "description": "rect/ellipse: width in mm."},
                "height": {"type": "number", "description": "ellipse/text: height in mm (text height is capital-letter height)."},
                "corner_radius": {"type": "number", "description": "rect: corner rounding radius in mm."},
                "rotation_degrees": {"type": "number", "description": "Rotation clockwise in degrees (about the shape centre)."},
                "layer": {"type": "integer", "minimum": 0, "maximum": 256, "description": "Layer index (default: current layer)."},
                "sides": {"type": "integer", "minimum": 3, "description": "polygon: number of sides."},
                "radius": {"type": "number", "description": "polygon: outer radius in mm."},
                "points": {"type": "integer", "minimum": 3, "description": "star: number of tips."},
                "outer_radius": {"type": "number", "description": "star: outer tip radius in mm."},
                "inner_radius": {"type": "number", "description": "star: inner valley radius in mm."},
                "text": {"type": "string", "description": "text: the text to render."},
                "font": {"type": "string", "description": "text: font family (default: EtchRay's default font)."},
                "bold": {"type": "boolean"},
                "italic": {"type": "boolean"},
                "content": {"type": "string", "description": "barcode: content to encode."},
                "symbology": {"type": "string", "enum": ["qr", "qr_logo", "code128"], "default": "qr"},
                "size": {"type": "number", "description": "barcode: QR side length or 1D bar height in mm (default 20)."},
                "polyline": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "path: absolute [x, y] points in mm."},
                "d": {"type": "string", "description": "path: SVG path data (e.g. 'M 0 0 L 10 0 L 10 10 Z') instead of polyline."},
                "closed": {"type": "boolean", "default": true, "description": "path with polyline: close the outline."}
            }
        }),
        "import_svg" => json!({
            "type": "object",
            "required": ["svg"],
            "properties": {"svg": {"type": "string", "description": "Complete SVG document markup."}}
        }),
        "import_file" => json!({
            "type": "object",
            "required": ["path"],
            "properties": {"path": {"type": "string", "description": "File path on this computer."}}
        }),
        "update_shapes" => json!({
            "type": "object",
            "required": ["ids"],
            "properties": {
                "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1},
                "dx": {"type": "number", "description": "Move by X mm."},
                "dy": {"type": "number", "description": "Move by Y mm."},
                "rotate_degrees": {"type": "number", "description": "Rotate clockwise about the selected shapes' centre."},
                "layer": {"type": "integer", "minimum": 0, "maximum": 256},
                "locked": {"type": "boolean"}
            }
        }),
        "delete_shapes" => json!({
            "type": "object",
            "required": ["ids"],
            "properties": {"ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1}}
        }),
        "boolean_operation" => json!({
            "type": "object",
            "required": ["operation", "ids"],
            "properties": {
                "operation": {"type": "string", "enum": ["union", "subtract", "intersect"]},
                "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "description": "Closed shapes. For subtract, the bottom-most shape in draw order is the base."}
            }
        }),
        "offset_shapes" => json!({
            "type": "object",
            "required": ["ids", "distance"],
            "properties": {
                "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1},
                "distance": {"type": "number", "description": "Positive grows the outline, negative shrinks it (mm)."},
                "layer": {"type": "integer", "minimum": 0, "maximum": 256, "description": "Layer for the result (default: first shape's layer)."},
                "delete_originals": {"type": "boolean", "default": false}
            }
        }),
        "update_layer" => json!({
            "type": "object",
            "required": ["layer"],
            "properties": {
                "layer": {"type": "integer", "minimum": 0, "maximum": 256},
                "name": {"type": "string"},
                "mode": {"type": "string", "enum": ["line", "fill", "fill_then_line", "image"]},
                "speed": {"type": "number", "description": "mm/s."},
                "min_power": {"type": "number", "minimum": 0, "maximum": 100},
                "max_power": {"type": "number", "minimum": 0, "maximum": 100},
                "passes": {"type": "integer", "minimum": 1},
                "interval": {"type": "number", "description": "Fill line interval in mm."},
                "output": {"type": "boolean"},
                "visible": {"type": "boolean"}
            }
        }),
        "render_preview" => json!({
            "type": "object",
            "properties": {
                "max_pixels": {"type": "integer", "minimum": 200, "maximum": 2000, "default": 1000, "description": "Longest side of the returned picture."},
                "material": {"type": "string", "enum": ["plywood", "walnut", "slate", "black_anodised", "clear_acrylic", "leather", "cardboard"], "default": "plywood"}
            }
        }),
        "save_document" => json!({
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Where to save the .etchray file. Omit to overwrite the current file."}}
        }),
        "open_document" => json!({
            "type": "object",
            "required": ["path"],
            "properties": {"path": {"type": "string", "description": "Path to an .etchray project file."}}
        }),
        "new_document" => json!({
            "type": "object",
            "properties": {
                "width": {"type": "number", "minimum": 1, "description": "Work area width in mm (default 600)."},
                "height": {"type": "number", "minimum": 1, "description": "Work area height in mm (default 400)."}
            }
        }),
        "export_svg" | "export_dxf" => json!({
            "type": "object",
            "required": ["path"],
            "properties": {"path": {"type": "string", "description": "Output file path."}}
        }),
        "machine_jog" => json!({
            "type": "object",
            "properties": {
                "dx_mm": {"type": "number", "description": "Relative X movement in design mm (default 0)."},
                "dy_mm": {"type": "number", "description": "Relative Y movement in design mm (default 0)."}
            }
        }),
        "machine_move_to" => json!({
            "type": "object",
            "required": ["x_mm", "y_mm"],
            "properties": {
                "x_mm": {"type": "number"},
                "y_mm": {"type": "number"}
            }
        }),
        _ => json!({"type": "object"}),
    }
}

fn tool_enabled(settings: &McpSettings, spec: &ToolSpec) -> bool {
    !settings.disabled_tools.contains(spec.name) && (spec.category != ToolCategory::Machine || settings.allow_machine)
}

fn visible_tools(settings: &McpSettings) -> Vec<ToolSpec> {
    // Rebuild owned specs because ToolSpec is a plain static description table.
    ALL_TOOLS
        .iter()
        .filter(|spec| tool_enabled(settings, spec))
        .map(|spec| ToolSpec { name: spec.name, description: spec.description, category: spec.category, confirm: spec.confirm })
        .collect()
}

fn tools_json(settings: &McpSettings) -> Value {
    let tools: Vec<Value> = visible_tools(settings)
        .into_iter()
        .map(|spec| json!({
            "name": spec.name,
            "description": spec.description,
            "inputSchema": tool_schema(spec.name)
        }))
        .collect();
    json!({ "tools": tools })
}

// --- Thread-safe request plumbing ------------------------------------------------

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

/// One JSON-RPC request waiting for the UI thread to execute it.
pub struct McpRequest {
    method: String,
    params: Value,
    reply: Sender<Result<Value, JsonError>>,
}

/// A tool call waiting for the user to approve it in the EtchRay window.
pub struct PendingConfirmation {
    tool: String,
    args: Value,
    summary: String,
    description: String,
    machine: bool,
    reply: Sender<Result<Value, JsonError>>,
}

#[derive(Debug, Clone)]
pub struct Activity {
    pub time: String,
    pub tool: String,
    pub detail: String,
    pub ok: bool,
}

pub struct McpServer {
    rx: Receiver<McpRequest>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub port: u16,
    pub token: String,
}

impl McpServer {
    /// Listens on 127.0.0.1 only at `port`.
    pub fn start(port: u16, token: String, ctx: egui::Context) -> io::Result<Self> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| io::Error::other(e.to_string()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let thread = {
            let stop = stop.clone();
            let token = token.clone();
            std::thread::Builder::new().name("mcp".into()).spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(200)) {
                        handle_http(request, &token, &tx, &ctx, &stop);
                    }
                }
            })?
        };
        Ok(Self { rx, stop, thread: Some(thread), port, token })
    }

    pub fn requests(&self) -> Vec<McpRequest> {
        self.rx.try_iter().collect()
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn authorized(auth: Option<&str>, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let Some(value) = auth else { return false };
    let Some((scheme, given)) = value.trim().split_once(' ') else { return false };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let given = given.trim();
    !given.is_empty() && constant_time_eq(given.as_bytes(), token.as_bytes())
}

fn respond_json(request: Request, status: u16, value: &Value) {
    let body = serde_json::to_string(value).unwrap_or_default();
    let _ = request.respond(
        Response::from_string(body)
            .with_status_code(status)
            .with_header(header("Content-Type", "application/json"))
            .with_header(header("Cache-Control", "no-store")),
    );
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn handle_http(mut request: Request, token: &str, tx: &Sender<McpRequest>, ctx: &egui::Context, stop: &AtomicBool) {
    let url = request.url().split('?').next().unwrap_or("").to_string();
    let method = request.method().clone();
    if url != "/mcp" {
        let _ = request.respond(Response::from_string("Not found").with_status_code(404));
        return;
    }
    if method != Method::Post {
        let _ = request.respond(
            Response::from_string("Use POST /mcp").with_status_code(405).with_header(header("Allow", "POST")),
        );
        return;
    }
    let auth = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
    if !authorized(auth.as_deref(), token) {
        respond_json(request, 401, &json!({"error": "Missing or wrong Authorization: Bearer <token>"}));
        return;
    }
    let mut body = Vec::new();
    if let Err(e) = request.as_reader().take((MAX_BODY_BYTES + 1) as u64).read_to_end(&mut body) {
        respond_json(request, 400, &json!({"error": format!("Could not read request body: {e}")}));
        return;
    }
    if body.len() > MAX_BODY_BYTES {
        respond_json(request, 413, &json!({"error": "Request body too large"}));
        return;
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            respond_json(request, 200, &error_response(Value::Null, -32700, "Parse error"));
            return;
        }
    };
    let response = match &message {
        Value::Array(items) => {
            let mut replies = Vec::new();
            for item in items {
                if let Some(reply) = process_jsonrpc(item, tx, ctx, stop) {
                    replies.push(reply);
                }
            }
            if replies.is_empty() {
                let _ = request.respond(Response::empty(202));
                return;
            }
            Value::Array(replies)
        }
        other => match process_jsonrpc(other, tx, ctx, stop) {
            Some(reply) => reply,
            None => {
                // JSON-RPC notification (e.g. notifications/initialized): accepted, no body.
                let _ = request.respond(Response::empty(202));
                return;
            }
        },
    };
    respond_json(request, 200, &response);
}

fn process_jsonrpc(message: &Value, tx: &Sender<McpRequest>, ctx: &egui::Context, stop: &AtomicBool) -> Option<Value> {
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
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    // A notification has no id and gets no response body.
    let Some(id) = id else { return None };
    let (rtx, rrx) = mpsc::channel();
    if tx.send(McpRequest { method: method.to_string(), params, reply: rtx }).is_err() {
        return Some(error_response(id, -32000, "EtchRay's MCP server is stopping"));
    }
    ctx.request_repaint();
    let deadline = Instant::now() + REPLY_TIMEOUT;
    let reply = loop {
        match rrx.recv_timeout(Duration::from_millis(100)) {
            Ok(reply) => break Some(reply),
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::Relaxed) || Instant::now() >= deadline {
                    break None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break None,
        }
    };
    match reply {
        Some(Ok(result)) => Some(json!({"jsonrpc": "2.0", "id": id, "result": result})),
        Some(Err(e)) => Some(error_response(id, e.code, &e.message)),
        None => Some(error_response(id, -32000, "No response from EtchRay; the app may be busy or stopping")),
    }
}

// --- Tool results ----------------------------------------------------------------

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

// --- App integration: server life cycle, approval window, settings UI ------------

impl EtchRayApp {
    /// Runs the MCP server to match the settings and processes requests from it on the UI thread.
    pub(crate) fn mcp_tick(&mut self, ctx: &egui::Context) {
        let s = &self.mcp_settings;
        let stale = self.mcp.as_ref().is_some_and(|m| !s.enabled || m.port != s.port || m.token != s.token);
        if stale {
            self.mcp = None;
        }
        if s.enabled && self.mcp.is_none() && self.mcp_error.is_none() {
            match McpServer::start(s.port, s.token.clone(), ctx.clone()) {
                Ok(server) => self.mcp = Some(server),
                Err(e) => self.mcp_error = Some(format!("Couldn't start the MCP server on 127.0.0.1:{}: {e}", s.port)),
            }
        }
        if !self.mcp_settings.enabled {
            // The server was turned off: refuse anything still waiting instead of leaving a client
            // hanging, and drop a pending approval.
            if let Some(p) = self.mcp_confirm.take() {
                let msg = "The MCP server was turned off in EtchRay.";
                self.mcp_log_activity(&p.tool, msg, false);
                let _ = p.reply.send(Ok(tool_result_error(msg)));
            }
            while let Some(req) = self.mcp_queue.pop_front() {
                let _ = req.reply.send(Err(JsonError::new(-32000, "The MCP server is turned off in EtchRay.")));
            }
        } else {
            if let Some(p) = &self.mcp_confirm
                && p.machine
                && !self.mcp_settings.allow_machine
            {
                self.mcp_resolve_confirmation(false);
            }
            let mut incoming = Vec::new();
            if let Some(server) = &self.mcp {
                incoming.extend(server.requests());
            }
            self.mcp_queue.extend(incoming);
            while self.mcp_confirm.is_none() {
                let Some(req) = self.mcp_queue.pop_front() else { break };
                self.mcp_dispatch(req);
            }
        }
    }

    fn mcp_dispatch(&mut self, req: McpRequest) {
        let McpRequest { method, params, reply } = req;
        match method.as_str() {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-03-26");
                let version = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" => requested,
                    _ => "2025-03-26",
                };
                let _ = reply.send(Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "etchray", "version": crate::build_info::VERSION },
                    "instructions": "EtchRay is a laser design and control app. Use the design tools to create and edit the workspace; call render_preview to see the result. Machine tools require the user's agreement in EtchRay Settings > MCP server. Starting or resuming a laser job asks the user to approve it in EtchRay before it fires; laser-off moving, homing, framing and connecting do not prompt."
                })));
            }
            "ping" => {
                let _ = reply.send(Ok(json!({})));
            }
            "tools/list" => {
                let _ = reply.send(Ok(tools_json(&self.mcp_settings)));
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let Some(spec) = ALL_TOOLS.iter().find(|t| t.name == name) else {
                    let _ = reply.send(Err(JsonError::new(-32602, format!("Unknown tool: {name}"))));
                    return;
                };
                if spec.category == ToolCategory::Machine && !self.mcp_settings.allow_machine {
                    let msg = "Machine tools are disabled. The user must first enable 'Work directly with your machines' in EtchRay Settings > MCP server.";
                    self.mcp_log_activity(&name, msg, false);
                    let _ = reply.send(Ok(tool_result_error(msg)));
                    return;
                }
                if self.mcp_settings.disabled_tools.contains(spec.name) {
                    let msg = format!("The tool '{name}' is turned off in EtchRay.");
                    self.mcp_log_activity(&name, &msg, false);
                    let _ = reply.send(Ok(tool_result_error(&msg)));
                    return;
                }
                if spec.confirm {
                    match self.mcp_pending_summary(spec, &args) {
                        Ok(summary) => {
                            self.status = format!("MCP: waiting for your approval to run {name}");
                            self.mcp_confirm = Some(PendingConfirmation {
                                tool: name,
                                args,
                                summary,
                                description: spec.description.to_string(),
                                machine: spec.category == ToolCategory::Machine,
                                reply,
                            });
                        }
                        Err(e) => {
                            self.mcp_log_activity(&name, &e, false);
                            let _ = reply.send(Ok(tool_result_error(&e)));
                        }
                    }
                    return;
                }
                let result = self.mcp_run_and_reply(&name, &args);
                let _ = reply.send(Ok(result));
            }
            other => {
                let _ = reply.send(Err(JsonError::new(-32601, format!("Method not found: {other}"))));
            }
        }
    }

    fn mcp_run_and_reply(&mut self, name: &str, args: &Value) -> Value {
        match self.mcp_execute_tool(name, args) {
            Ok(reply) => {
                let summary = concise(&reply.text, 160);
                self.mcp_log_activity(name, &summary, true);
                tool_result_ok(reply)
            }
            Err(e) => {
                self.mcp_log_activity(name, &e, false);
                tool_result_error(&e)
            }
        }
    }

    fn mcp_log_activity(&mut self, tool: &str, detail: &str, ok: bool) {
        self.mcp_log.push(Activity {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            tool: tool.to_string(),
            detail: concise(detail, 200),
            ok,
        });
        let excess = self.mcp_log.len().saturating_sub(10);
        if excess > 0 {
            self.mcp_log.drain(..excess);
        }
    }

    fn mcp_resolve_confirmation(&mut self, allow: bool) {
        let Some(p) = self.mcp_confirm.take() else { return };
        let result = if allow {
            let still_allowed = self.mcp_settings.enabled
                && (!p.machine || self.mcp_settings.allow_machine)
                && !self.mcp_settings.disabled_tools.contains(&p.tool);
            if still_allowed {
                self.mcp_run_and_reply(&p.tool, &p.args)
            } else {
                let msg = "The request was refused because the MCP settings changed while waiting for approval.";
                self.mcp_log_activity(&p.tool, msg, false);
                tool_result_error(msg)
            }
        } else {
            let msg = "The user denied permission for this action in EtchRay.";
            self.mcp_log_activity(&p.tool, msg, false);
            tool_result_error(msg)
        };
        self.status = format!("MCP: {} {}", p.tool, if allow { "approved" } else { "denied" });
        let _ = p.reply.send(Ok(result));
    }

    /// The approval prompt for a machine action. Closing it or pressing Deny refuses the action.
    pub(crate) fn mcp_confirm_window(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.mcp_confirm else { return };
        let mut decision: Option<bool> = None;
        let mut open = true;
        crate::dialogs::centered(ctx, "MCP: approve laser job")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(egui::RichText::new("An AI assistant connected to the MCP server wants to:").strong());
                ui.add_space(4.0);
                ui.label(egui::RichText::new(&p.tool).monospace().strong());
                ui.weak(&p.description);
                ui.add_space(4.0);
                ui.group(|ui| {
                    ui.label(egui::RichText::new(&p.summary).strong());
                });
                ui.add_space(6.0);
                if p.machine {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 80, 50),
                        "This fires the laser. Only allow it if the machine is safe to run: material in place, lid closed, exhaust and air assist on, and nobody's hands near the machine.",
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Deny").clicked() {
                        decision = Some(false);
                    }
                    if ui.add(egui::Button::new(egui::RichText::new("Allow").strong())).clicked() {
                        decision = Some(true);
                    }
                });
                ui.weak("The AI assistant is waiting for your answer.");
            });
        if !open && decision.is_none() {
            decision = Some(false);
        }
        if let Some(allow) = decision {
            self.mcp_resolve_confirmation(allow);
        }
    }

    fn mcp_pending_summary(&self, spec: &ToolSpec, args: &Value) -> Result<String, String> {
        match spec.name {
            "machine_start_job" => {
                self.mcp_require_connected()?;
                self.mcp_require_idle()?;
                let job = self.design_job()?;
                let bed = self.doc.bed_size;
                crate::laser::Laser::check(&job, bed)?;
                let stats = job.stats(self.laser.head_position(bed).unwrap_or(Point::ORIGIN), self.laser.machine(bed).rapid_speed);
                let bounds = job
                    .bounds()
                    .map(|(a, b)| format!("X {:.1}..{:.1}, Y {:.1}..{:.1} mm", a.x, b.x, a.y, b.y))
                    .unwrap_or_else(|| "no bounds".into());
                let mut summary = format!(
                    "Start a job on {}: {} layer(s), {:.0} mm of burning, about {}. Bounds: {bounds}.",
                    self.laser.profile_name(),
                    job.layers.len(),
                    stats.cut_mm,
                    crate::dialogs::format_duration(stats.seconds)
                );
                for (i, why) in &job.skipped {
                    summary.push_str(&format!("\nLayer {}: {why}", er_doc::layer_label(*i)));
                }
                let mut warnings = er_doc::outline::issues(&self.doc);
                if self.laser.settings.cut_selected {
                    warnings.retain(|issue| issue.shapes.iter().any(|id| self.selection.contains(id)));
                }
                if let Some(notice) = Self::outline_warning_summary(&warnings) {
                    summary.push_str(&format!("\n\n{notice}\n\nDo you want to continue?"));
                }
                Ok(summary)
            }
            "machine_resume_job" => {
                self.mcp_require_connected()?;
                if !self.laser.device.job_running() {
                    return Err("No job is running.".into());
                }
                Ok(format!("Resume the paused job on {}.", self.laser.profile_name()))
            }
            _ => Ok(format!("{} {}", spec.description, serde_json::to_string(args).unwrap_or_default())),
        }
    }

    fn mcp_require_connected(&self) -> Result<(), String> {
        if self.laser.device.connected { Ok(()) } else { Err("Not connected to a machine.".into()) }
    }

    fn mcp_require_idle(&self) -> Result<(), String> {
        if self.laser.device.job_running() { Err("A job is running. Stop it before moving the machine.".into()) } else { Ok(()) }
    }

    /// The Settings window section: server on/off, URL and token, risk agreement, tool toggles.
    pub(crate) fn mcp_settings_section(&mut self, ui: &mut egui::Ui) {
        let mut s = self.mcp_settings.clone();
        let before = s.clone();
        let error = self.mcp_error.clone();
        let running = self.mcp.as_ref().map(|m| m.port);
        let log = self.mcp_log.clone();

        ui.strong("MCP server (AI assistants)");
        ui.weak("Let an AI client on this computer use EtchRay's design tools and, if you allow it, the laser through the Model Context Protocol. Off by default; listens on 127.0.0.1 only.");
        ui.checkbox(&mut s.enabled, "Run the local MCP server");
        if s.enabled {
            let url = format!("http://127.0.0.1:{}/mcp", s.port);
            ui.horizontal(|ui| {
                ui.label("URL");
                ui.monospace(egui::RichText::new(&url).strong());
                if ui.small_button("Copy URL").clicked() {
                    ui.ctx().copy_text(url);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Port");
                ui.add(egui::DragValue::new(&mut s.port).range(1024..=65535));
                ui.label("Token");
                ui.monospace(egui::RichText::new(&s.token).strong());
                if ui.small_button("Copy token").clicked() {
                    ui.ctx().copy_text(s.token.clone());
                }
                if ui.small_button("New token").clicked() {
                    s.token = new_token();
                }
            });
            ui.weak("In the AI client add an HTTP MCP server at this URL and send the token as 'Authorization: Bearer <token>'. Only connect clients you trust: some tools read and write files at paths the client chooses.");
            if let Some(e) = &error {
                ui.colored_label(egui::Color32::from_rgb(220, 70, 70), e);
            } else if let Some(port) = running {
                ui.colored_label(egui::Color32::from_rgb(80, 170, 90), format!("Listening on 127.0.0.1:{port} (this computer only)."));
            }
            ui.add_space(4.0);
            ui.strong("Work directly with your machines");
            let risk = ui.checkbox(&mut s.allow_machine, "I understand the risk and allow AI tools to move or fire my laser");
            if risk.changed() {
                self.status = if s.allow_machine {
                    "AI machine access allowed. Starting or resuming a laser job still asks you first.".into()
                } else {
                    "AI machine access turned off.".into()
                };
            }
            ui.weak("Machine tools are hidden from the AI until this is ticked. Starting or resuming a laser job still asks you to approve it in an EtchRay window first. Laser-off moving, homing, framing, connecting, read-only status, Pause and Stop do not ask. Never leave a laser unattended.");
            ui.add_space(4.0);
            let on_count = ALL_TOOLS.iter().filter(|t| tool_enabled(&s, t)).count();
            egui::CollapsingHeader::new(format!("Tools ({on_count}/{} enabled)", ALL_TOOLS.len()))
                .id_salt("mcp-tools")
                .default_open(false)
                .show(ui, |ui| {
                    ui.weak("Discovery only lists enabled tools. Turn off anything this AI client should not be able to use.");
                    for category in [ToolCategory::Document, ToolCategory::Machine] {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(category.label()).strong());
                        for spec in ALL_TOOLS.iter().filter(|t| t.category == category) {
                            let blocked = spec.category == ToolCategory::Machine && !s.allow_machine;
                            let mut on = !s.disabled_tools.contains(spec.name);
                            let resp = ui
                                .add_enabled(!blocked, egui::Checkbox::new(&mut on, spec.name))
                                .tip(spec.description);
                            if resp.changed() {
                                if on {
                                    s.disabled_tools.remove(spec.name);
                                } else {
                                    s.disabled_tools.insert(spec.name.to_string());
                                }
                            }
                        }
                    }
                });
            if !log.is_empty() {
                egui::CollapsingHeader::new("Recent MCP activity")
                    .id_salt("mcp-activity")
                    .default_open(false)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("mcp-log").max_height(140.0).show(ui, |ui| {
                            for entry in log.iter().rev() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.monospace(entry.time.clone());
                                    ui.monospace(egui::RichText::new(&entry.tool).strong());
                                    if entry.ok {
                                        ui.label(entry.detail.clone());
                                    } else {
                                        ui.colored_label(egui::Color32::from_rgb(220, 80, 50), entry.detail.clone());
                                    }
                                });
                            }
                        });
                    });
            }
        }
        if s != before {
            self.mcp_settings = s;
        }
    }

    fn mcp_execute_tool(&mut self, name: &str, args: &Value) -> Result<ToolReply, String> {
        match name {
            "get_document_summary" => Ok(ToolReply::json(self.mcp_document_summary())),
            "list_shapes" => self.mcp_list_shapes(args).map(ToolReply::json),
            "list_layers" => self.mcp_list_layers(args).map(ToolReply::json),
            "create_shape" => self.mcp_create_shape(args).map(ToolReply::json),
            "import_svg" => self.mcp_import_svg(args).map(ToolReply::json),
            "import_file" => self.mcp_import_file(args).map(ToolReply::json),
            "update_shapes" => self.mcp_update_shapes(args).map(ToolReply::json),
            "delete_shapes" => self.mcp_delete_shapes(args).map(ToolReply::json),
            "boolean_operation" => self.mcp_boolean(args).map(ToolReply::json),
            "offset_shapes" => self.mcp_offset(args).map(ToolReply::json),
            "update_layer" => self.mcp_update_layer(args).map(ToolReply::json),
            "delete_duplicates" => {
                self.checkpoint_named("MCP: delete duplicates");
                let removed = edit::delete_duplicates(&mut self.doc);
                self.prune_selection();
                self.status = format!("MCP: removed {removed} duplicate shape(s)");
                Ok(ToolReply::json(json!({"removed": removed})))
            }
            "check_design" => self.mcp_check_design().map(ToolReply::json),
            "render_preview" => self.mcp_render_preview(args),
            "undo" => {
                let label = self.history.undo_labels().first().map(|s| s.to_string());
                self.undo();
                self.status = format!("MCP: undo{}", label.as_ref().map(|l| format!(" {l}")).unwrap_or_default());
                Ok(ToolReply::json(json!({
                    "undone": label,
                    "can_undo": self.history.can_undo(),
                    "can_redo": self.history.can_redo()
                })))
            }
            "redo" => {
                let label = self.history.redo_labels().first().map(|s| s.to_string());
                self.redo();
                self.status = format!("MCP: redo{}", label.as_ref().map(|l| format!(" {l}")).unwrap_or_default());
                Ok(ToolReply::json(json!({
                    "redone": label,
                    "can_undo": self.history.can_undo(),
                    "can_redo": self.history.can_redo()
                })))
            }
            "save_document" => self.mcp_save_document(args).map(ToolReply::json),
            "open_document" => self.mcp_open_document(args).map(ToolReply::json),
            "new_document" => self.mcp_new_document(args).map(ToolReply::json),
            "export_svg" => self.mcp_export_svg(args).map(ToolReply::json),
            "export_dxf" => self.mcp_export_dxf(args).map(ToolReply::json),
            "get_machine_status" => Ok(ToolReply::json(self.mcp_machine_status())),
            "machine_connect" => self.mcp_machine_connect().map(ToolReply::json),
            "machine_disconnect" => self.mcp_machine_disconnect().map(ToolReply::json),
            "machine_jog" => self.mcp_machine_jog(args).map(ToolReply::json),
            "machine_move_to" => self.mcp_machine_move_to(args).map(ToolReply::json),
            "machine_home" => self.mcp_machine_home().map(ToolReply::json),
            "machine_frame" => self.mcp_machine_frame().map(ToolReply::json),
            "machine_start_job" => self.mcp_machine_start_job().map(ToolReply::json),
            "machine_pause_job" => self.mcp_machine_pause().map(ToolReply::json),
            "machine_resume_job" => self.mcp_machine_resume().map(ToolReply::json),
            "machine_stop_job" => self.mcp_machine_stop().map(ToolReply::json),
            other => Err(format!("Unknown tool: {other}")),
        }
    }

    // --- Document tools ----------------------------------------------------------

    fn mcp_document_summary(&self) -> Value {
        json!({
            "bed_mm": {"width": self.doc.bed_size.0, "height": self.doc.bed_size.1},
            "shape_count": self.doc.shapes.len(),
            "shape_ids": self.doc.shapes.iter().map(|s| s.id).collect::<Vec<_>>(),
            "selected_ids": self.selection.iter().copied().collect::<Vec<_>>(),
            "current_layer": self.current_layer,
            "file": self.file.as_ref().map(|p| p.display().to_string()),
            "dirty": self.revision != self.saved_revision,
            "machine": self.laser.profile_name(),
            "can_undo": self.history.can_undo(),
            "can_redo": self.history.can_redo(),
            "mcp": {
                "allow_machine": self.mcp_settings.allow_machine
            }
        })
    }

    fn mcp_list_shapes(&self, args: &Value) -> Result<Value, String> {
        let layer = layer_arg(args, "layer", None)?;
        let limit = int_or(args, "limit", 200)?.clamp(1, 2000) as usize;
        let all: Vec<_> = self
            .doc
            .shapes
            .iter()
            .filter(|s| layer.is_none_or(|l| s.layer == l))
            .collect();
        let total = all.len();
        let shapes: Vec<Value> = all.into_iter().take(limit).map(shape_json).collect();
        Ok(json!({"total": total, "returned": shapes.len(), "shapes": shapes}))
    }

    fn mcp_list_layers(&self, args: &Value) -> Result<Value, String> {
        let all = opt_bool(args, "all")?.unwrap_or(false);
        let order = self.doc.layer_order();
        let indices: Vec<usize> = if all {
            order
        } else {
            let used = self.doc.used_layers();
            order.into_iter().filter(|i| used.contains(i) || *i == self.current_layer).collect()
        };
        let layers: Vec<Value> = indices
            .into_iter()
            .filter(|i| *i < LAYER_COUNT)
            .enumerate()
            .map(|(position, i)| {
                let l = &self.doc.layers[i];
                json!({
                    "order": position + 1,
                    "index": i,
                    "label": er_doc::layer_label(i),
                    "name": l.name,
                    "mode": mode_name(l.mode),
                    "speed": l.speed,
                    "min_power": l.min_power,
                    "max_power": l.max_power,
                    "passes": l.passes,
                    "interval": l.interval,
                    "output": l.output,
                    "visible": l.visible,
                    "shape_count": self.doc.shapes.iter().filter(|s| s.layer == i).count()
                })
            })
            .collect();
        Ok(json!({"layers": layers}))
    }

    fn mcp_create_shape(&mut self, args: &Value) -> Result<Value, String> {
        let kind = need_str(args, "kind")?.to_ascii_lowercase();
        let layer = layer_arg(args, "layer", Some(self.current_layer))?.unwrap_or(self.current_layer);
        let bed = self.doc.bed_size;
        let x = num_or(args, "x", bed.0 / 2.0)?;
        let y = num_or(args, "y", bed.1 / 2.0)?;
        let rotation = num_or(args, "rotation_degrees", 0.0)?;
        let at_centre = Affine::translate((x, y)) * Affine::rotate(rotation.to_radians());
        let (kind_value, transform) = match kind.as_str() {
            "rect" | "rectangle" => {
                let width = need_positive(args, "width")?;
                let height = need_positive(args, "height")?;
                let corner_radius = num_or(args, "corner_radius", 0.0)?.max(0.0);
                (ShapeKind::Rect { width, height, corner_radius }, at_centre)
            }
            "ellipse" | "circle" => {
                let width = need_positive(args, "width")?;
                let height = if kind == "circle" { width } else { need_positive(args, "height")? };
                (ShapeKind::Ellipse { radius_x: width / 2.0, radius_y: height / 2.0 }, at_centre)
            }
            "polygon" => {
                let sides = need_positive(args, "sides")?.round() as u32;
                if sides < 3 {
                    return Err("'sides' must be at least 3.".into());
                }
                let radius = need_positive(args, "radius")?;
                (ShapeKind::Polygon { sides, radius }, at_centre)
            }
            "star" => {
                let points = need_positive(args, "points")?.round() as u32;
                if points < 3 {
                    return Err("'points' must be at least 3.".into());
                }
                let outer = need_positive(args, "outer_radius")?;
                let inner = need_positive(args, "inner_radius")?;
                if inner >= outer {
                    return Err("'inner_radius' must be smaller than 'outer_radius'.".into());
                }
                (ShapeKind::Star { points, outer, inner }, at_centre)
            }
            "text" => {
                let text = need_str(args, "text")?.to_string();
                if text.trim().is_empty() {
                    return Err("'text' must not be empty.".into());
                }
                let height = need_positive(args, "height")?;
                let font = opt_str(args, "font")?.map(str::to_string).unwrap_or_else(|| self.fonts.default_family());
                let bold = opt_bool(args, "bold")?.unwrap_or(false);
                let italic = opt_bool(args, "italic")?.unwrap_or(false);
                let style = TextStyle::default();
                let outline = self
                    .fonts
                    .outline(&text, &font, height, bold, italic, &style)
                    .ok_or_else(|| format!("Could not render text with font '{font}' (try another installed font)."))?;
                (ShapeKind::Text { text, font, height, bold, italic, style, outline }, at_centre)
            }
            "barcode" => {
                let content = need_str(args, "content")?.to_string();
                if content.is_empty() {
                    return Err("'content' must not be empty.".into());
                }
                let symbology = match opt_str(args, "symbology")?.unwrap_or("qr").to_ascii_lowercase().as_str() {
                    "qr" | "qrcode" | "qr_code" => er_doc::Symbology::Qr,
                    "qr_logo" | "qrlogo" | "qr_with_logo" => er_doc::Symbology::QrLogo,
                    "code128" | "code_128" => er_doc::Symbology::Code128,
                    other => return Err(format!("Unknown barcode symbology '{other}'. Use qr, qr_logo or code128.")),
                };
                let size = num_or(args, "size", 20.0)?;
                if size <= 0.0 {
                    return Err("'size' must be positive.".into());
                }
                let outline = er_io::barcode::outline(symbology, &content, size)?;
                (ShapeKind::Barcode { symbology, content, size, outline }, at_centre)
            }
            "path" | "polyline" | "line" => {
                let path = if let Some(d) = opt_str(args, "d")? {
                    BezPath::from_svg(d).map_err(|e| format!("Invalid SVG path data: {e}"))?
                } else if let Some(points) = args.get("polyline").and_then(Value::as_array) {
                    let mut pts = Vec::with_capacity(points.len());
                    for item in points {
                        let pair = item.as_array().filter(|p| p.len() == 2).ok_or("'polyline' must be an array of [x, y] pairs.")?;
                        let px = pair[0].as_f64().ok_or("'polyline' coordinates must be numbers.")?;
                        let py = pair[1].as_f64().ok_or("'polyline' coordinates must be numbers.")?;
                        pts.push(Point::new(px, py));
                    }
                    if pts.len() < 2 {
                        return Err("'polyline' needs at least two points.".into());
                    }
                    let closed = opt_bool(args, "closed")?.unwrap_or(true) && kind != "line";
                    er_geom::polyline_path(&pts, closed)
                } else {
                    return Err("Path shapes need 'polyline' [[x, y], ...] or 'd' (SVG path data).".into());
                };
                let px = opt_num(args, "x")?.unwrap_or(0.0);
                let py = opt_num(args, "y")?.unwrap_or(0.0);
                let transform = Affine::translate((px, py)) * Affine::rotate(rotation.to_radians());
                (ShapeKind::Path(path), transform)
            }
            other => return Err(format!("Unknown shape kind '{other}'. Use rect, ellipse, polygon, star, text, barcode or path.")),
        };
        self.checkpoint_named(&format!("MCP: add {kind}"));
        let id = self.doc.add_shape(kind_value, transform, layer);
        self.selection = BTreeSet::from([id]);
        let shape = self.doc.shape(id).expect("just added shape exists");
        let type_name = shape.kind.type_name();
        let bounds = shape.bounds();
        self.status = format!("MCP: added {type_name} (#{id})");
        Ok(json!({"id": id, "type": type_name, "layer": layer, "bounds": bounds_json(bounds)}))
    }

    fn mcp_import_svg(&mut self, args: &Value) -> Result<Value, String> {
        let svg = need_str(args, "svg")?;
        let er_io::ImportResult { shapes, warnings } = er_io::svg::import(svg.as_bytes(), self.fonts.database())?;
        if shapes.is_empty() {
            return Err("No shapes found in the SVG.".into());
        }
        self.checkpoint_named("MCP: import SVG");
        let mut ids = BTreeSet::new();
        for s in shapes {
            let layer = s.color.map(er_io::nearest_layer).unwrap_or(self.current_layer);
            ids.insert(self.doc.add_shape(ShapeKind::Path(s.path), Affine::IDENTITY, layer));
        }
        if ids.len() > 1 {
            self.doc.group(&ids);
        }
        self.place_on_bed(&ids);
        self.selection = ids.clone();
        let bounds = self.doc.bounds_of(ids.iter().copied());
        self.status = format!("MCP: imported {} shape(s) from SVG", ids.len());
        Ok(json!({"shape_ids": ids, "count": ids.len(), "bounds": bounds_json(bounds), "warnings": warnings}))
    }

    fn mcp_import_file(&mut self, args: &Value) -> Result<Value, String> {
        let path = PathBuf::from(need_str(args, "path")?);
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext.is_empty() {
            return Err("The file path needs an extension.".into());
        }
        if er_io::IMAGE_EXTENSIONS.contains(&ext.as_str()) || ext == "psd" || ext == "psb" {
            return Err("Image files open a placement dialog in EtchRay and are not supported by import_file yet. Use SVG or another vector format.".into());
        }
        self.import_file(&path)?;
        let ids: Vec<u64> = self.selection.iter().copied().collect();
        Ok(json!({"shape_ids": ids, "count": ids.len(), "status": self.status}))
    }

    fn mcp_update_shapes(&mut self, args: &Value) -> Result<Value, String> {
        let ids = ids_arg(args)?;
        let sel = self.mcp_shape_set(&ids)?;
        let dx = opt_num(args, "dx")?;
        let dy = opt_num(args, "dy")?;
        let rotate = opt_num(args, "rotate_degrees")?;
        let layer = layer_arg(args, "layer", None)?;
        let locked = opt_bool(args, "locked")?;
        if dx.is_none() && dy.is_none() && rotate.is_none() && layer.is_none() && locked.is_none() {
            return Err("Nothing to update: give dx, dy, rotate_degrees, layer or locked.".into());
        }
        if (dx.unwrap_or(0.0) != 0.0 || dy.unwrap_or(0.0) != 0.0 || rotate.unwrap_or(0.0) != 0.0)
            && ids.iter().any(|id| self.doc.shape(*id).is_some_and(|s| s.locked))
        {
            return Err("One or more shapes are locked. Unlock them first (locked: false).".into());
        }
        self.checkpoint_named("MCP: update shapes");
        if dx.unwrap_or(0.0) != 0.0 || dy.unwrap_or(0.0) != 0.0 {
            edit::translate(&mut self.doc, &sel, Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0)));
        }
        if let Some(deg) = rotate
            && deg != 0.0
        {
            edit::rotate(&mut self.doc, &sel, deg);
        }
        if layer.is_some() || locked.is_some() {
            for shape in self.doc.shapes.iter_mut().filter(|s| sel.contains(&s.id)) {
                if let Some(l) = layer {
                    shape.layer = l;
                }
                if let Some(lock) = locked {
                    shape.locked = lock;
                }
            }
        }
        self.selection = sel;
        let bounds = self.doc.bounds_of(ids.iter().copied());
        self.status = format!("MCP: updated {} shape(s)", ids.len());
        Ok(json!({"updated": ids, "bounds": bounds_json(bounds), "layer": layer, "locked": locked}))
    }

    fn mcp_delete_shapes(&mut self, args: &Value) -> Result<Value, String> {
        let ids = ids_arg(args)?;
        let sel = self.mcp_shape_set(&ids)?;
        if ids.iter().any(|id| self.doc.shape(*id).is_some_and(|s| s.locked)) {
            return Err("One or more shapes are locked. Unlock them first (update_shapes with locked: false).".into());
        }
        self.checkpoint_named("MCP: delete shapes");
        let removed = self.doc.remove_where(|id| sel.contains(&id));
        self.selection.retain(|id| !sel.contains(id));
        self.status = format!("MCP: deleted {removed} shape(s)");
        Ok(json!({"removed": removed}))
    }

    fn mcp_boolean(&mut self, args: &Value) -> Result<Value, String> {
        let ids = ids_arg(args)?;
        if ids.len() < 2 {
            return Err("boolean_operation needs at least two shape ids.".into());
        }
        let sel = self.mcp_shape_set(&ids)?;
        if ids.iter().any(|id| self.doc.shape(*id).is_some_and(|s| s.locked)) {
            return Err("One or more shapes are locked. Unlock them first.".into());
        }
        let op = match need_str(args, "operation")?.to_ascii_lowercase().as_str() {
            "union" => er_geom::ops::BooleanOp::Union,
            "subtract" | "difference" => er_geom::ops::BooleanOp::Subtract,
            "intersect" | "intersection" => er_geom::ops::BooleanOp::Intersect,
            other => return Err(format!("Unknown boolean operation '{other}'. Use union, subtract or intersect.")),
        };
        self.checkpoint_named("MCP: boolean");
        let id = edit::boolean(&mut self.doc, &sel, op).ok_or("The boolean operation produced no shape. The shapes must be closed and overlap or contain one another.")?;
        self.selection = BTreeSet::from([id]);
        let bounds = self.doc.shape(id).and_then(|s| s.bounds());
        self.status = format!("MCP: boolean result is shape #{id}");
        Ok(json!({"id": id, "bounds": bounds_json(bounds)}))
    }

    fn mcp_offset(&mut self, args: &Value) -> Result<Value, String> {
        let ids = ids_arg(args)?;
        let sel = self.mcp_shape_set(&ids)?;
        let distance = need_num(args, "distance")?;
        if distance == 0.0 {
            return Err("'distance' must not be zero.".into());
        }
        let first_layer = self.doc.shape(ids[0]).map(|s| s.layer).unwrap_or(self.current_layer);
        let layer = layer_arg(args, "layer", Some(first_layer))?.unwrap_or(first_layer);
        let delete_originals = opt_bool(args, "delete_originals")?.unwrap_or(false);
        if delete_originals && ids.iter().any(|id| self.doc.shape(*id).is_some_and(|s| s.locked)) {
            return Err("One or more shapes are locked. Unlock them before deleting originals.".into());
        }
        self.checkpoint_named("MCP: offset");
        let id = edit::offset(&mut self.doc, &sel, distance, layer, delete_originals)
            .ok_or("The offset produced no shape. The shapes must be closed and the distance must keep them non-empty.")?;
        self.selection = BTreeSet::from([id]);
        let bounds = self.doc.shape(id).and_then(|s| s.bounds());
        self.status = format!("MCP: offset result is shape #{id}");
        Ok(json!({"id": id, "distance": distance, "delete_originals": delete_originals, "bounds": bounds_json(bounds)}))
    }

    fn mcp_update_layer(&mut self, args: &Value) -> Result<Value, String> {
        let index = layer_arg(args, "layer", None)?.ok_or("'layer' is required.")?;
        let name = opt_str(args, "name")?.map(str::to_string);
        let mode = opt_str(args, "mode")?.map(parse_mode).transpose()?;
        let speed = opt_num(args, "speed")?;
        if speed.is_some_and(|v| v <= 0.0) {
            return Err("'speed' must be positive.".into());
        }
        let min_power = opt_num(args, "min_power")?;
        let max_power = opt_num(args, "max_power")?;
        for (label, value) in [("min_power", min_power), ("max_power", max_power)] {
            if value.is_some_and(|v| !(0.0..=100.0).contains(&v)) {
                return Err(format!("'{label}' must be between 0 and 100."));
            }
        }
        let passes = opt_num(args, "passes")?;
        if passes.is_some_and(|v| v < 1.0) {
            return Err("'passes' must be at least 1.".into());
        }
        let interval = opt_num(args, "interval")?;
        if interval.is_some_and(|v| v <= 0.0) {
            return Err("'interval' must be positive.".into());
        }
        let output = opt_bool(args, "output")?;
        let visible = opt_bool(args, "visible")?;
        if name.is_none() && mode.is_none() && speed.is_none() && min_power.is_none() && max_power.is_none() && passes.is_none() && interval.is_none() && output.is_none() && visible.is_none() {
            return Err("Nothing to update: give at least one of name, mode, speed, min_power, max_power, passes, interval, output or visible.".into());
        }
        self.checkpoint_named("MCP: update layer");
        let l = &mut self.doc.layers[index];
        if let Some(v) = name {
            l.name = v;
        }
        if let Some(v) = mode {
            l.mode = v;
        }
        if let Some(v) = speed {
            l.speed = v;
        }
        if let Some(v) = min_power {
            l.min_power = v;
        }
        if let Some(v) = max_power {
            l.max_power = v;
        }
        if let Some(v) = passes {
            l.passes = v.round().max(1.0) as u32;
        }
        if let Some(v) = interval {
            l.interval = v;
        }
        if let Some(v) = output {
            l.output = v;
        }
        if let Some(v) = visible {
            l.visible = v;
        }
        let l = &self.doc.layers[index];
        self.status = format!("MCP: updated layer {}", er_doc::layer_label(index));
        Ok(json!({
            "index": index,
            "label": er_doc::layer_label(index),
            "name": l.name,
            "mode": mode_name(l.mode),
            "speed": l.speed,
            "min_power": l.min_power,
            "max_power": l.max_power,
            "passes": l.passes,
            "interval": l.interval,
            "output": l.output,
            "visible": l.visible
        }))
    }

    fn mcp_check_design(&self) -> Result<Value, String> {
        let report = er_doc::check::check(&self.doc, self.doc.bed_size);
        let findings: Vec<Value> = report
            .findings
            .iter()
            .map(|f| json!({
                "problem": problem_name(f.problem),
                "description": f.problem.describe(),
                "shape_ids": f.shapes.iter().copied().collect::<Vec<_>>()
            }))
            .collect();
        let outlines: Vec<Value> = report
            .outlines
            .iter()
            .map(|o| json!({
                "layer": o.layer,
                "layer_label": er_doc::layer_label(o.layer),
                "hint": o.hint,
                "message": o.message,
                "shape_ids": o.shapes.iter().copied().collect::<Vec<_>>()
            }))
            .collect();
        Ok(json!({
            "ok": findings.is_empty() && outlines.is_empty(),
            "findings": findings,
            "open_outlines": outlines
        }))
    }

    fn mcp_render_preview(&self, args: &Value) -> Result<ToolReply, String> {
        let max_pixels = int_or(args, "max_pixels", 1000)?.clamp(200, 2000) as f64;
        let material = match opt_str(args, "material")?.unwrap_or("plywood").to_ascii_lowercase().as_str() {
            "plywood" => er_job::render::Material::Plywood,
            "walnut" => er_job::render::Material::Walnut,
            "slate" => er_job::render::Material::Slate,
            "black_anodised" | "black_anodized" | "acrylic" => er_job::render::Material::BlackAnodised,
            "clear_acrylic" => er_job::render::Material::ClearAcrylic,
            "leather" => er_job::render::Material::Leather,
            "cardboard" => er_job::render::Material::Cardboard,
            other => return Err(format!("Unknown preview material '{other}'.")),
        };
        let job = self.design_job()?;
        let bed = self.doc.bed_size;
        crate::laser::Laser::check(&job, bed)?;
        let cfg = self.laser.machine(bed);
        let stats = job.stats(self.laser.head_position(bed).unwrap_or(Point::ORIGIN), cfg.rapid_speed);
        let k = (max_pixels / bed.0.max(bed.1).max(1.0)).clamp(0.05, 4.0);
        let area = Rect::new(0.0, 0.0, bed.0, bed.1);
        let moment = er_job::Moment { done: usize::MAX, along: None, head: Point::ORIGIN, layer: None };
        let picture = er_job::render::render(&job, area, k, material, &moment);
        let image = image::RgbImage::from_raw(picture.width as u32, picture.height as u32, picture.rgb)
            .ok_or("Could not build the preview image.")?;
        let mut png = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut png);
        image.write_to(&mut cursor, image::ImageFormat::Png).map_err(|e| format!("Could not encode PNG preview: {e}"))?;
        let summary = json!({
            "bed_mm": {"width": bed.0, "height": bed.1},
            "image": {"width": picture.width, "height": picture.height, "material": material.label()},
            "layers": job.layers.len(),
            "skipped_layers": job.skipped.iter().map(|(i, why)| json!({"layer": i, "layer_label": er_doc::layer_label(*i), "reason": why})).collect::<Vec<_>>(),
            "stats": {
                "cut_mm": stats.cut_mm,
                "travel_mm": stats.travel_mm,
                "seconds": stats.seconds
            }
        });
        Ok(ToolReply {
            text: serde_json::to_string_pretty(&summary).unwrap_or_default(),
            image_png: Some(png),
        })
    }

    fn mcp_save_document(&mut self, args: &Value) -> Result<Value, String> {
        let path = match opt_str(args, "path")? {
            Some(p) => PathBuf::from(p),
            None => self.file.clone().ok_or("This design has not been saved yet; give a 'path' to save it.")?,
        };
        let (embedded, warnings) = self.save_to_path(&path)?;
        self.status = format!("Saved {}", path.display());
        Ok(json!({
            "path": path.display().to_string(),
            "embedded_fonts": embedded,
            "font_warnings": warnings
        }))
    }

    fn mcp_open_document(&mut self, args: &Value) -> Result<Value, String> {
        if self.revision != self.saved_revision {
            return Err("The current design has unsaved changes. Save it first (save_document), or start a new document after saving.".into());
        }
        let path = PathBuf::from(need_str(args, "path")?);
        let doc = er_doc::Document::load(&path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        let problems = self.fonts.add_embedded(&doc.embedded_fonts);
        if let Some(rotary) = &doc.rotary {
            self.laser.apply_project_rotary(rotary);
        }
        self.doc = doc;
        self.history.clear();
        self.selection.clear();
        self.revision += 1;
        self.saved_revision = self.revision;
        self.file = Some(path.clone());
        crate::recovery::remember(&mut self.prefs.recent, &path);
        self.canvas.request_fit();
        self.status = format!("MCP: opened {}", path.display());
        let mut result = self.mcp_document_summary();
        if !problems.is_empty() {
            result["font_warnings"] = json!(problems);
        }
        Ok(result)
    }

    fn mcp_new_document(&mut self, args: &Value) -> Result<Value, String> {
        if self.revision != self.saved_revision {
            return Err("The current design has unsaved changes. Save it first (save_document).".into());
        }
        let width = opt_num(args, "width")?.unwrap_or(600.0);
        let height = opt_num(args, "height")?.unwrap_or(400.0);
        if width <= 0.0 || height <= 0.0 {
            return Err("Work area width and height must be positive.".into());
        }
        self.doc = er_doc::Document::default();
        self.doc.bed_size = (width, height);
        self.history.clear();
        self.selection.clear();
        self.revision += 1;
        self.saved_revision = self.revision;
        self.file = None;
        self.canvas.request_fit();
        self.status = "MCP: new document".into();
        Ok(self.mcp_document_summary())
    }

    fn mcp_export_svg(&mut self, args: &Value) -> Result<Value, String> {
        let path = PathBuf::from(need_str(args, "path")?);
        let svg = er_io::svg::export(&self.doc);
        std::fs::write(&path, &svg).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
        self.status = format!("Exported {}", path.display());
        Ok(json!({"path": path.display().to_string(), "bytes": svg.len()}))
    }

    fn mcp_export_dxf(&mut self, args: &Value) -> Result<Value, String> {
        let path = PathBuf::from(need_str(args, "path")?);
        let (bytes, notes) = er_io::dxf_export::export(&self.doc)?;
        std::fs::write(&path, &bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
        self.status = format!("Exported {}", path.display());
        Ok(json!({"path": path.display().to_string(), "bytes": bytes.len(), "notes": notes}))
    }

    // --- Machine tools -----------------------------------------------------------

    fn mcp_machine_status(&self) -> Value {
        let d = &self.laser.device;
        let progress = d.progress.map(|(done, total, what)| {
            json!({"done": done, "total": total, "what": what, "fraction": done as f64 / total.max(1) as f64})
        });
        json!({
            "machine": self.laser.profile_name(),
            "bed_mm": {"width": self.doc.bed_size.0, "height": self.doc.bed_size.1},
            "connected": d.connected,
            "description": d.description,
            "state": d.state.as_ref().map(|s| s.state.clone()),
            "position_mm": d.state.as_ref().map(|s| json!({"x": s.x, "y": s.y, "z": s.z})),
            "job_running": d.job_running(),
            "paused": d.paused,
            "progress": progress,
            "message": d.message,
            "elapsed_s": d.job_started.map(|start| d.job_finished.unwrap_or_else(Instant::now).duration_since(start).as_secs_f64()),
            "estimate_s": self.laser.job_estimate.get(),
            "can_move": d.connected && !d.job_running(),
            "approval_required_for_starting_laser": true
        })
    }

    fn mcp_machine_connect(&mut self) -> Result<Value, String> {
        if !self.laser.has_machine() {
            return Err("No machine is configured in EtchRay yet.".into());
        }
        if self.laser.device.connected {
            return Err("Already connected.".into());
        }
        self.laser.connect();
        let message = self.laser.device.message.clone();
        self.status = "MCP: connecting to the machine".into();
        Ok(json!({"requested": true, "machine": self.laser.profile_name(), "message": message}))
    }

    fn mcp_machine_disconnect(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        self.laser.device.send(DeviceCmd::Disconnect);
        self.status = "MCP: disconnecting from the machine".into();
        Ok(json!({"requested": true}))
    }

    fn mcp_machine_jog(&mut self, args: &Value) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        let dx = num_or(args, "dx_mm", 0.0)?;
        let dy = num_or(args, "dy_mm", 0.0)?;
        if dx == 0.0 && dy == 0.0 {
            return Err("dx_mm and dy_mm are both zero; nothing to move.".into());
        }
        let bed = self.doc.bed_size;
        self.laser.jog(bed, dx, dy);
        self.status = format!("MCP: jog X {dx:.1} mm, Y {dy:.1} mm");
        Ok(json!({"requested": true, "dx_mm": dx, "dy_mm": dy}))
    }

    fn mcp_machine_move_to(&mut self, args: &Value) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        let x = need_num(args, "x_mm")?;
        let y = need_num(args, "y_mm")?;
        let bed = self.doc.bed_size;
        let exact = self.laser.move_to_design(bed, Point::new(x, y));
        self.status = format!("MCP: move to X {x:.1} mm, Y {y:.1} mm");
        Ok(json!({"requested": true, "x_mm": x, "y_mm": y, "clamped_to_bed": !exact}))
    }

    fn mcp_machine_home(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        self.laser.device.send(DeviceCmd::Home);
        self.status = "MCP: homing the machine".into();
        Ok(json!({"requested": true}))
    }

    fn mcp_machine_frame(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        let job = self.design_job()?;
        let bed = self.doc.bed_size;
        self.laser.frame(&job, bed)?;
        let bounds = job.bounds().map(|(a, b)| json!({"min_x": a.x, "min_y": a.y, "max_x": b.x, "max_y": b.y}));
        self.status = "MCP: framing (laser off)".into();
        Ok(json!({"requested": true, "bounds": bounds}))
    }

    fn mcp_machine_start_job(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.mcp_require_idle()?;
        let bed = self.doc.bed_size;
        let job = self.design_job()?;
        crate::laser::Laser::check(&job, bed)?;
        let stats = job.stats(self.laser.head_position(bed).unwrap_or(Point::ORIGIN), self.laser.machine(bed).rapid_speed);
        let sent = self.laser.start_after_confirmation(&job, bed, "Start this job on the laser?")?;
        if sent {
            self.status = "Sending job…".into();
            self.after_job_sent();
        }
        Ok(json!({
            "sent": sent,
            "layers": job.layers.len(),
            "stats": {"cut_mm": stats.cut_mm, "travel_mm": stats.travel_mm, "seconds": stats.seconds}
        }))
    }

    fn mcp_machine_pause(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        if !self.laser.device.job_running() {
            return Err("No job is running.".into());
        }
        self.laser.device.set_paused(true);
        self.status = "MCP: paused the job".into();
        Ok(json!({"paused": true}))
    }

    fn mcp_machine_resume(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        if !self.laser.device.job_running() {
            return Err("No job is running.".into());
        }
        self.laser.device.set_paused(false);
        self.status = "MCP: resumed the job".into();
        Ok(json!({"paused": false}))
    }

    fn mcp_machine_stop(&mut self) -> Result<Value, String> {
        self.mcp_require_connected()?;
        self.laser.device.stop();
        self.status = "MCP: stopped the job".into();
        Ok(json!({"stopped": true}))
    }

    fn mcp_shape_set(&self, ids: &[u64]) -> Result<Selection, String> {
        let missing: Vec<u64> = ids.iter().copied().filter(|id| self.doc.shape(*id).is_none()).collect();
        if !missing.is_empty() {
            return Err(format!("Unknown shape id(s): {missing:?}"));
        }
        Ok(ids.iter().copied().collect())
    }
}

// --- Small argument helpers ------------------------------------------------------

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
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("'{key}' must be a string.")),
    }
}

fn need_num(args: &Value, key: &str) -> Result<f64, String> {
    opt_num(args, key)?.ok_or_else(|| format!("'{key}' is required."))
}

fn num_or(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    Ok(opt_num(args, key)?.unwrap_or(default))
}

fn opt_num(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Ok(Some(n)),
            _ => Err(format!("'{key}' must be a finite number.")),
        },
    }
}

fn need_positive(args: &Value, key: &str) -> Result<f64, String> {
    let value = need_num(args, key)?;
    if value <= 0.0 {
        return Err(format!("'{key}' must be positive."));
    }
    Ok(value)
}

fn int_or(args: &Value, key: &str, default: i64) -> Result<i64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_i64()
            .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
            .ok_or_else(|| format!("'{key}' must be an integer.")),
    }
}

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("'{key}' must be true or false.")),
    }
}

fn ids_arg(args: &Value) -> Result<Vec<u64>, String> {
    let arr = args.get("ids").and_then(Value::as_array).ok_or("'ids' must be an array of shape ids.")?;
    if arr.is_empty() {
        return Err("'ids' must not be empty.".into());
    }
    arr.iter()
        .map(|v| {
            v.as_u64()
                .or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64))
                .ok_or_else(|| "'ids' must contain only non-negative integers.".to_string())
        })
        .collect()
}

fn layer_arg(args: &Value, key: &str, default: Option<usize>) -> Result<Option<usize>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v
                .as_u64()
                .or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64))
                .ok_or_else(|| format!("'{key}' must be a non-negative integer."))? as usize;
            if n >= LAYER_COUNT {
                return Err(format!("'{key}' must be between 0 and {}.", LAYER_COUNT - 1));
            }
            Ok(Some(n))
        }
    }
}

fn parse_mode(text: &str) -> Result<LayerMode, String> {
    let normalized = text.to_ascii_lowercase().replace([' ', '-'], "_");
    match normalized.as_str() {
        "line" => Ok(LayerMode::Line),
        "fill" => Ok(LayerMode::Fill),
        "fill_then_line" | "fillthenline" | "fill+line" => Ok(LayerMode::FillThenLine),
        "image" => Ok(LayerMode::Image),
        other => Err(format!("Unknown layer mode '{other}'. Use line, fill, fill_then_line or image.")),
    }
}

fn mode_name(mode: LayerMode) -> &'static str {
    match mode {
        LayerMode::Line => "line",
        LayerMode::Fill => "fill",
        LayerMode::FillThenLine => "fill_then_line",
        LayerMode::Image => "image",
    }
}

fn problem_name(p: er_doc::check::Problem) -> &'static str {
    use er_doc::check::Problem;
    match p {
        Problem::Duplicate => "duplicate",
        Problem::Overlap => "overlap",
        Problem::Tiny => "tiny",
        Problem::Outside => "outside",
        Problem::Kerf => "kerf",
    }
}

fn bounds_json(bounds: Option<Rect>) -> Value {
    match bounds {
        Some(b) => json!({"x": b.x0, "y": b.y0, "width": b.width(), "height": b.height()}),
        None => Value::Null,
    }
}

fn shape_kind_key(kind: &ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rect { .. } => "rect",
        ShapeKind::Ellipse { .. } => "ellipse",
        ShapeKind::Polygon { .. } => "polygon",
        ShapeKind::Star { .. } => "star",
        ShapeKind::Path(_) => "path",
        ShapeKind::Text { .. } => "text",
        ShapeKind::Image { .. } => "image",
        ShapeKind::Barcode { .. } => "barcode",
    }
}

fn shape_json(shape: &er_doc::Shape) -> Value {
    let mut value = json!({
        "id": shape.id,
        "kind": shape_kind_key(&shape.kind),
        "type": shape.kind.type_name(),
        "layer": shape.layer,
        "layer_label": er_doc::layer_label(shape.layer),
        "locked": shape.locked,
        "group": shape.group,
        "bounds": bounds_json(shape.bounds())
    });
    match &shape.kind {
        ShapeKind::Rect { width, height, corner_radius } => {
            value["width"] = json!(width);
            value["height"] = json!(height);
            value["corner_radius"] = json!(corner_radius);
        }
        ShapeKind::Ellipse { radius_x, radius_y } => {
            value["width"] = json!(radius_x * 2.0);
            value["height"] = json!(radius_y * 2.0);
        }
        ShapeKind::Text { text, font, height, .. } => {
            value["text"] = json!(text);
            value["font"] = json!(font);
            value["height"] = json!(height);
        }
        ShapeKind::Barcode { content, symbology, .. } => {
            value["content"] = json!(content);
            value["symbology"] = json!(symbology.label());
        }
        ShapeKind::Image { width, height, .. } => {
            value["width"] = json!(width);
            value["height"] = json!(height);
        }
        _ => {}
    }
    value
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
    fn machine_tools_need_the_risk_agreement_and_respect_toggles() {
        let mut settings = McpSettings::default();
        let initial = visible_tools(&settings).into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert!(initial.contains(&"create_shape"));
        assert!(!initial.contains(&"machine_start_job"));
        assert!(!initial.contains(&"get_machine_status"));

        settings.allow_machine = true;
        let allowed = visible_tools(&settings).into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert!(allowed.contains(&"machine_start_job"));
        assert!(allowed.contains(&"get_machine_status"));

        settings.disabled_tools.insert("create_shape".into());
        let toggled = visible_tools(&settings).into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert!(!toggled.contains(&"create_shape"));
        assert!(toggled.contains(&"machine_start_job"));
        let listed = tools_json(&settings);
        assert!(listed["tools"].as_array().is_some_and(|a| !a.iter().any(|t| t["name"] == "create_shape")));
    }

    #[test]
    fn bearer_auth_is_checked() {
        assert!(authorized(Some("Bearer secret"), "secret"));
        assert!(authorized(Some("bearer secret"), "secret"));
        assert!(authorized(Some("BEARER secret"), "secret"));
        assert!(!authorized(Some("Basic secret"), "secret"));
        assert!(!authorized(Some("Bearer secret2"), "secret"));
        assert!(!authorized(Some("secret"), "secret"));
        assert!(!authorized(None, "secret"));
        assert!(!authorized(Some("Bearer "), ""));
    }

    #[test]
    fn jsonrpc_requests_round_trip_and_notifications_get_no_reply() {
        let ctx = egui::Context::default();
        let stop = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel::<McpRequest>();
        let ui = std::thread::spawn(move || {
            let req = rx.recv().unwrap();
            assert_eq!(req.method, "tools/list");
            let _ = req.reply.send(Ok(json!({"tools": []})));
        });
        let reply = process_jsonrpc(
            &json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list", "params": {}}),
            &tx,
            &ctx,
            &stop,
        )
        .expect("a request gets a reply");
        ui.join().unwrap();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["tools"], json!([]));

        // Notifications carry no id and produce no response body.
        assert!(process_jsonrpc(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &tx, &ctx, &stop).is_none());
        // A malformed message is an Invalid Request error.
        let bad = process_jsonrpc(&json!({"id": 1, "method": "ping"}), &tx, &ctx, &stop).unwrap();
        assert_eq!(bad["error"]["code"], -32600);
    }

    #[test]
    fn settings_round_trip() {
        let mut settings = McpSettings::default();
        settings.enabled = true;
        settings.port = 9999;
        settings.allow_machine = true;
        settings.disabled_tools.insert("undo".into());
        let json = serde_json::to_string(&settings).unwrap();
        let back: McpSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings, back);
    }

    #[test]
    fn only_firing_tools_need_approval() {
        let confirming: Vec<&str> = ALL_TOOLS.iter().filter(|t| t.confirm).map(|t| t.name).collect();
        assert_eq!(confirming, vec!["machine_start_job", "machine_resume_job"]);
        // Laser-off motion, status and safe controls never prompt.
        for name in [
            "machine_connect",
            "machine_disconnect",
            "machine_jog",
            "machine_move_to",
            "machine_home",
            "machine_frame",
            "machine_pause_job",
            "machine_stop_job",
            "get_machine_status",
        ] {
            let spec = ALL_TOOLS.iter().find(|t| t.name == name).unwrap();
            assert!(!spec.confirm, "{name} should not need approval");
        }
    }
}
