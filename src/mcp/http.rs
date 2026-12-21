//! Loopback-only Streamable HTTP for local MCP clients.

use super::{catalog::invalid, ViscaServer};
use axum::{
    http::{Method, StatusCode},
    middleware::map_response,
    response::Response,
};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use std::future::Future;

// rmcp's local manager awaits session removal before responding to DELETE,
// but returns the same 202 it uses for queued notifications. Report a
// completed, empty response so clients can distinguish the two outcomes.
async fn session_response(method: Method, mut response: Response) -> Response {
    if method == Method::DELETE && response.status() == StatusCode::ACCEPTED {
        *response.status_mut() = StatusCode::NO_CONTENT;
    }
    response
}

impl ViscaServer {
    /// Serve Streamable HTTP on `/mcp` until `shutdown` completes.
    ///
    /// Accepts only a loopback listener. Non-browser local clients need no
    /// credentials. A browser Origin is refused. Use a host with its own
    /// authentication and transport policy for other deployments.
    /// Call [`Self::shutdown`] when all transports have stopped serving.
    pub async fn serve_http(
        &self,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> crate::Result<()> {
        let addr = listener.local_addr()?;
        if !addr.ip().is_loopback() {
            return Err(invalid("MCP HTTP requires a loopback listener"));
        }
        let config = StreamableHttpServerConfig::default()
            .with_allowed_hosts([addr.ip().to_string(), "localhost".to_owned()])
            .enforce_origin_validation();
        let stop = config.cancellation_token.clone();
        let server = self.clone();
        let service = StreamableHttpService::<_, LocalSessionManager>::new(
            move || Ok(server.clone()),
            Default::default(),
            config,
        );
        let router = axum::Router::new()
            .route_service("/mcp", service)
            .route_layer(map_response(session_response));
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                shutdown.await;
                stop.cancel();
            })
            .await?;
        Ok(())
    }
}
