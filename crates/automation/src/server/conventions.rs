//! Catalog metadata, strict tool envelopes and live resources.
use std::sync::atomic::Ordering;

use rmcp::RoleServer;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ErrorCode, Implementation, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;

use super::{
    Arc, Backend, BatchParams, DocIndex, HEADLESS_FILE_TOOL_ERROR, ListParams, McpError, Parameters, PhotocraftMcp, RunParams, ServerHandler, Value,
    disabled_tool, fail, json,
};
use crate::AutomationErrorCode;

const DOCUMENT: &str = "photocraft://document";
const DOCUMENT_INDEX_PREFIX: &str = "photocraft://document/";
const DOCUMENT_TEMPLATE: &str = "photocraft://document/{index}";
const COMMANDS: &str = "photocraft://commands";
pub const INSTRUCTIONS: &str = "PhotoCraft image editor. Start with doc_new/doc_open. Discover command ids with command_list {\"compact\":true}, then pass the exact id to command_list for parameters and the disabled reason. Edit with command_run or command_batch. \
    Inspect the actual history with doc_inspect before undoing edits or recovering from a failed batch. Use command_run with edit.undo once per undoable history entry added, not once per command. In the desktop app an open transform, crop or dropped-patch box takes edit.undo for its own step and leaves the history unchanged: when the history did not change, use history.undo (and history.redo) to step the document, but that discards the box's uncommitted change and history.redo does not bring it back, so commit or deliberately cancel the box first. Undo does not roll back files written to disk. \
    Inspect with doc_inspect and render_preview; doc_save writes native .pcraft or exports by extension. File paths are relative to the read/write roots granted at launch; agent_folders tells where they are. \
    ui_* tools and control_call, where listed, need the open app (bridge mode). Read photocraft://document and photocraft://commands for live JSON state.";

fn invalid_tool_parameters(message: impl Into<std::borrow::Cow<'static, str>>) -> McpError {
    McpError::invalid_params(message, Some(json!({"code": AutomationErrorCode::InvalidParameters})))
}

fn annotated(mut tool: Tool) -> Tool {
    let words = tool.name.replace('_', " ");
    let mut chars = words.chars();
    let title = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    let read = matches!(
        tool.name.as_ref(),
        "agent_folders" | "command_list" | "doc_inspect" | "session_list" | "render_preview" | "ui_inspect" | "ui_screenshot" | "jobs_list"
    );
    // Changes state without discarding anything: the scoped exports refuse to overwrite a file,
    // and switching the active document edits nothing.
    let additive =
        matches!(tool.name.as_ref(), "doc_new" | "doc_open" | "doc_place" | "doc_place_svg" | "doc_select" | "doc_export_layers" | "doc_export_data_sets");
    let idempotent = read || tool.name == "doc_select";
    tool.title = Some(title.clone());
    tool.annotations = Some(ToolAnnotations::from_raw(Some(title), Some(read), Some(!read && !additive), Some(idempotent), Some(false)));
    Arc::make_mut(&mut tool.input_schema).insert("additionalProperties".into(), json!(false));
    tool
}

fn tool_available(name: &str, headless: bool) -> bool {
    headless || !matches!(name, "doc_place" | "doc_replace_smart_object" | "doc_import_data_sets" | "doc_export_layers" | "doc_export_data_sets")
}

impl PhotocraftMcp {
    async fn ready_with_catalog(&self, context: &RequestContext<RoleServer>) -> Result<(), String> {
        let result = self.ready().await;
        if matches!(&*self.backend, Backend::Live(_)) {
            // Revoking consent can discard a headless session that holds the app's folders.
            let headless = self.headless_session().is_some();
            if self.last_headless_catalog.swap(headless, Ordering::Relaxed) != headless {
                let _ = context.peer.notify_tool_list_changed().await;
            }
        }
        result
    }
}

impl ServerHandler for PhotocraftMcp {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().enable_resources();
        let capabilities = if matches!(&*self.backend, Backend::Live(_)) { capabilities.enable_tool_list_changed() } else { capabilities };
        ServerConfig::new(capabilities.build()).with_server_info(Implementation::new("photocraft", env!("CARGO_PKG_VERSION"))).with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, McpError> {
        let headless = self.headless_session().is_some();
        let ttl_ms = if matches!(&*self.backend, Backend::Live(_)) { 0 } else { 600000 };
        let tools: Vec<_> = self.tool_router.list_all().into_iter().filter(|tool| tool_available(&tool.name, headless)).map(annotated).collect();
        serde_json::from_value(json!({"resultType":"complete", "ttlMs":ttl_ms, "cacheScope":"private", "tools":tools}))
            .map_err(|e| McpError::internal_error(e.to_string(), None))
    }

    async fn call_tool(&self, mut request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        // Keep the old spelling callable through the canonical schema without advertising a second tool.
        if request.name == "doc_render_preview" {
            request.name = "render_preview".into();
        }
        let tool = self.tool_router.get(&request.name);
        let known_tool = tool.is_some();
        if let Some(tool) = tool {
            let properties = tool.input_schema.get("properties").and_then(Value::as_object);
            if let Some(args) = &request.arguments
                && let Some(key) = args.keys().find(|k| properties.is_none_or(|p| !p.contains_key(*k)))
            {
                return Err(invalid_tool_parameters(format!("unknown argument `{key}` for {}", request.name)));
            }
        }
        if request.name == "command_batch" {
            let args = Value::Object(request.arguments.clone().unwrap_or_default());
            let _: BatchParams = serde_json::from_value(args).map_err(|e| invalid_tool_parameters(e.to_string()))?;
        }
        if known_tool && let Err(error) = self.ready_with_catalog(&context).await {
            return Ok(fail(error).into());
        }
        if !tool_available(&request.name, self.headless_session().is_some()) {
            return Ok(disabled_tool(HEADLESS_FILE_TOOL_ERROR.into()).into());
        }
        if request.name == "command_run" && self.headless_session().is_some() {
            let args = Value::Object(request.arguments.clone().unwrap_or_default());
            let params: RunParams = serde_json::from_value(args).map_err(|e| invalid_tool_parameters(e.to_string()))?;
            if params.id == "file.export.renderVideo" {
                return Ok(self.render_video_progress(params.params.unwrap_or_else(|| json!({})), context).await.into());
            }
        }
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await.map_err(|mut error| {
            let code = if !known_tool {
                AutomationErrorCode::UnknownCommand
            } else if error.code == ErrorCode::INVALID_PARAMS {
                AutomationErrorCode::InvalidParameters
            } else {
                AutomationErrorCode::InternalError
            };
            let mut data = match error.data.take() {
                Some(Value::Object(fields)) => fields,
                Some(details) => serde_json::Map::from_iter([("details".into(), details)]),
                None => serde_json::Map::new(),
            };
            data.insert("code".into(), json!(code));
            error.data = Some(Value::Object(data));
            error
        })
    }

    async fn list_resources(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListResourcesResult, McpError> {
        serde_json::from_value(json!({"resultType":"complete", "ttlMs":600000, "cacheScope":"private", "resources":[
            {"uri":DOCUMENT, "name":"document", "title":"Active document", "mimeType":"application/json", "description":"Live doc_inspect state, or an empty session."},
            {"uri":COMMANDS, "name":"commands", "title":"Command catalog", "mimeType":"application/json", "description":"Live command_list including enabled state."}
        ]})).map_err(|e| McpError::internal_error(e.to_string(), None))
    }

    async fn read_resource(&self, request: ReadResourceRequestParams, context: RequestContext<RoleServer>) -> Result<ReadResourceResponse, McpError> {
        if let Err(error) = self.ready_with_catalog(&context).await {
            return Err(McpError::internal_error(error, None));
        }
        let result = match request.uri.as_str() {
            DOCUMENT => self.doc_inspect(Parameters(DocIndex::default())).await?,
            COMMANDS => self.command_list(Parameters(ListParams::default())).await?,
            uri => {
                let index = uri
                    .strip_prefix(DOCUMENT_INDEX_PREFIX)
                    .filter(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|index| index.parse().ok())
                    .ok_or_else(|| McpError::resource_not_found(format!("unknown resource `{uri}`"), None))?;
                self.doc_inspect(Parameters(DocIndex { index: Some(index) })).await?
            }
        };
        let text = result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
        if result.is_error == Some(true) {
            return Err(McpError::internal_error(text, None));
        }
        let result: ReadResourceResult = serde_json::from_value(json!({"resultType":"complete", "ttlMs":0, "cacheScope":"private", "contents":[
            {"uri":request.uri, "mimeType":"application/json", "text":text}
        ]}))
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(result.into())
    }

    async fn list_resource_templates(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::ListResourceTemplatesResult, McpError> {
        serde_json::from_value(json!({"resultType":"complete", "ttlMs":600000, "cacheScope":"private", "resourceTemplates":[
            {"uriTemplate":DOCUMENT_TEMPLATE, "name":"document-by-index", "title":"Open document", "mimeType":"application/json", "description":"Live doc_inspect state for a zero-based index from session_list."}
        ]})).map_err(|e| McpError::internal_error(e.to_string(), None))
    }
}
