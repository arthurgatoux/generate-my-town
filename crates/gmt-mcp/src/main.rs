//! Serveur MCP stdio : relaie chaque outil à l'application par socket local.
//! stdout est réservé au protocole ; aucun log n'y est écrit.

use gmt_core::ipc::{self, Request};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, ServiceExt};
use std::sync::Arc;

const INSTRUCTIONS: &str = "Generate My Town construit une ville 3D depuis des données ouvertes ; \
l'application doit être ouverte. Boucle de réalisme : 1) get_project_state (ou select_area puis \
generate_layer layer=all) ; 2) architecture : si get_project_state.architecture ne ressemble pas au lieu, set_architecture_style ; monuments : list_landmarks, puis pour chaque bâtiment emblématique : get_building, capture_screenshot \
building_id (du sol au sommet), comparer au monument réel surtout en hauteur, model_landmark (keep_existing=true \
pour ajouter une statue ou une flèche manquante), recapturer et corriger ; 3) list_points_of_interest, pour chaque lieu \
get_streetview_images puis update_building (building_id) ; 4) capture_screenshot pour vérifier, corriger ; \
5) generate_interior pour les lieux à visiter, puis teleport_player inside=true et capture_screenshot. \
Si un outil répond « en cours », rappeler get_project_state jusqu'à busy=null. \
Les images Street View servent à observer : ne pas les enregistrer.";

struct Server;

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "generate-my-town",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = ipc::tools()
            .into_iter()
            .map(|(name, description, schema)| {
                let schema = schema.as_object().cloned().unwrap_or_default();
                Tool::new(name, description, Arc::new(schema))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if !ipc::tools().iter().any(|t| t.0 == request.name) {
            return Err(ErrorData::invalid_params(
                format!("outil inconnu : {}", request.name),
                None,
            ));
        }
        let message = serde_json::json!({
            "tool": request.name,
            "args": request.arguments.unwrap_or_default(),
        });
        // Arguments invalides : erreur d'outil lisible, que Claude peut corriger.
        let parsed: Request = match serde_json::from_value(message) {
            Ok(r) => r,
            Err(e) => return Ok(error(format!("arguments invalides : {e}"))),
        };
        let response = tokio::task::spawn_blocking(move || ipc::call(&parsed))
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(match response {
            Err(e) => error(e.to_string()),
            Ok(r) => match r.error {
                Some(e) => error(e),
                None => {
                    let mut content = Vec::new();
                    if !r.data.is_null() {
                        content.push(ContentBlock::text(r.data.to_string()));
                    }
                    for image in r.images {
                        content.push(ContentBlock::text(image.caption));
                        content.push(ContentBlock::image(image.base64, image.mime));
                    }
                    CallToolResult::success(content).into()
                }
            },
        })
    }
}

fn error(message: String) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(message)]).into()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    Server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
